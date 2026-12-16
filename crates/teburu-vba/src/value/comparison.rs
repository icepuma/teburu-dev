use super::{Comparison, OptionCompare, Value, ValueError, decimal_pair, error_number};

fn string_for_compare(value: &Value) -> Result<String, ValueError> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Empty | Value::Missing => Ok(String::new()),
        other => other.to_vba_string(),
    }
}

fn compare_ordering(
    left: &Value,
    right: &Value,
    compare: OptionCompare,
) -> Result<std::cmp::Ordering, ValueError> {
    match (left, right) {
        (Value::String(a), Value::String(b)) => Ok(compare_text(a, b, compare)),
        (Value::String(_), _) | (_, Value::String(_)) => {
            let a = string_for_compare(left)?;
            let b = string_for_compare(right)?;
            Ok(compare_text(&a, &b, compare))
        }
        (Value::Bool(a), Value::Bool(b)) => Ok(a.cmp(b)),
        _ => {
            let left_num = left.as_numeric()?;
            let right_num = right.as_numeric()?;
            if let Some((a, b)) = decimal_pair(left_num, right_num)? {
                return Ok(a.compare(b));
            }
            if left_num.is_float() || right_num.is_float() {
                Ok(left_num
                    .to_f64_value()
                    .partial_cmp(&right_num.to_f64_value())
                    .unwrap_or(std::cmp::Ordering::Equal))
            } else {
                Ok(left_num.signed_integer()?.cmp(&right_num.signed_integer()?))
            }
        }
    }
}

pub(super) fn compare_values(
    left: &Value,
    right: &Value,
    comparison: Comparison,
    compare: OptionCompare,
) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }
    if left.is_error() || right.is_error() {
        if let (Value::Error(a), Value::Error(b)) = (left, right) {
            let ordering = a.cmp(b);
            return Ok(Value::Bool(apply_comparison(ordering, comparison)));
        }
        return Err(ValueError::type_mismatch(
            "error value cannot be compared with non-error value",
        ));
    }
    if matches!(left, Value::Object(_)) || matches!(right, Value::Object(_)) {
        if matches!(left, Value::Object(None))
            && matches!(right, Value::Object(None))
            && matches!(comparison, Comparison::Eq | Comparison::Ne)
        {
            return Ok(Value::Bool(matches!(comparison, Comparison::Eq)));
        }
        return Err(ValueError::new(
            error_number::OBJECT_UNSUPPORTED,
            "objects can only be compared with Is/IsNot",
        ));
    }
    let ordering = match (left, right) {
        (Value::Empty | Value::Missing, other) => {
            let replacement = match other {
                Value::String(_) => Value::String(String::new()),
                Value::Bool(_) => Value::Bool(false),
                _ => Value::Integer(0),
            };
            compare_ordering(&replacement, other, compare)?
        }
        (other, Value::Empty | Value::Missing) => {
            let replacement = match other {
                Value::String(_) => Value::String(String::new()),
                Value::Bool(_) => Value::Bool(false),
                _ => Value::Integer(0),
            };
            compare_ordering(other, &replacement, compare)?
        }
        _ => compare_ordering(left, right, compare)?,
    };
    Ok(Value::Bool(apply_comparison(ordering, comparison)))
}

fn compare_text(a: &str, b: &str, compare: OptionCompare) -> std::cmp::Ordering {
    match compare {
        OptionCompare::Binary => a.cmp(b),
        OptionCompare::Text | OptionCompare::Database => {
            let a_lower = a.to_lowercase();
            let b_lower = b.to_lowercase();
            a_lower.cmp(&b_lower)
        }
    }
}

fn apply_comparison(ordering: std::cmp::Ordering, comparison: Comparison) -> bool {
    match comparison {
        Comparison::Eq => ordering == std::cmp::Ordering::Equal,
        Comparison::Ne => ordering != std::cmp::Ordering::Equal,
        Comparison::Lt => ordering == std::cmp::Ordering::Less,
        Comparison::Le => ordering != std::cmp::Ordering::Greater,
        Comparison::Gt => ordering == std::cmp::Ordering::Greater,
        Comparison::Ge => ordering != std::cmp::Ordering::Less,
    }
}

pub(super) fn identity_compare(
    left: &Value,
    right: &Value,
    negate: bool,
) -> Result<Value, ValueError> {
    if !left.is_object() || !right.is_object() {
        return Err(ValueError::type_mismatch(
            "Is/IsNot requires object operands",
        ));
    }
    let equal = match (left, right) {
        (Value::Object(None), Value::Object(None)) => true,
        (Value::Object(Some(a)), Value::Object(Some(b))) => a == b,
        _ => false,
    };
    Ok(Value::Bool(if negate { !equal } else { equal }))
}
