//! Evaluator fast path over the compact flat-arena [`CompiledWorkbook`] IR.
//!
//! Avoids per-node `Box` dereferences, repeated `SheetId`/function string
//! clones, and `CallArg` vector allocations on hot lazy built-ins (`IF`,
//! `IFERROR`, `IFNA`, `IFS`, `SWITCH`). Rare constructs fall back
//! cleanly to [`Evaluator::eval_expr`].

use std::cmp::Ordering;

use super::{
    BinaryOp, CellAddr, CellKey, DIAG_FUNCTION_ARITY, DIAG_FUNCTION_UNKNOWN, DIAG_SPILL_INVALID,
    DIAG_SPILL_NOT_SPILLED, EvalError, Evaluator, ExcelError, FunctionError, RangeRef, Reference,
    Severity, SheetId, SpillStatus, Value, apply_percent, apply_reference_operator, apply_unary,
    excel_error_from_literal, normalize_range,
};
use crate::coerce::coerce_to_bool;
use crate::compiled::{CompactExpr, CompiledWorkbook, ExprId, InlineLazy};
use crate::functions::FunctionOrigin;
use crate::operators::compare_values;
use crate::registry::{ArgMode, CallArg, FunctionContext};
use crate::value::{Area, Array};

fn joins_compiled_references(expr: CompactExpr) -> bool {
    matches!(
        expr,
        CompactExpr::Binary(
            BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union,
            _,
            _
        )
    )
}

