//! Inline lazy built-in evaluation (`IF`, `IFERROR`, `IFNA`, `IFS`, `SWITCH`)
//! over [`CompiledWorkbook`] without allocating `CallArg` vectors.

use std::cmp::Ordering;

use super::{
    Array, CompactExpr, CompiledWorkbook, EvalError, Evaluator, ExcelError, ExprId, InlineLazy,
    Value, coerce_to_bool, compare_values,
};

impl Evaluator<'_> {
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
            if args.len() < 3 {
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

    fn eval_compiled_error_fallback_array(
        &mut self,
        compiled: &CompiledWorkbook,
        val_arr: Array,
        args: &[ExprId],
        only_na: bool,
    ) -> Result<Value, EvalError> {
        let matches_err = |item: &Value| {
            if only_na {
                matches!(item, Value::Error(ExcelError::Na))
            } else {
                item.is_error()
            }
        };
        if !val_arr.values().iter().any(matches_err) {
            return Ok(Value::Array(val_arr));
        }
        let fb_raw = self.eval_compiled_lazy_branch(compiled, args, 1)?;
        let fb_val = self.deref_final(fb_raw)?;
        let fb_val = if matches!(fb_val, Value::Missing) {
            Value::Number(0.0)
        } else {
            fb_val
        };
        let fb_arr = fb_val.as_array();
        let rows = val_arr.rows().max(fb_arr.map_or(1, Array::rows));
        let cols = val_arr.cols().max(fb_arr.map_or(1, Array::cols));
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells,
                limit: self.limits.max_array_cells,
            });
        }
        self.fuel.consume(cells)?;
        let mut out = Vec::with_capacity(rows.saturating_mul(cols));
        for row in 0..rows {
            for col in 0..cols {
                let vr = if val_arr.rows() == 1 { 0 } else { row };
                let vc = if val_arr.cols() == 1 { 0 } else { col };
                let Some(item) = val_arr.get(vr, vc) else {
                    out.push(Value::Error(ExcelError::Na));
                    continue;
                };
                if matches_err(item) {
                    let replacement = match fb_arr {
                        None => fb_val.clone(),
                        Some(array) => {
                            let fr = if array.rows() == 1 { 0 } else { row };
                            let fc = if array.cols() == 1 { 0 } else { col };
                            array
                                .get(fr, fc)
                                .cloned()
                                .unwrap_or(Value::Error(ExcelError::Na))
                        }
                    };
                    out.push(replacement);
                } else {
                    out.push(item.clone());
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

    pub(super) fn eval_compiled_lazy_builtin(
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
                } else if args.len() < 3 {
                    Ok(Value::Bool(false))
                } else {
                    self.eval_compiled_lazy_branch(compiled, args, 2)
                }
            }
            InlineLazy::IfError => {
                let value = self.eval_compiled_scalar(compiled, args[0])?;
                match value {
                    Value::Array(arr) => {
                        self.eval_compiled_error_fallback_array(compiled, arr, args, false)
                    }
                    other if other.is_error() => self.eval_compiled_lazy_branch(compiled, args, 1),
                    other => Ok(other),
                }
            }
            InlineLazy::IfNa => {
                let value = self.eval_compiled_scalar(compiled, args[0])?;
                match value {
                    Value::Array(arr) => {
                        self.eval_compiled_error_fallback_array(compiled, arr, args, true)
                    }
                    Value::Error(ExcelError::Na) => {
                        self.eval_compiled_lazy_branch(compiled, args, 1)
                    }
                    other => Ok(other),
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
}
