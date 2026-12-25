use super::{
    BinaryOp, BoundExpr, BoundExprKind, CalcEnvironment, CallTarget, CellAddr, CellKey,
    DIAG_SPILL_INVALID, DIAG_SPILL_NOT_SPILLED, EvalError, Evaluator, ExcelError, PrecedentTrace,
    Reference, ReferenceResolution, Severity, SheetId, SheetTarget, SpillStatus, Value,
    apply_percent, apply_reference_operator, apply_unary, excel_error_from_literal,
    normalize_range,
};
use crate::registry::FunctionContext;
use crate::value::Area;

fn joins_references(expr: &BoundExpr) -> bool {
    matches!(
        expr.kind,
        BoundExprKind::Binary {
            op: BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union,
            ..
        }
    )
}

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
        // Detect a self-reference here, not after a second evaluation of this cell.
        // A returned reference is read when the value is finished.
        self.cell_stack.push(key.clone());
        self.cell_stack_set.insert(key.clone());
        let raw_result = self.eval_bound_root(bound);
        let processed =
            self.finish_formula_value(&key, bound.context, bound.sheet_name.as_str(), raw_result);
        self.cell_stack.pop();
        self.cell_stack_set.remove(&key);
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    // `A1+A2+...` nests once per operator on the left. Follow that side in a
    // loop: a long chain is not deep nesting. It still costs one step per node.
    fn eval_chain(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        let mut chain = Vec::with_capacity(8);
        let mut current = expr;
        while let BoundExprKind::Binary { left: operand, .. } | BoundExprKind::Percent(operand) =
            &current.kind
        {
            chain.push(current);
            current = operand;
        }
        let Some(innermost) = chain.last() else {
            return Ok(Value::Error(ExcelError::Value));
        };
        self.fuel
            .consume(u64::try_from(chain.len() - 1).unwrap_or(u64::MAX))?;
        let mut sources = Vec::new();
        let mut value = if joins_references(innermost) {
            let value = self.eval_reference_operand(current)?;
            sources.extend(self.index_source.take());
            value
        } else {
            self.eval_scalar_expr(current)?
        };
        for (index, node) in chain.iter().enumerate().rev() {
            value = match &node.kind {
                BoundExprKind::Binary { op, right, .. } if joins_references(node) => {
                    let right = self.eval_reference_operand(right)?;
                    sources.extend(self.index_source.take());
                    let joined = apply_reference_operator(*op, value, right);
                    if *op == BinaryOp::Range {
                        self.record_joined_range(&joined, &sources);
                    }
                    joined
                }
                BoundExprKind::Binary { op, right, .. } => {
                    let right = self.eval_scalar_expr(right)?;
                    let locale = self.environment.locale().clone();
                    crate::operators::apply_binary_with_fuel(
                        *op,
                        &value,
                        &right,
                        &locale,
                        self.limits.max_array_cells,
                        |steps| self.fuel.consume(steps),
                    )?
                }
                _ => {
                    let locale = self.environment.locale().clone();
                    apply_percent(&value, &locale, self.limits.max_array_cells)?
                }
            };
            if index > 0 && !joins_references(chain[index - 1]) {
                value = self.deref_final(value)?;
            }
        }
        Ok(value)
    }

    /// Evaluates an operand of a reference operator. `INDEX` returns a reference
    /// here, also through a defined name. Every other use reads its value.
    pub(super) fn eval_reference_operand(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        self.index_source = None;
        self.wants_reference = matches!(
            &expr.kind,
            BoundExprKind::Name(_)
                | BoundExprKind::Call {
                    target: CallTarget::Function(_),
                    ..
                }
        );
        let value = self.eval_expr(expr);
        self.wants_reference = false;
        value
    }

    /// Records `A1:INDEX(...)` if it contains cells outside the range that INDEX
    /// selects from. The formula already depends on all cells of that range.
    fn record_joined_range(&mut self, joined: &Value, sources: &[Area]) {
        if let Value::Reference(reference) = joined
            && let Some(area) = reference.single_area()
            && !sources.is_empty()
            && !sources.iter().any(|source| {
                source.sheet_id == area.sheet_id
                    && source.bounds.contains(area.top_left())
                    && source.bounds.contains(area.bottom_right())
            })
        {
            self.record_dynamic_reference("INDEX", reference);
        }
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
            // One operator needs no list of the operators to its left.
            BoundExprKind::Binary { op, left, right }
                if !joins_references(expr)
                    && !matches!(
                        left.kind,
                        BoundExprKind::Binary { .. } | BoundExprKind::Percent(_)
                    ) =>
            {
                let left = self.eval_scalar_expr(left)?;
                let right = self.eval_scalar_expr(right)?;
                let locale = self.environment.locale().clone();
                crate::operators::apply_binary_with_fuel(
                    *op,
                    &left,
                    &right,
                    &locale,
                    self.limits.max_array_cells,
                    |steps| self.fuel.consume(steps),
                )
            }
            BoundExprKind::Percent(_) | BoundExprKind::Binary { .. } => self.eval_chain(expr),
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