impl Evaluator<'_> {
    pub(crate) fn evaluate_compiled_formula(
        &mut self,
        formula_index: usize,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        if let Some(value) = self
            .overlays
            .get(&key)
            .or_else(|| self.cell_cache.get(&key))
        {
            return Ok(value.clone());
        }
        let Some(compiled) = self.compiled else {
            return self.eval_cell_inner(sheet_id, addr);
        };
        let Some(cell) = compiled.cell(formula_index) else {
            if self.track_evaluated {
                self.evaluated_formula_cells.insert(key);
            }
            return Ok(Value::Error(ExcelError::Value));
        };
        let Some(root) = cell.root else {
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
        let cell_sheet_id = compiled.sheet_id(cell.sheet);
        let cell_sheet_name = compiled.sheet_name(cell.sheet);
        let saved = self.replace_context(
            cell_sheet_id,
            cell_sheet_name,
            Some(addr),
            cell.context,
            Vec::new(),
        );
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        self.cell_stack.push(key.clone());
        self.cell_stack_set.insert(key.clone());
        let raw_result = self.eval_compiled_expr(compiled, root);
        let processed = self.finish_formula_value(&key, cell.context, cell_sheet_name, raw_result);
        self.cell_stack.pop();
        self.cell_stack_set.remove(&key);
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    pub(super) fn eval_compiled_cycle_index(
        &mut self,
        index: usize,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let Some(compiled) = self.compiled else {
            return Ok(Value::Error(ExcelError::Value));
        };
        let Some(cell) = compiled.cell(index) else {
            return Ok(Value::Error(ExcelError::Value));
        };
        let Some(root) = cell.root else {
            return Ok(Value::Error(ExcelError::Value));
        };
        let key = (sheet_id.clone(), addr);
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        let saved = self.replace_context(
            compiled.sheet_id(cell.sheet),
            compiled.sheet_name(cell.sheet),
            Some(addr),
            cell.context,
            Vec::new(),
        );
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        let raw_result = self.eval_compiled_expr(compiled, root);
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

    pub(super) fn eval_compiled_cell_entry(
        &mut self,
        index: usize,
        key: &CellKey,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let Some(compiled) = self.compiled else {
            return Ok(Value::Error(ExcelError::Value));
        };
        let Some(cell) = compiled.cell(index) else {
            if self.track_evaluated {
                self.evaluated_formula_cells.insert(key.clone());
            }
            return Ok(Value::Error(ExcelError::Value));
        };
        let Some(root) = cell.root else {
            if self.track_evaluated {
                self.evaluated_formula_cells.insert(key.clone());
            }
            return Ok(Value::Error(ExcelError::Value));
        };
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        if self.spill_enabled {
            self.clear_spill_for_anchor(key);
        }
        let sheet_id = compiled.sheet_id(cell.sheet);
        let sheet_name = compiled.sheet_name(cell.sheet);
        let saved =
            self.replace_context(sheet_id, sheet_name, Some(addr), cell.context, Vec::new());
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        let raw_result = self.eval_compiled_expr(compiled, root);
        let processed = self.finish_formula_value(key, cell.context, sheet_name, raw_result);
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    fn eval_compiled_expr(
        &mut self,
        compiled: &CompiledWorkbook,
        id: ExprId,
    ) -> Result<Value, EvalError> {
        self.fuel.consume(1)?;
        self.expr_depth = self.expr_depth.saturating_add(1);
        if self.expr_depth > self.limits.max_formula_depth {
            self.expr_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let result = self.eval_compiled_inner(compiled, id);
        self.expr_depth -= 1;
        result
    }

    fn eval_compiled_scalar(
        &mut self,
        compiled: &CompiledWorkbook,
        id: ExprId,
    ) -> Result<Value, EvalError> {
        match *compiled.expr(id) {
            CompactExpr::CellRef { sheet, addr } => {
                self.fuel.consume(1)?;
                let sheet_id = compiled.sheet_id(sheet);
                if self.trace_enabled && self.max_trace_entries > 0 {
                    let bounds = RangeRef::single(addr.into());
                    self.trace_push_precedent(super::PrecedentTrace {
                        sheet_id: sheet_id.clone(),
                        sheet_name: compiled.sheet_name(sheet).to_owned(),
                        bounds,
                    });
                }
                self.eval_cell_inner(sheet_id, addr)
            }
            CompactExpr::Number(value) => {
                if self.expr_depth.saturating_add(1) > self.limits.max_formula_depth {
                    return Err(EvalError::RecursionLimitExceeded {
                        limit: self.limits.max_formula_depth,
                    });
                }
                self.fuel.consume(1)?;
                Ok(if value.is_finite() {
                    Value::Number(value)
                } else {
                    Value::Error(ExcelError::Num)
                })
            }
            CompactExpr::Bool(boolean) => {
                if self.expr_depth.saturating_add(1) > self.limits.max_formula_depth {
                    return Err(EvalError::RecursionLimitExceeded {
                        limit: self.limits.max_formula_depth,
                    });
                }
                self.fuel.consume(1)?;
                Ok(Value::Bool(boolean))
            }
            _ => {
                let value = self.eval_compiled_expr(compiled, id)?;
                self.deref_final(value)
            }
        }
    }

    fn eval_compiled_reference_operand(
        &mut self,
        compiled: &CompiledWorkbook,
        id: ExprId,
    ) -> Result<Value, EvalError> {
        self.index_source = None;
        self.wants_reference = matches!(
            *compiled.expr(id),
            CompactExpr::Call { .. } | CompactExpr::Rare(_)
        );
        let value = self.eval_compiled_expr(compiled, id);
        self.wants_reference = false;
        value
    }

    fn eval_compiled_chain(
        &mut self,
        compiled: &CompiledWorkbook,
        id: ExprId,
    ) -> Result<Value, EvalError> {
        let mut chain = Vec::with_capacity(8);
        let mut current = id;
        while let CompactExpr::Binary(_, left, _) | CompactExpr::Percent(left) =
            *compiled.expr(current)
        {
            chain.push(current);
            current = left;
        }
        let Some(&innermost) = chain.last() else {
            return Ok(Value::Error(ExcelError::Value));
        };
        self.fuel
            .consume(u64::try_from(chain.len() - 1).unwrap_or(u64::MAX))?;
        let mut sources = Vec::new();
        let mut value = if joins_compiled_references(*compiled.expr(innermost)) {
            let value = self.eval_compiled_reference_operand(compiled, current)?;
            sources.extend(self.index_source.take());
            value
        } else {
            self.eval_compiled_scalar(compiled, current)?
        };
        for (index, &node_id) in chain.iter().enumerate().rev() {
            let node = *compiled.expr(node_id);
            value = match node {
                CompactExpr::Binary(op, _, right) if joins_compiled_references(node) => {
                    let right = self.eval_compiled_reference_operand(compiled, right)?;
                    sources.extend(self.index_source.take());
                    let joined = apply_reference_operator(op, value, right);
                    if op == BinaryOp::Range {
                        self.record_compiled_joined_range(&joined, &sources);
                    }
                    joined
                }
                CompactExpr::Binary(op, _, right) => {
                    let right = self.eval_compiled_scalar(compiled, right)?;
                    let locale = self.environment.locale().clone();
                    crate::operators::apply_binary_with_fuel(
                        op,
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
            if index > 0 && !joins_compiled_references(*compiled.expr(chain[index - 1])) {
                value = self.deref_final(value)?;
            }
        }
        Ok(value)
    }

    fn record_compiled_joined_range(&mut self, joined: &Value, sources: &[Area]) {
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

    fn eval_compiled_inner(
        &mut self,
        compiled: &CompiledWorkbook,
        id: ExprId,
    ) -> Result<Value, EvalError> {
        match *compiled.expr(id) {
            CompactExpr::Number(value) => Ok(if value.is_finite() {
                Value::Number(value)
            } else {
                Value::Error(ExcelError::Num)
            }),
            CompactExpr::Bool(boolean) => Ok(Value::Bool(boolean)),
            CompactExpr::Error(literal) => Ok(Value::Error(excel_error_from_literal(literal))),
            CompactExpr::Missing => Ok(Value::Missing),
            CompactExpr::Text(idx) => Ok(Value::Text(compiled.string(idx).to_owned())),
            CompactExpr::Local(local_id) => {
                for frame in self.frames.iter().rev() {
                    if let Some(value) = frame.get(&local_id) {
                        return Ok(value.clone());
                    }
                }
                self.push_diag(
                    crate::binder::DIAG_NAME_UNKNOWN,
                    Severity::Error,
                    "local name is not bound in the runtime scope",
                );
                Ok(Value::Error(ExcelError::Name))
            }
            CompactExpr::CellRef { sheet, addr } => {
                let bounds = normalize_range(RangeRef::single(addr.into()));
                let reference = Reference::single(
                    compiled.sheet_id(sheet).clone(),
                    compiled.sheet_name(sheet).to_owned(),
                    bounds,
                );
                self.record_precedent_of_reference(&reference);
                Ok(Value::Reference(reference))
            }
            CompactExpr::Range(idx) => {
                let (sheet, range) = compiled.range(idx);
                let bounds = normalize_range(*range);
                let reference = Reference::single(
                    compiled.sheet_id(*sheet).clone(),
                    compiled.sheet_name(*sheet).to_owned(),
                    bounds,
                );
                self.record_precedent_of_reference(&reference);
                Ok(Value::Reference(reference))
            }
            CompactExpr::Unary(op, operand) => {
                let value = self.eval_compiled_scalar(compiled, operand)?;
                let locale = self.environment.locale().clone();
                apply_unary(op, &value, &locale, self.limits.max_array_cells)
            }
            CompactExpr::Binary(op, left, right)
                if !joins_compiled_references(*compiled.expr(id))
                    && !matches!(
                        *compiled.expr(left),
                        CompactExpr::Binary(..) | CompactExpr::Percent(_)
                    ) =>
            {
                let left = self.eval_compiled_scalar(compiled, left)?;
                let right = self.eval_compiled_scalar(compiled, right)?;
                let locale = self.environment.locale().clone();
                crate::operators::apply_binary_with_fuel(
                    op,
                    &left,
                    &right,
                    &locale,
                    self.limits.max_array_cells,
                    |steps| self.fuel.consume(steps),
                )
            }
            CompactExpr::Binary(..) | CompactExpr::Percent(_) => {
                self.eval_compiled_chain(compiled, id)
            }
            CompactExpr::ImplicitIntersection(operand) => {
                self.eval_compiled_implicit_intersection(compiled, operand)
            }
            CompactExpr::Call {
                func,
                args_start,
                args_len,
            } => self.eval_compiled_call(compiled, func, compiled.args(args_start, args_len)),
            CompactExpr::Spill(idx) => self.eval_compiled_spill(compiled, idx),
            CompactExpr::Rare(idx) => self.eval_expr_inner(compiled.rare(idx)),
        }
    }

    fn eval_compiled_implicit_intersection(
        &mut self,
        compiled: &CompiledWorkbook,
        operand: ExprId,
    ) -> Result<Value, EvalError> {
        let raw = self.eval_compiled_expr(compiled, operand)?;
        match raw {
            Value::Error(error) => Ok(Value::Error(error)),
            Value::Reference(reference) => {
                let anchor = self.current_anchor;
                for area in reference.areas() {
                    let top = area.top_left();
                    let bottom = area.bottom_right();
                    let single_col = top.col() == bottom.col();
                    let single_row = top.row() == bottom.row();
                    if let Some(anchor) = anchor {
                        if single_col
                            && area.sheet_id == self.current_sheet_id
                            && area.bounds.contains(anchor)
                        {
                            return self.eval_cell_inner(&area.sheet_id, anchor);
                        }
                        if single_col
                            && anchor.row() >= top.row()
                            && anchor.row() <= bottom.row()
                            && let Ok(addr) = CellAddr::new(anchor.row(), top.col())
                        {
                            return self.eval_cell_inner(&area.sheet_id, addr);
                        }
                        if single_row
                            && anchor.col() >= top.col()
                            && anchor.col() <= bottom.col()
                            && let Ok(addr) = CellAddr::new(top.row(), anchor.col())
                        {
                            return self.eval_cell_inner(&area.sheet_id, addr);
                        }
                        if area.bounds.contains(anchor) {
                            return self.eval_cell_inner(&area.sheet_id, anchor);
                        }
                    }
                    if single_col && single_row {
                        return self.eval_cell_inner(&area.sheet_id, top);
                    }
                }
                Ok(Value::Error(ExcelError::Value))
            }
            Value::Array(array) => Ok(array
                .get(0, 0)
                .cloned()
                .unwrap_or(Value::Error(ExcelError::Value))),
            other => Ok(other),
        }
    }

    fn eval_compiled_spill(
        &mut self,
        compiled: &CompiledWorkbook,
        idx: u32,
    ) -> Result<Value, EvalError> {
        let spill = compiled.spill(idx);
        if !spill.valid {
            let message = spill.reason.map_or_else(
                || "invalid spill reference".to_owned(),
                |id| compiled.string(id).to_owned(),
            );
            self.push_diag(DIAG_SPILL_INVALID, Severity::Error, message);
            return Ok(Value::Error(ExcelError::Ref));
        }
        let operand_value = self.eval_compiled_expr(compiled, spill.operand)?;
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

    fn eval_compiled_lazy_branch(
        &mut self,
        compiled: &CompiledWorkbook,
        args: &[ExprId],
        index: usize,
    ) -> Result<Value, EvalError> {
        let Some(&id) = args.get(index) else {
            return Ok(Value::Number(0.0));
        };
        if matches!(*compiled.expr(id), CompactExpr::Missing) {
            return Ok(Value::Number(0.0));
        }
        let value = self.eval_compiled_expr(compiled, id)?;
        Ok(if matches!(value, Value::Missing) {
            Value::Number(0.0)
        } else {
            value
        })
    }

    fn eval_compiled_if_array(
        &mut self,
        compiled: &CompiledWorkbook,
        cond_arr: &Array,
        args: &[ExprId],
    ) -> Result<Value, EvalError> {
        let mut need_true = false;
        let mut need_false = false;
        for item in cond_arr.values() {
            match coerce_to_bool(item) {
                Ok(true) => need_true = true,
                Ok(false) => need_false = true,
                Err(_) => {}
            }
            if need_true && need_false {
                break;
            }
        }
        let then_val = if need_true {
            let value = self.eval_compiled_lazy_branch(compiled, args, 1)?;
            let value = self.deref_final(value)?;
            Some(if matches!(value, Value::Missing) {
                Value::Number(0.0)
            } else {
                value
            })
        } else {
            None
        };
        let else_val = if need_false {
            if args.len() < 3 || matches!(*compiled.expr(args[2]), CompactExpr::Missing) {
                Some(Value::Bool(false))
            } else {
                let value = self.eval_compiled_lazy_branch(compiled, args, 2)?;
                let value = self.deref_final(value)?;
                Some(if matches!(value, Value::Missing) {
                    Value::Number(0.0)
                } else {
                    value
                })
            }
        } else {
            None
        };
        let then_arr = then_val.as_ref().and_then(Value::as_array);
        let else_arr = else_val.as_ref().and_then(Value::as_array);
        let rows = cond_arr
            .rows()
            .max(then_arr.map_or(1, Array::rows))
            .max(else_arr.map_or(1, Array::rows));
        let cols = cond_arr
            .cols()
            .max(then_arr.map_or(1, Array::cols))
            .max(else_arr.map_or(1, Array::cols));
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells,
                limit: self.limits.max_array_cells,
            });
        }
        self.fuel.consume(cells)?;
        let pick = |val: Option<&Value>, arr: Option<&Array>, row: usize, col: usize| -> Value {
            let Some(val) = val else {
                return Value::Error(ExcelError::Na);
            };
            match arr {
                None => val.clone(),
                Some(array) => {
                    let r = if array.rows() == 1 { 0 } else { row };
                    let c = if array.cols() == 1 { 0 } else { col };
                    array
                        .get(r, c)
                        .cloned()
                        .unwrap_or(Value::Error(ExcelError::Na))
                }
            }
        };
        let mut out = Vec::with_capacity(rows.saturating_mul(cols));
        for row in 0..rows {
            for col in 0..cols {
                let cr = if cond_arr.rows() == 1 { 0 } else { row };
                let cc = if cond_arr.cols() == 1 { 0 } else { col };
                let Some(cond_item) = cond_arr.get(cr, cc) else {
                    out.push(Value::Error(ExcelError::Na));
                    continue;
                };
                match coerce_to_bool(cond_item) {
                    Ok(true) => out.push(pick(then_val.as_ref(), then_arr, row, col)),
                    Ok(false) => out.push(pick(else_val.as_ref(), else_arr, row, col)),
                    Err(error) => out.push(Value::Error(error)),
                }
            }
        }
        match Array::new_bounded(rows, cols, out, self.limits.max_array_cells) {
            Ok(array) => Ok(Value::Array(array)),
            Err(crate::value::ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Value::Error(ExcelError::Value)),
        }
    }

    fn eval_compiled_lazy_builtin(
        &mut self,
        compiled: &CompiledWorkbook,
        kind: InlineLazy,
        args: &[ExprId],
    ) -> Result<Value, EvalError> {
        match kind {
            InlineLazy::If => {
                if args.len() < 2 {
                    return Ok(Value::Error(ExcelError::Value));
                }
                let cond = self.eval_compiled_scalar(compiled, args[0])?;
                if let Value::Array(cond_arr) = cond {
                    return self.eval_compiled_if_array(compiled, &cond_arr, args);
                }
                let flag = match coerce_to_bool(&cond) {
                    Ok(flag) => flag,
                    Err(error) => return Ok(Value::Error(error)),
                };
                if flag {
                    self.eval_compiled_lazy_branch(compiled, args, 1)
                } else if args.len() < 3 || matches!(*compiled.expr(args[2]), CompactExpr::Missing)
                {
                    Ok(Value::Bool(false))
                } else {
                    self.eval_compiled_lazy_branch(compiled, args, 2)
                }
            }
            InlineLazy::IfError => {
                let value = self.eval_compiled_scalar(compiled, args[0])?;
                if value.is_error() {
                    self.eval_compiled_lazy_branch(compiled, args, 1)
                } else {
                    Ok(value)
                }
            }
            InlineLazy::IfNa => {
                let value = self.eval_compiled_scalar(compiled, args[0])?;
                if matches!(value, Value::Error(ExcelError::Na)) {
                    self.eval_compiled_lazy_branch(compiled, args, 1)
                } else {
                    Ok(value)
                }
            }
            InlineLazy::Ifs => {
                if args.is_empty() || !args.len().is_multiple_of(2) {
                    return Ok(Value::Error(ExcelError::Value));
                }
                let mut i = 0usize;
                while i < args.len() {
                    let cond = self.eval_compiled_scalar(compiled, args[i])?;
                    match coerce_to_bool(&cond) {
                        Ok(true) => return self.eval_compiled_lazy_branch(compiled, args, i + 1),
                        Ok(false) => {}
                        Err(error) => return Ok(Value::Error(error)),
                    }
                    i += 2;
                }
                Ok(Value::Error(ExcelError::Na))
            }
            InlineLazy::Switch => {
                if args.len() < 3 {
                    return Ok(Value::Error(ExcelError::Value));
                }
                let expr = self.eval_compiled_scalar(compiled, args[0])?;
                if let Value::Error(error) = expr {
                    return Ok(Value::Error(error));
                }
                let mut i = 1usize;
                while i + 1 < args.len() {
                    let candidate = self.eval_compiled_scalar(compiled, args[i])?;
                    match compare_values(&expr, &candidate) {
                        Ok(Ordering::Equal) => {
                            return self.eval_compiled_lazy_branch(compiled, args, i + 1);
                        }
                        Ok(_) => {}
                        Err(error) => return Ok(Value::Error(error)),
                    }
                    i += 2;
                }
                if i < args.len() {
                    self.eval_compiled_lazy_branch(compiled, args, i)
                } else {
                    Ok(Value::Error(ExcelError::Na))
                }
            }
        }
    }

    fn eval_compiled_call(
        &mut self,
        compiled: &CompiledWorkbook,
        func_id: u32,
        args: &[ExprId],
    ) -> Result<Value, EvalError> {
        let sym = compiled.func(func_id);
        let wants_reference =
            std::mem::take(&mut self.wants_reference) && sym.canonical.as_ref() == "INDEX";
        let Some(entry) = sym.resolved.as_ref() else {
            self.push_diag(
                DIAG_FUNCTION_UNKNOWN,
                Severity::Error,
                format!("unknown function '{}'", sym.raw),
            );
            return Ok(Value::Error(ExcelError::Name));
        };
        let metadata = entry.metadata();
        if !metadata.accepts_arity(args.len()) {
            self.push_diag(
                DIAG_FUNCTION_ARITY,
                Severity::Error,
                format!(
                    "function {} called with {} argument(s); expected {}..{}",
                    metadata.canonical_name,
                    args.len(),
                    metadata.min_args,
                    metadata
                        .max_args
                        .map_or_else(|| "unbounded".to_owned(), |max| max.to_string())
                ),
            );
            return Ok(Value::Error(ExcelError::Value));
        }
        let start = self
            .profile
            .as_ref()
            .filter(|_| sym.origin == FunctionOrigin::Builtin)
            .map(|(now, _)| (now(), self.child_ms));
        if let Some(kind) = sym.inline_lazy {
            let result = self.eval_compiled_lazy_builtin(compiled, kind, args);
            self.record_profile_call(start, &metadata.canonical_name);
            return result;
        }
        let mut call_args: Vec<CallArg<'_>> = Vec::with_capacity(args.len());
        match metadata.arg_mode {
            ArgMode::Value => {
                for &arg in args {
                    if matches!(*compiled.expr(arg), CompactExpr::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_compiled_expr(compiled, arg)?;
                    let defer = self.registry.builtin_only
                        && self.defers_compiled_range(
                            compiled,
                            &metadata.canonical_name,
                            &call_args,
                            args,
                            &value,
                        );
                    let value = if defer {
                        value
                    } else {
                        self.deref_final(value)?
                    };
                    call_args.push(CallArg::Value(value));
                }
            }
            ArgMode::Reference => {
                for &arg in args {
                    if matches!(*compiled.expr(arg), CompactExpr::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_compiled_expr(compiled, arg)?;
                    call_args.push(CallArg::Value(value));
                }
            }
            ArgMode::Lazy => {
                return Ok(Value::Error(ExcelError::Value));
            }
        }
        self.wants_reference = wants_reference;
        let result = entry.function_ref().call(self, &call_args);
        self.wants_reference = false;
        self.index_source = match call_args.first() {
            Some(CallArg::Value(Value::Reference(source))) if wants_reference => {
                source.single_area().cloned()
            }
            _ => None,
        };
        self.record_profile_call(start, &sym.canonical);
        match result {
            Ok(value) => Ok(value),
            Err(FunctionError::Excel(error)) => Ok(Value::Error(error)),
            Err(FunctionError::Eval(error)) => Err(error),
        }
    }

    fn record_profile_call(&mut self, start: Option<(f64, f64)>, name: &str) {
        if let Some((start, previous)) = start
            && let Some((now, profile)) = self.profile.as_mut()
        {
            let elapsed = now() - start;
            let own = (elapsed - (self.child_ms - previous)).max(0.);
            self.child_ms = previous + elapsed;
            *profile.exclusive_ms.entry(name.to_owned()).or_default() += own;
            let stat = profile.functions.entry(name.to_owned()).or_default();
            stat.0 += 1;
            stat.1 += elapsed;
        }
    }

    fn defers_compiled_range(
        &mut self,
        compiled: &CompiledWorkbook,
        name: &str,
        done: &[CallArg<'_>],
        args: &[ExprId],
        value: &Value,
    ) -> bool {
        let table = matches!(name, "VLOOKUP" | "HLOOKUP") && done.len() == 1;
        if !table && !(name == "LOOKUP" && matches!(done.len(), 1 | 2)) {
            return false;
        }
        let Value::Reference(reference) = value else {
            return false;
        };
        let Some(area) = reference.single_area().filter(|a| !a.is_single_cell()) else {
            return false;
        };
        if area.cell_count() > self.limits.max_array_cells {
            return true;
        }
        if !table || matches!(done.first(), Some(CallArg::Value(Value::Error(_)))) {
            return false;
        }
        let literal = args.get(2).is_some_and(|&arg| {
            matches!(*compiled.expr(arg), CompactExpr::Number(n) if n >= 1. && n <= f64::from(u32::MAX))
        }) && args.get(3).is_none_or(|&arg| {
            matches!(
                *compiled.expr(arg),
                CompactExpr::Bool(_) | CompactExpr::Missing | CompactExpr::Number(_)
            )
        });
        literal || self.is_complete(area)
    }
}
