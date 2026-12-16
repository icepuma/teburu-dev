//! Read and write typed assignment targets.

use super::{
    Rc, RefCell, RuntimeError, UdtValue, Value, ValueError, VbaArray, VbaType, error_number,
};

#[derive(Debug, Clone)]
pub(super) enum LValue {
    Cell {
        cell: Rc<RefCell<Value>>,
        ty: VbaType,
    },
    ArrayElem {
        array: Rc<RefCell<VbaArray>>,
        indices: Vec<i32>,
    },
    UdtField {
        udt: Rc<RefCell<UdtValue>>,
        field_lower: String,
        ty: VbaType,
    },
}

impl LValue {
    pub(super) fn get(&self) -> Result<Value, RuntimeError> {
        match self {
            Self::Cell { cell, .. } => Ok(cell.borrow().clone()),
            Self::ArrayElem { array, indices } => {
                let array_ref = array.borrow();
                Ok(array_ref.get(indices)?)
            }
            Self::UdtField {
                udt, field_lower, ..
            } => {
                let udt_ref = udt.borrow();
                let field = udt_ref.fields.get(field_lower).ok_or_else(|| {
                    RuntimeError::vba(error_number::OBJECT_UNSUPPORTED, "UDT field not found")
                })?;
                Ok(field.value.clone())
            }
        }
    }

    pub(super) fn set(&self, value: Value) -> Result<(), RuntimeError> {
        match self {
            Self::Cell { cell, ty } => {
                let converted = convert_for_slot(value, ty)?;
                *cell.borrow_mut() = converted;
                Ok(())
            }
            Self::ArrayElem { array, indices } => {
                let base_type = array.borrow().base_type.clone();
                let converted = if matches!(base_type, VbaType::Variant) {
                    value
                } else {
                    value.coerce_to(&base_type)?
                };
                array.borrow_mut().set_raw(indices, converted)?;
                Ok(())
            }
            Self::UdtField {
                udt,
                field_lower,
                ty,
            } => {
                let converted = convert_for_slot(value, ty)?;
                let mut udt_ref = udt.borrow_mut();
                let field = udt_ref.fields.get_mut(field_lower).ok_or_else(|| {
                    RuntimeError::vba(error_number::OBJECT_UNSUPPORTED, "UDT field not found")
                })?;
                field.value = converted;
                Ok(())
            }
        }
    }

    pub(super) fn cell(&self) -> Option<Rc<RefCell<Value>>> {
        match self {
            Self::Cell { cell, .. } => Some(Rc::clone(cell)),
            _ => None,
        }
    }
}

pub(super) fn convert_for_slot(value: Value, ty: &VbaType) -> Result<Value, RuntimeError> {
    match ty {
        VbaType::Variant | VbaType::Empty => Ok(value),
        VbaType::Array(_) => match value {
            Value::Array(_) | Value::Empty => Ok(value),
            _ => Err(ValueError::type_mismatch("array variable requires an array value").into()),
        },
        VbaType::Null => Ok(Value::Null),
        other => Ok(value.coerce_to(other)?),
    }
}
