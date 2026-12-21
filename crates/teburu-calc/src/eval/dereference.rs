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
    // Results from recursive reads or an incomplete circular group must not get here.
    fn cache_array(&mut self, area: &Area, array: &Array, formulas: bool) {
        if !(16..=65536).contains(&array.len()) || (formulas && !self.trace_covers(area)) {
            return;
        }
        // The least recently used array comes first.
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
                            && trace.precedents.iter().any(|p| {
                                p.sheet_id == area.sheet_id
                                    && p.bounds.contains(area.top_left())
                                    && p.bounds.contains(area.bottom_right())
                            })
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
        if self.is_stable(area)
            && let Some(array) = self.read_stable(area, rows, cols, capacity)?
        {
            return Ok(array);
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

    /// Copies an area without spills or overlays. Visits only stored cells.
    /// Returns None if a formula in the area starts a spill into it, or if the
    /// trace of the caller must list the cells one by one.
    fn read_stable(
        &mut self,
        area: &Area,
        rows: usize,
        cols: usize,
        capacity: usize,
    ) -> Result<Option<Array>, EvalError> {
        let cell_count = area.cell_count();
        if let Some(index) = self.arrays.iter().position(|cached| &cached.area == area)
            && (!self.arrays[index].formulas || self.trace_covers(area))
        {
            let cached = self.arrays.remove(index);
            let array = cached.array.clone();
            // A formula range also pays for eval_cell_inner on every slot.
            let steps = cell_count * if cached.formulas { 2 } else { 1 };
            self.arrays.push(cached);
            self.fuel.consume(steps)?;
            return Ok(Some(array));
        }
        if cell_count > self.fuel.remaining() {
            self.fuel.consume(cell_count)?;
        }
        let top = area.top_left();
        let mut values = vec![Value::Empty; capacity];
        let (mut formulas, mut pending) = (false, 0u64);
        let workbook = self.workbook;
        if let Some(sheet) = workbook.sheet(&area.sheet_id) {
            for (addr, cell) in sheet.data().iter_range_compact(area.bounds) {
                let index =
                    (addr.row() - top.row()) as usize * cols + (addr.col() - top.col()) as usize;
                let value = match cell.content() {
                    CellContent::Value(value) => Value::from(value.clone()),
                    CellContent::Formula(_) => {
                        if !formulas && !self.trace_covers(area) {
                            return Ok(None);
                        }
                        formulas = true;
                        let key = (area.sheet_id.clone(), addr);
                        // Only the scheduler stores these results. They are final.
                        if let Some(value) = self.scheduled_value(&key).cloned() {
                            value
                        } else {
                            pending += 1;
                            self.eval_cell_inner(&area.sheet_id, addr)?
                        }
                    }
                };
                if let Some(slot) = values.get_mut(index) {
                    *slot = value;
                }
            }
        }
        if pending > 0 && !self.is_stable(area) {
            return Ok(None);
        }
        // A formula range also pays for eval_cell_inner on every slot. The
        // pending cells have already paid.
        let steps = if formulas {
            2 * cell_count - pending
        } else {
            cell_count
        };
        self.fuel.consume(steps)?;
        if let Some((_, p)) = &mut self.profile {
            p.array_cells += cell_count;
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => {
                if pending == 0 {
                    self.cache_array(area, &array, formulas);
                }
                Ok(Some(array))
            }
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Some(Array::single(Value::Error(ExcelError::Value)))),
        }
    }
}
