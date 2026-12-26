use super::{
    BindResult, BoundName, BoundReference, BoundStructuredReference, CellAddr, DIAG_CYCLE,
    DIAG_NAME_OPAQUE, DIAG_UNSUPPORTED, DefinedNameDefinition, DefinedNameScope, DefinedNameTarget,
    EvalError, Evaluator, ExcelError, FormulaContext, NameKey, NameResolution, Reference,
    ReferenceResolution, Severity, SheetId, SheetTarget, StructuredStatus, Value,
    is_reference_like_root, normalize_range,
};

impl Evaluator<'_> {
    pub(super) fn resolve_reference(&mut self, reference: &BoundReference) -> Value {
        match &reference.resolution {
            ReferenceResolution::Local(SheetTarget::Single {
                sheet_id,
                sheet_name,
            }) => Value::Reference(Reference::single(
                sheet_id.clone(),
                sheet_name.clone(),
                normalize_range(reference.bounds),
            )),
            ReferenceResolution::Local(SheetTarget::ThreeD {
                sheet_ids,
                sheet_names,
                ..
            }) => {
                let mut areas = Vec::with_capacity(sheet_ids.len());
                for (sheet_id, sheet_name) in sheet_ids.iter().zip(sheet_names.iter()) {
                    areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(reference.bounds),
                    ));
                }
                if areas.is_empty() {
                    Value::Error(ExcelError::Ref)
                } else {
                    Value::Reference(Reference::from_areas(areas))
                }
            }
            ReferenceResolution::External { target, .. } => {
                self.push_diag(
                    DIAG_UNSUPPORTED,
                    Severity::Error,
                    format!(
                        "external workbook reference {} is not evaluated",
                        target.display_label()
                    ),
                );
                Value::Error(ExcelError::Ref)
            }
            ReferenceResolution::Unresolved(_) => Value::Error(ExcelError::Ref),
        }
    }

    pub(super) fn resolve_structured_reference(
        &self,
        structured: &BoundStructuredReference,
    ) -> Value {
        if !matches!(structured.status, StructuredStatus::Resolved) {
            return Value::Error(ExcelError::Ref);
        }
        let (Some(sheet_id), Some(sheet_name), Some(bounds)) = (
            structured.sheet_id.as_ref(),
            structured.sheet_name.as_ref(),
            structured.bounds,
        ) else {
            return Value::Error(ExcelError::Ref);
        };
        Value::Reference(Reference::single(
            sheet_id.clone(),
            sheet_name.clone(),
            normalize_range(bounds),
        ))
    }

    pub(super) fn eval_name(&mut self, name: &BoundName) -> Result<Value, EvalError> {
        match &name.resolution {
            NameResolution::Defined {
                name: canonical,
                scope,
                definition,
                refers_to,
                ..
            } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    let value = self.reference_targets_value(targets);
                    if let Value::Reference(reference) = &value {
                        self.record_precedent_of_reference(reference);
                    }
                    Ok(value)
                }
                DefinedNameDefinition::Value { .. } => {
                    self.eval_defined_name_value(canonical, scope, refers_to)
                }
                DefinedNameDefinition::Opaque { code, message } => {
                    self.push_diag(
                        DIAG_NAME_OPAQUE,
                        Severity::Error,
                        format!("defined name '{canonical}' is opaque ({code}: {message})"),
                    );
                    Ok(Value::Error(ExcelError::Name))
                }
            },
            NameResolution::External { target, .. } => {
                self.push_diag(
                    DIAG_UNSUPPORTED,
                    Severity::Error,
                    format!(
                        "external name reference {} is not evaluated",
                        target.display_label()
                    ),
                );
                Ok(Value::Error(ExcelError::Ref))
            }
            NameResolution::Unresolved { .. } => Ok(Value::Error(ExcelError::Name)),
        }
    }

    fn reference_targets_value(&self, targets: &[DefinedNameTarget]) -> Value {
        if targets.is_empty() {
            return Value::Error(ExcelError::Ref);
        }
        let mut areas = Vec::new();
        for target in targets {
            match target {
                DefinedNameTarget::Reference(reference) => match &reference.resolution {
                    ReferenceResolution::Local(SheetTarget::Single {
                        sheet_id,
                        sheet_name,
                    }) => areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(reference.bounds),
                    )),
                    ReferenceResolution::Local(SheetTarget::ThreeD {
                        sheet_ids,
                        sheet_names,
                        ..
                    }) => {
                        for (sheet_id, sheet_name) in sheet_ids.iter().zip(sheet_names.iter()) {
                            areas.push(crate::value::Area::new(
                                sheet_id.clone(),
                                sheet_name.clone(),
                                normalize_range(reference.bounds),
                            ));
                        }
                    }
                    ReferenceResolution::External { .. } | ReferenceResolution::Unresolved(_) => {
                        return Value::Error(ExcelError::Ref);
                    }
                },
                DefinedNameTarget::Structured(structured) => {
                    if !matches!(structured.status, StructuredStatus::Resolved) {
                        return Value::Error(ExcelError::Ref);
                    }
                    let (Some(sheet_id), Some(sheet_name), Some(bounds)) = (
                        structured.sheet_id.as_ref(),
                        structured.sheet_name.as_ref(),
                        structured.bounds,
                    ) else {
                        return Value::Error(ExcelError::Ref);
                    };
                    areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(bounds),
                    ));
                }
                DefinedNameTarget::External { .. } => return Value::Error(ExcelError::Ref),
            }
        }
        if areas.is_empty() {
            Value::Error(ExcelError::Ref)
        } else {
            Value::Reference(Reference::from_areas(areas))
        }
    }

    fn eval_defined_name_value(
        &mut self,
        canonical_name: &str,
        scope: &DefinedNameScope,
        refers_to: &str,
    ) -> Result<Value, EvalError> {
        let key = NameKey {
            scope: scope.clone(),
            name: canonical_name.to_lowercase(),
        };
        if self.name_stack.contains(&key) {
            self.push_diag(
                DIAG_CYCLE,
                Severity::Error,
                format!("circular defined-name reference involving '{canonical_name}'"),
            );
            return Ok(Value::Error(ExcelError::Ref));
        }
        if self.name_stack.len() >= self.limits.max_formula_depth as usize {
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let context_sheet = match scope {
            DefinedNameScope::Sheet(sheet_id) => self
                .workbook
                .sheet(sheet_id)
                .map(|sheet| (sheet_id.clone(), sheet.name().as_str().to_owned())),
            DefinedNameScope::Workbook => self
                .workbook
                .sheets()
                .first()
                .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned())),
        };
        let Some((sheet_id, sheet_name)) = context_sheet else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        let wants_reference = std::mem::take(&mut self.wants_reference);
        self.name_stack.push(key);
        let bind_result = self.bind_runtime(&sheet_id, refers_to, None);
        let BindResult {
            bound, diagnostics, ..
        } = bind_result;
        self.diagnostics.extend(diagnostics);
        let result = if let Some(bound) = bound {
            let saved = self.replace_context(
                &sheet_id,
                &sheet_name,
                None,
                FormulaContext::DynamicArray,
                Vec::new(),
            );
            let eval_result = if wants_reference {
                self.eval_reference_operand(&bound.root)
            } else {
                self.eval_expr(&bound.root)
            };
            self.restore_context(saved);
            eval_result
        } else {
            Ok(Value::Error(ExcelError::Name))
        };
        self.name_stack.pop();
        result
    }

    pub(crate) fn evaluate_cycle_member(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        if let Some(value) = self.overlays.get(&key) {
            return Ok(value.clone());
        }
        if self.compiled.is_some()
            && let Some(&index) = self.compiled_nodes.and_then(|nodes| nodes.get(&key))
        {
            return self.eval_compiled_cycle_index(index, sheet_id, addr);
        }
        let raw = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
            .as_deref()
            .and_then(|cell| cell.formula())
            .map(|formula| formula.raw_text().to_owned());
        let Some(raw) = raw else {
            return Ok(Value::Empty);
        };
        let result = self.bind_runtime(sheet_id, &raw, Some(addr));
        let BindResult {
            bound, diagnostics, ..
        } = result;
        self.diagnostics.extend(diagnostics);
        let Some(bound) = bound else {
            return Ok(Value::Error(ExcelError::Value));
        };
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        let saved = self.replace_context(
            &bound.sheet_id,
            &bound.sheet_name,
            bound.anchor.or(Some(addr)),
            bound.context,
            Vec::new(),
        );
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        let raw_result = self.eval_bound_root(&bound);
        let processed = match raw_result {
            Ok(value) => match self.deref_final(value) {
                Ok(Value::Array(array)) => Ok(array
                    .get(0, 0)
                    .cloned()
                    .unwrap_or(Value::Error(ExcelError::Calc))),
                Ok(value) => Ok(value),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    pub(super) fn resolve_reference_text_inner(&mut self, text: &str) -> Result<Value, EvalError> {
        self.reference_resolution_depth = self.reference_resolution_depth.saturating_add(1);
        if self.reference_resolution_depth > self.limits.max_formula_depth {
            self.reference_resolution_depth = self.reference_resolution_depth.saturating_sub(1);
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let result = self.resolve_reference_text_depth(text);
        self.reference_resolution_depth = self.reference_resolution_depth.saturating_sub(1);
        result
    }

    fn resolve_reference_text_depth(&mut self, text: &str) -> Result<Value, EvalError> {
        self.fuel.consume(1)?;
        let sheet_id = self.current_sheet_id.clone();
        let anchor = self.current_anchor;
        let raw = format!("={text}");
        let result = self.bind_runtime(&sheet_id, &raw, anchor);
        let Some(bound) = result.bound else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        if !is_reference_like_root(&bound.root) {
            return Ok(Value::Error(ExcelError::Ref));
        }
        let saved = self.replace_context(
            &bound.sheet_id,
            &bound.sheet_name,
            bound.anchor.or(anchor),
            bound.context,
            Vec::new(),
        );
        let eval_result = self.eval_expr(&bound.root);
        self.restore_context(saved);
        match eval_result {
            Ok(Value::Reference(reference)) => Ok(Value::Reference(reference)),
            Ok(Value::Error(_) | _) => Ok(Value::Error(ExcelError::Ref)),
            Err(error) => Err(error),
        }
    }
}
