//! Resolve scalar and array values from bound references.

use super::{
    Array, ArrayError, CellAddr, CellContent, EvalError, Evaluator, ExcelError, Reference, Value,
};
use crate::value::Area;

#[derive(Debug)]
pub(super) struct CachedArray {
    area: Area,
    array: Array,
    formulas: bool,
}

impl Evaluator<'_> {
    fn cache_array(&mut self, area: &Area, array: &Array, formulas: bool) {
        if !(16..=65536).contains(&array.len()) {
            return;
        }
        // Only the scheduler writes scheduled_values. Never retain recursive
        // reads or results from a partially evaluated circular group.
        if formulas
            && ((self.previous.is_none() && self.scheduled_values.is_empty())
                || !self.spill_child_values.is_empty()
                || !self.trace_covers(area)
                || !self.workbook.sheet(&area.sheet_id).is_some_and(|sheet| {
                    sheet
                        .data()
                        .iter_range_compact(area.bounds)
                        .all(|(addr, cell)| {
                            cell.formula().is_none()
                                || self
                                    .scheduled_value(&(area.sheet_id.clone(), addr))
                                    .is_some()
                        })
                }))
        {
            return;
        }
        while self.arrays.len() >= 8
            || self.arrays.iter().map(|a| a.array.len()).sum::<usize>() + array.len() > 65536
        {
            self.arrays.remove(0);
        }
        self.arrays.push(CachedArray {
            area: area.clone(),
            array: array.clone(),
            formulas,
        });
    }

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

    pub(super) fn trace_covers(&self, area: &Area) -> bool {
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
            if let Some(cached) = self.arrays.iter().find(|cached| &cached.area == area)
                && (!cached.formulas || self.trace_covers(area))
            {
                // A formula range also pays for eval_cell_inner on every slot.
                self.fuel.consume(cell_count)?;
                if cached.formulas {
                    self.fuel.consume(cell_count)?;
                }
                return Ok(cached.array.clone());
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
                        self.cache_array(area, &array, false);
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
            Ok(array) => {
                if can_fast_path {
                    self.cache_array(area, &array, true);
                }
                Ok(array)
            }
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }
}
