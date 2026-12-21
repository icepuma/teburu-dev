//! Copy semantics for arrays and user-defined types.
//!
//! [`Value`] holds arrays and UDTs through shared handles. `Let` assignment,
//! `ByVal` parameters and container stores must not share them. `ByRef`
//! parameters keep the handle.

use super::{Interpreter, Rc, RefCell, RuntimeError, Value};

/// Maximum nesting of arrays and UDTs inside each other. Recursive walks over
/// values, such as session snapshots and drops, rely on this bound.
const MAX_VALUE_DEPTH: usize = 64;

/// Copied elements that one execution step pays for.
const COPIED_CELLS_PER_STEP: usize = 8;

impl Interpreter {
    /// Returns `value` without handles that other values can reach.
    ///
    /// `holders` is the number of handles that the caller accounts for. A value
    /// with more handles is copied. A temporary moves without a copy.
    ///
    /// # Errors
    ///
    /// Fails when the copy exceeds the step budget, the array cell limit or
    /// the nesting limit. `On Error` cannot catch these errors.
    #[inline]
    pub(crate) fn own_value(
        &mut self,
        value: Value,
        holders: usize,
    ) -> Result<Value, RuntimeError> {
        // Every value that a macro stores passes here.
        self.memory.count_value(&value);
        if matches!(value, Value::Array(_) | Value::Udt(_)) {
            self.own_container(value, holders, 1, &mut 0)
        } else {
            Ok(value)
        }
    }

    fn own_container(
        &mut self,
        value: Value,
        holders: usize,
        depth: usize,
        cells: &mut usize,
    ) -> Result<Value, RuntimeError> {
        if depth > MAX_VALUE_DEPTH {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.value_depth_exceeded",
                feature: "nested arrays".to_string(),
                detail: format!("array and UDT nesting exceeds {MAX_VALUE_DEPTH} levels"),
            });
        }
        match value {
            Value::Array(mut array) => {
                if Rc::strong_count(&array) > holders {
                    self.charge_copy(array.borrow().elements.len(), cells)?;
                    let copy = array.borrow().clone();
                    array = Rc::new(RefCell::new(copy));
                }
                for element in &mut array.borrow_mut().elements {
                    self.own_nested(element, depth, cells)?;
                }
                Ok(Value::Array(array))
            }
            Value::Udt(mut udt) => {
                if Rc::strong_count(&udt) > holders {
                    self.charge_copy(udt.borrow().fields.len(), cells)?;
                    let copy = udt.borrow().clone();
                    udt = Rc::new(RefCell::new(copy));
                }
                for field in udt.borrow_mut().fields.values_mut() {
                    self.own_nested(&mut field.value, depth, cells)?;
                }
                Ok(Value::Udt(udt))
            }
            other => Ok(other),
        }
    }

    fn own_nested(
        &mut self,
        slot: &mut Value,
        depth: usize,
        cells: &mut usize,
    ) -> Result<(), RuntimeError> {
        if matches!(slot, Value::Array(_) | Value::Udt(_)) {
            let nested = std::mem::replace(slot, Value::Empty);
            *slot = self.own_container(nested, 1, depth + 1, cells)?;
        }
        Ok(())
    }

    /// Charges a copy before it happens. One assignment copies at most
    /// `max_array_cells` elements, summed over all nested arrays.
    fn charge_copy(&mut self, len: usize, cells: &mut usize) -> Result<(), RuntimeError> {
        *cells = cells.saturating_add(len);
        self.check_array_cells(*cells)?;
        let steps = u64::try_from(len / COPIED_CELLS_PER_STEP).unwrap_or(u64::MAX);
        self.steps = self.steps.saturating_add(steps);
        self.tick()
    }
}
