use super::{
    BindResult, BoundName, BoundReference, BoundStructuredReference, DIAG_CYCLE, DIAG_NAME_OPAQUE,
    DIAG_UNSUPPORTED, DefinedNameDefinition, DefinedNameScope, DefinedNameTarget, EvalError,
    Evaluator, ExcelError, FormulaContext, NameKey, NameResolution, Reference, ReferenceResolution,
    Severity, SheetTarget, StructuredStatus, Value, normalize_range,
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
}
