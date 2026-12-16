use super::{
    BinaryOp, BoundExpr, BoundExprKind, CalcEnvironment, CellAddr, CellKey, DIAG_SPILL_INVALID,
    DIAG_SPILL_NOT_SPILLED, EvalError, Evaluator, ExcelError, PrecedentTrace, Reference,
    ReferenceResolution, Severity, SheetId, SheetTarget, SpillStatus, Value, apply_binary,
    apply_percent, apply_reference_operator, apply_unary, excel_error_from_literal,
    normalize_range,
};

impl Evaluator<'_> {
    fn eval_scalar_expr(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        if let BoundExprKind::Reference(reference) = &expr.kind
            && let ReferenceResolution::Local(SheetTarget::Single {
                sheet_id,
                sheet_name,
            }) = &reference.resolution
        {
            let bounds = normalize_range(reference.bounds);
            if bounds.top_left() == bounds.bottom_right() {
                self.fuel.consume(1)?;
                if self.trace_enabled && self.max_trace_entries > 0 {
                    self.trace_push_precedent(PrecedentTrace {
                        sheet_id: sheet_id.clone(),
                        sheet_name: sheet_name.clone(),
                        bounds,
                    });
                }
                return self.eval_cell_inner(sheet_id, bounds.top_left());
            }
        }
        match &expr.kind {
            BoundExprKind::Number(value) => {
                if self.expr_depth.saturating_add(1) > self.limits.max_formula_depth {
                    return Err(EvalError::RecursionLimitExceeded {
                        limit: self.limits.max_formula_depth,
                    });
                }
                self.fuel.consume(1)?;
                return Ok(if value.is_finite() {
                    Value::Number(*value)
                } else {
                    Value::Error(ExcelError::Num)
                });
            }
            BoundExprKind::Boolean(boolean) => {
                if self.expr_depth.saturating_add(1) > self.limits.max_formula_depth {
                    return Err(EvalError::RecursionLimitExceeded {
                        limit: self.limits.max_formula_depth,
                    });
                }
                self.fuel.consume(1)?;
                return Ok(Value::Bool(*boolean));
            }
            _ => {}
        }
        let value = self.eval_expr(expr)?;
        self.deref_final(value)
    }

    // A replay must neither hide trace records nor bypass resource limits.
    pub(crate) fn replay(&mut self, key: &CellKey, cost: u64) -> Result<bool, EvalError> {
        if cost == 0
            || self.cell_cache.contains_key(key)
            || !self.spill_anchors.is_empty()
            || (self.trace_enabled
                && self.max_trace_entries != 0
                && (!self.trace_truncated
                    || self.trace_cells.len() < self.max_trace_entries
                    || self.trace_cells.contains_key(key)))
        {
            return Ok(false);
        }
        self.fuel.consume(cost)?;
        Ok(true)
    }

    pub(crate) fn evaluate_prebound_formula(
        &mut self,
        formula_index: usize,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        // A dynamic reference can request a provider before its scheduled turn.
        if let Some(value) = self
            .overlays
            .get(&key)
            .or_else(|| self.cell_cache.get(&key))
        {
            return Ok(value.clone());
        }
        let Some(bound) = self
            .bound_workbook
            .and_then(|workbook| workbook.formulas.get(formula_index))
            .and_then(|entry| entry.result.bound.as_ref())
        else {
            if self.track_evaluated {
                self.evaluated_formula_cells.insert(key);
            }
            return Ok(Value::Error(ExcelError::Value));
        };
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        if self.spill_enabled {
            self.clear_spill_for_anchor(&key);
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
        let raw_result = self.eval_bound_root(bound);
        let processed =
            self.finish_formula_value(&key, bound.context, bound.sheet_name.as_str(), raw_result);
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    pub(super) fn eval_expr_inner(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        match &expr.kind {
            BoundExprKind::Number(value) => {
                if value.is_finite() {
                    Ok(Value::Number(*value))
                } else {
                    Ok(Value::Error(ExcelError::Num))
                }
            }
            BoundExprKind::Text(text) => Ok(Value::Text(text.clone())),
            BoundExprKind::Boolean(boolean) => Ok(Value::Bool(*boolean)),
            BoundExprKind::Error(literal) => Ok(Value::Error(excel_error_from_literal(*literal))),
            BoundExprKind::Missing => Ok(Value::Missing),
            BoundExprKind::Reference(reference) => {
                let value = self.resolve_reference(reference);
                if let Value::Reference(resolved) = &value {
                    self.record_precedent_of_reference(resolved);
                }
                Ok(value)
            }
            BoundExprKind::StructuredReference(structured) => {
                let value = self.resolve_structured_reference(structured);
                if let Value::Reference(resolved) = &value {
                    self.record_precedent_of_reference(resolved);
                }
                Ok(value)
            }
            BoundExprKind::Name(name) => self.eval_name(name),
            BoundExprKind::LocalRef(local) => Ok(self.eval_local_ref(local)),
            BoundExprKind::Unary { op, operand } => {
                let value = self.eval_scalar_expr(operand)?;
                let locale = self.environment.locale().clone();
                apply_unary(*op, &value, &locale, self.limits.max_array_cells)
            }
            BoundExprKind::Percent(operand) => {
                let value = self.eval_scalar_expr(operand)?;
                let locale = self.environment.locale().clone();
                apply_percent(&value, &locale, self.limits.max_array_cells)
            }
            BoundExprKind::Binary { op, left, right } => {
                if matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union) {
                    let left_value = self.eval_expr(left)?;
                    let right_value = self.eval_expr(right)?;
                    return Ok(apply_reference_operator(*op, left_value, right_value));
                }
                let left_value = self.eval_scalar_expr(left)?;
                let right_value = self.eval_scalar_expr(right)?;
                let locale = self.environment.locale().clone();
                apply_binary(
                    *op,
                    &left_value,
                    &right_value,
                    &locale,
                    self.limits.max_array_cells,
                )
            }
            BoundExprKind::Call {
                callee,
                target,
                args,
            } => self.eval_call(callee.as_deref(), target, args),
            BoundExprKind::Array(array) => self.eval_array_constant(array),
            BoundExprKind::Let { bindings, body } => self.eval_let(bindings, body),
            BoundExprKind::Lambda { params, body } => Ok(self.eval_lambda(params, body)),
            BoundExprKind::Spill {
                operand,
                valid,
                reason,
                ..
            } => {
                if !*valid {
                    let message = reason
                        .clone()
                        .unwrap_or_else(|| "invalid spill reference".to_owned());
                    self.push_diag(DIAG_SPILL_INVALID, Severity::Error, message);
                    return Ok(Value::Error(ExcelError::Ref));
                }
                let operand_value = self.eval_expr(operand)?;
                match operand_value {
                    Value::Error(error) => Ok(Value::Error(error)),
                    Value::Reference(reference) => {
                        let Some(area) = reference.single_area() else {
                            return Ok(Value::Error(ExcelError::Ref));
                        };
                        if !area.is_single_cell() {
                            self.push_diag(
                                DIAG_SPILL_INVALID,
                                Severity::Error,
                                "spill operator requires a single-cell anchor reference",
                            );
                            return Ok(Value::Error(ExcelError::Ref));
                        }
                        let anchor_key = (area.sheet_id.clone(), area.top_left());
                        let is_formula = self
                            .workbook
                            .sheet(&anchor_key.0)
                            .and_then(|sheet| sheet.data().get_compact(anchor_key.1))
                            .as_deref()
                            .and_then(|cell| cell.formula())
                            .is_some();
                        if !self.spill_anchors.contains_key(&anchor_key)
                            && is_formula
                            && !self.cell_stack_set.contains(&anchor_key)
                        {
                            let _ = self.eval_cell_inner(&anchor_key.0, anchor_key.1)?;
                        }
                        if let Some(info) = self.spill_anchors.get(&anchor_key).cloned() {
                            self.trace_push_spill_reference(anchor_key);
                            return match info.status {
                                SpillStatus::Spilled => Ok(Value::Reference(Reference::single(
                                    area.sheet_id.clone(),
                                    area.sheet_name.clone(),
                                    info.bounds,
                                ))),
                                SpillStatus::Obstructed | SpillStatus::LimitExceeded => {
                                    Ok(Value::Error(ExcelError::Spill))
                                }
                            };
                        }
                        let anchor_value = self.eval_cell_inner(&anchor_key.0, anchor_key.1)?;
                        if let Value::Error(error) = anchor_value
                            && matches!(error, ExcelError::Spill | ExcelError::Calc)
                        {
                            return Ok(Value::Error(error));
                        }
                        self.push_diag(
                            DIAG_SPILL_NOT_SPILLED,
                            Severity::Error,
                            format!(
                                "cell {} on sheet {} is not a spilled dynamic array",
                                anchor_key.1, area.sheet_name
                            ),
                        );
                        Ok(Value::Error(ExcelError::Ref))
                    }
                    _ => {
                        self.push_diag(
                            DIAG_SPILL_INVALID,
                            Severity::Error,
                            "spill operator requires a reference operand",
                        );
                        Ok(Value::Error(ExcelError::Ref))
                    }
                }
            }
            BoundExprKind::ImplicitIntersection(operand) => {
                self.eval_implicit_intersection(operand)
            }
        }
    }
}
