//! Resolve scalar and array values from bound references.

use super::{
    Array, ArrayError, CellAddr, CellContent, EvalError, Evaluator, ExcelError, Reference, Value,
};

impl Evaluator<'_> {
    pub(super) fn deref_final(&mut self, value: Value) -> Result<Value, EvalError> {
        match value {
            Value::Reference(reference) => self.deref_reference(&reference),
            other => Ok(other),
        }
    }

    fn deref_reference(&mut self, reference: &Reference) -> Result<Value, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(Value::Error(ExcelError::Value));
        };
        if area.is_single_cell() {
            let addr = area.top_left();
            return self.eval_cell_inner(&area.sheet_id, addr);
        }
        let array = self.reference_to_array_inner(reference)?;
        Ok(Value::Array(array))
    }

    pub(super) fn trace_covers(&self, area: &crate::value::Area) -> bool {
        !self.trace_enabled
            || self.max_trace_entries == 0
            || self
                .trace_stack
                .last()
                .is_none_or(|caller| match self.trace_cells.get(caller) {
                    None => {
                        self.trace_truncated && self.trace_cells.len() >= self.max_trace_entries
                    }
                    Some(trace) => {
                        trace.precedents.len() < self.max_trace_entries
                            && trace
                                .precedents
                                .iter()
                                .any(|p| p.sheet_id == area.sheet_id && p.bounds == area.bounds)
                    }
                })
    }

    pub(super) fn reference_to_array_inner(
        &mut self,
        reference: &Reference,
    ) -> Result<Array, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(Array::single(Value::Error(ExcelError::Value)));
        };
        let cell_count = area.bounds.cell_count();
        if cell_count > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells: cell_count,
                limit: self.limits.max_array_cells,
            });
        }
        let rows = area.bounds.row_count() as usize;
        let cols = area.bounds.col_count() as usize;
        let capacity = usize::try_from(cell_count).map_err(|_| EvalError::ArrayLimitExceeded {
            cells: cell_count,
            limit: self.limits.max_array_cells,
        })?;
        let top = area.bounds.top_left();
        let bottom = area.bounds.bottom_right();
        let can_fast_path = self.overlays.is_empty()
            && self.cycle_overrides.is_empty()
            && self.spill_child_values.is_empty()
            && self.known_spill_owner.is_empty();
        if can_fast_path {
            if let Some((_, array)) = self.arrays.iter().find(|(cached, _)| cached == area) {
                self.fuel.consume(cell_count)?;
                return Ok(array.clone());
            }
            let sheet = self.workbook.sheet(&area.sheet_id);
            let has_formula = sheet.is_some_and(|sheet| {
                sheet
                    .data()
                    .iter_range_compact(area.bounds)
                    .any(|(_, cell)| matches!(cell.content(), CellContent::Formula(_)))
            });
            if !has_formula {
                self.fuel.consume(cell_count)?;
                if let Some((_, p)) = &mut self.profile {
                    p.array_cells += cell_count;
                }
                let mut values = vec![Value::Empty; capacity];
                if let Some(sheet) = sheet {
                    for (addr, cell) in sheet.data().iter_range_compact(area.bounds) {
                        let Some(row) = addr.row().checked_sub(top.row()) else {
                            continue;
                        };
                        let Some(col) = addr.col().checked_sub(top.col()) else {
                            continue;
                        };
                        let Some(index) = (row as usize)
                            .checked_mul(cols)
                            .and_then(|base| base.checked_add(col as usize))
                        else {
                            continue;
                        };
                        if let Some(slot) = values.get_mut(index)
                            && let CellContent::Value(value) = cell.content()
                        {
                            *slot = Value::from(value.clone());
                        }
                    }
                }
                return match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
                    Ok(array) => {
                        if cell_count >= 16 {
                            // Bound retained range storage, even with alternating SUMPRODUCT arguments.
                            while self.arrays.len() >= 8
                                || self.arrays.iter().map(|(_, a)| a.len()).sum::<usize>()
                                    + capacity
                                    > 65536
                            {
                                if self.arrays.is_empty() {
                                    break;
                                }
                                self.arrays.remove(0);
                            }
                            if capacity <= 65536 {
                                self.arrays.push((area.clone(), array.clone()));
                            }
                        }
                        Ok(array)
                    }
                    Err(ArrayError::LimitExceeded { cells, limit }) => {
                        Err(EvalError::ArrayLimitExceeded { cells, limit })
                    }
                    Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
                };
            }
        }
        if let Some((_, p)) = &mut self.profile {
            p.array_cells += cell_count;
        }
        let mut values = Vec::with_capacity(capacity);
        for row in top.row()..=bottom.row() {
            for col in top.col()..=bottom.col() {
                let Some(addr) = CellAddr::new(row, col).ok() else {
                    return Ok(Array::single(Value::Error(ExcelError::Ref)));
                };
                self.fuel.consume(1)?;
                let value = self.eval_cell_inner(&area.sheet_id, addr)?;
                values.push(value);
            }
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(array),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }
}
