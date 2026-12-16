use super::{
    Decimal, RuntimeError, Value, arg_optional, arg_required, error_number, require_args, to_f64,
    to_i64, vba,
};

pub(super) fn math_abs(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    Ok(match value {
        Value::Empty | Value::Missing => Value::Integer(0),
        Value::Byte(v) => Value::Byte(*v),
        Value::Integer(v) => Value::Integer(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "Integer Abs overflow"))?,
        ),
        Value::Long(v) => Value::Long(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "Long Abs overflow"))?,
        ),
        Value::LongLong(v) | Value::LongPtr(v) => Value::LongLong(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "LongLong Abs overflow"))?,
        ),
        Value::Single(v) => Value::Single(v.abs()),
        Value::Double(v) => Value::Double(v.abs()),
        Value::Currency(v) => Value::Currency(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "Currency Abs overflow"))?,
        ),
        Value::Decimal(v) => Value::Decimal(Decimal::new(v.coefficient.abs(), v.scale)),
        other => Value::Double(to_f64(other)?.abs()),
    })
}

pub(super) fn math_int_fix(args: &[Value], floor: bool) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let apply = |v: f64| if floor { v.floor() } else { v.trunc() };
    Ok(match value {
        Value::Empty | Value::Missing => Value::Long(0),
        Value::Byte(_)
        | Value::Integer(_)
        | Value::Long(_)
        | Value::LongLong(_)
        | Value::LongPtr(_) => value.clone(),
        Value::Single(v) => Value::Single(apply(f64::from(*v)) as f32),
        Value::Double(v) => Value::Double(apply(*v)),
        Value::Currency(v) => Value::Currency(*v),
        Value::Decimal(_) => Value::Double(apply(to_f64(value)?)),
        other => Value::Double(apply(to_f64(other)?)),
    })
}

pub(super) fn math_round(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let number = to_f64(value)?;
    let digits = match arg_optional(args, 1) {
        Some(value) => to_i64(value, -15, 15)? as i32,
        None => 0,
    };
    let factor = 10f64.powi(digits);
    let result = if digits >= 0 {
        (number * factor).round_ties_even() / factor
    } else {
        (number / factor.abs()).round_ties_even() * factor.abs()
    };
    if !result.is_finite() {
        return Err(vba(error_number::OVERFLOW, "Round overflow"));
    }
    Ok(Value::Double(result))
}

pub(super) fn math_unary(
    args: &[Value],
    name: &str,
    function: impl FnOnce(f64) -> Result<f64, RuntimeError>,
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let number = to_f64(value)?;
    let result = function(number)?;
    if !result.is_finite() {
        return Err(vba(
            error_number::INVALID_CALL,
            format!("{name} result is not finite"),
        ));
    }
    Ok(Value::Double(result))
}
