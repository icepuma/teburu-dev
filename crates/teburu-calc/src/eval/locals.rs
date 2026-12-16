use super::{
    Array, ArrayError, BTreeMap, BoundExpr, CellAddr, EvalError, Evaluator, ExcelError,
    LambdaClosure, LocalRef, Severity, Value,
};

impl Evaluator<'_> {
    pub(super) fn eval_local_ref(&mut self, local: &LocalRef) -> Value {
        for frame in self.frames.iter().rev() {
            if let Some(value) = frame.get(&local.id) {
                return value.clone();
            }
        }
        self.push_diag(
            crate::binder::DIAG_NAME_UNKNOWN,
            Severity::Error,
            format!(
                "local name '{}' is not bound in the runtime scope",
                local.name
            ),
        );
        Value::Error(ExcelError::Name)
    }

    pub(super) fn eval_let(
        &mut self,
        bindings: &[crate::ir::LocalBinding],
        body: &BoundExpr,
    ) -> Result<Value, EvalError> {
        let frame = BTreeMap::new();
        self.frames.push(frame);
        let mut outcome: Result<Value, EvalError> = Ok(Value::Missing);
        for binding in bindings {
            match self.eval_expr(&binding.value) {
                Ok(value) => {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.insert(binding.id, value);
                    }
                }
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        if outcome.is_ok() {
            outcome = self.eval_expr(body);
        }
        self.frames.pop();
        outcome
    }

    pub(super) fn eval_lambda(
        &mut self,
        params: &[crate::ir::LambdaParam],
        body: &BoundExpr,
    ) -> Value {
        let mut captured = BTreeMap::new();
        for frame in &self.frames {
            for (id, value) in frame {
                captured.insert(*id, value.clone());
            }
        }
        let closure = LambdaClosure::new(
            params.to_vec(),
            body.clone(),
            self.current_sheet_id.clone(),
            self.current_sheet_name.clone(),
            self.current_anchor,
            self.current_context,
            captured,
        );
        Value::lambda(closure)
    }

    pub(super) fn eval_array_constant(
        &mut self,
        array: &crate::ir::BoundArray,
    ) -> Result<Value, EvalError> {
        if array.rows.is_empty() {
            return Ok(Value::Error(ExcelError::Calc));
        }
        let Some(first_row) = array.rows.first() else {
            return Ok(Value::Error(ExcelError::Calc));
        };
        let cols = first_row.len();
        if cols == 0 {
            return Ok(Value::Error(ExcelError::Value));
        }
        let rows = array.rows.len();
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells,
                limit: self.limits.max_array_cells,
            });
        }
        if array.rows.iter().any(|row| row.len() != cols) {
            return Ok(Value::Error(ExcelError::Value));
        }
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for row in &array.rows {
            for item in row {
                let value = self.eval_expr(item)?;
                let value = self.deref_final(value)?;
                let value = match value {
                    Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                        Value::Error(ExcelError::Value)
                    }
                    other => other,
                };
                values.push(value);
            }
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(Value::Array(array)),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Value::Error(ExcelError::Value)),
        }
    }

    pub(super) fn eval_implicit_intersection(
        &mut self,
        operand: &BoundExpr,
    ) -> Result<Value, EvalError> {
        let raw = self.eval_expr(operand)?;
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
                    if area.is_single_cell() {
                        return self.eval_cell_inner(&area.sheet_id, top);
                    }
                }
                Ok(Value::Error(ExcelError::Value))
            }
            Value::Array(array) => {
                if array.len() == 1 {
                    Ok(array
                        .get(0, 0)
                        .cloned()
                        .unwrap_or(Value::Error(ExcelError::Value)))
                } else {
                    Ok(Value::Error(ExcelError::Value))
                }
            }
            other => self.deref_final(other),
        }
    }
}
