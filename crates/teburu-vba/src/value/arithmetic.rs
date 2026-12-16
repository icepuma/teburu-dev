use super::{ArithmeticOp, Decimal, IntKind, Numeric, Value, ValueError};

pub(super) fn parse_numeric_string(text: &str) -> Result<f64, ValueError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ValueError::type_mismatch("empty string is not numeric"));
    }
    if let Some(rest) = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
    {
        let value = u64::from_str_radix(rest, 16)
            .map_err(|_| ValueError::type_mismatch("invalid hex string"))?;
        return Ok(value as f64);
    }
    if let Some(rest) = trimmed
        .strip_prefix("&O")
        .or_else(|| trimmed.strip_prefix("&o"))
    {
        let value = u64::from_str_radix(rest, 8)
            .map_err(|_| ValueError::type_mismatch("invalid octal string"))?;
        return Ok(value as f64);
    }
    let parsed: f64 = trimmed
        .parse()
        .map_err(|_| ValueError::type_mismatch(format!("'{text}' is not numeric")))?;
    if !parsed.is_finite() {
        return Err(ValueError::overflow("numeric value is not finite"));
    }
    Ok(parsed)
}

/// Deterministic banker's rounding to an `i64` with range checks.
pub(crate) fn rounded_to_i64(value: f64, min: i128, max: i128) -> Result<i64, ValueError> {
    if !value.is_finite() {
        return Err(ValueError::overflow(
            "non-finite value in integer conversion",
        ));
    }
    let rounded = value.round_ties_even();
    if !rounded.is_finite() || rounded < min as f64 || rounded > max as f64 {
        return Err(ValueError::overflow("integer conversion overflow"));
    }
    Ok(rounded as i64)
}

pub(super) fn format_f64_general(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let text = format!("{value}");
    text
}

pub(super) fn format_currency(value: i64) -> String {
    let negative = value < 0;
    let abs = value.unsigned_abs();
    let whole = abs / 10_000;
    let fraction = abs % 10_000;
    let mut result = String::new();
    if negative {
        result.push('-');
    }
    result.push_str(&whole.to_string());
    if fraction != 0 {
        let mut frac = format!("{fraction:04}");
        while frac.ends_with('0') {
            frac.pop();
        }
        result.push('.');
        result.push_str(&frac);
    }
    result
}

pub(super) fn concat_values(left: &Value, right: &Value) -> Result<Value, ValueError> {
    let left_text = match left {
        Value::Null => String::new(),
        other => other.to_vba_string()?,
    };
    let right_text = match right {
        Value::Null => String::new(),
        other => other.to_vba_string()?,
    };
    Ok(Value::String(format!("{left_text}{right_text}")))
}

pub(super) fn decimal_pair(
    a: Numeric,
    b: Numeric,
) -> Result<Option<(Decimal, Decimal)>, ValueError> {
    if !(matches!(a, Numeric::Decimal(_)) || matches!(b, Numeric::Decimal(_)))
        || matches!(a, Numeric::Single(_) | Numeric::Double(_))
        || matches!(b, Numeric::Single(_) | Numeric::Double(_))
    {
        return Ok(None);
    }
    let exact = |n: Numeric| match n {
        Numeric::Decimal(d) => d.validate(),
        Numeric::Currency(c) => Ok(Decimal::new(i128::from(c), 4)),
        _ => Ok(Decimal::new(i128::from(n.signed_integer()?), 0)),
    };
    Ok(Some((exact(a)?, exact(b)?)))
}

pub(super) fn arithmetic(
    left: &Value,
    right: &Value,
    op: &ArithmeticOp,
) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }
    let left_num = left.as_numeric()?;
    let right_num = right.as_numeric()?;
    if matches!(
        op,
        ArithmeticOp::Add | ArithmeticOp::Sub | ArithmeticOp::Mul | ArithmeticOp::Div
    ) && let Some((a, b)) = decimal_pair(left_num, right_num)?
    {
        return a.calculate(b, op).map(Value::Decimal);
    }
    match op {
        ArithmeticOp::IntDiv | ArithmeticOp::Mod => {
            let a = integer_math_operand(left_num)?;
            let b = integer_math_operand(right_num)?;
            if b == 0 {
                return Err(ValueError::division_by_zero());
            }
            if matches!(op, ArithmeticOp::IntDiv) {
                let quotient = a
                    .checked_div(b)
                    .ok_or_else(|| ValueError::overflow("integer division overflow"))?;
                Ok(Value::Long(match i32::try_from(quotient) {
                    Ok(value) => value,
                    Err(_) => {
                        return Err(ValueError::overflow("integer division result overflow"));
                    }
                }))
            } else {
                let remainder = a
                    .checked_rem(b)
                    .ok_or_else(|| ValueError::overflow("Mod overflow"))?;
                Ok(Value::Long(match i32::try_from(remainder) {
                    Ok(value) => value,
                    Err(_) => {
                        return Err(ValueError::overflow("Mod result overflow"));
                    }
                }))
            }
        }
        ArithmeticOp::Pow => {
            let base = left_num.to_f64_value();
            let exponent = right_num.to_f64_value();
            let result = base.powf(exponent);
            if !result.is_finite() {
                return Err(ValueError::invalid_call(
                    "exponentiation result is not finite",
                ));
            }
            Ok(Value::Double(result))
        }
        ArithmeticOp::Div => {
            let denominator = right_num.to_f64_value();
            if denominator == 0.0 {
                return Err(ValueError::division_by_zero());
            }
            let result = left_num.to_f64_value() / denominator;
            if !result.is_finite() {
                return Err(ValueError::overflow("division overflow"));
            }
            Ok(Value::Double(result))
        }
        ArithmeticOp::Add | ArithmeticOp::Sub | ArithmeticOp::Mul => {
            if left_num.is_float() || right_num.is_float() {
                return float_arithmetic(left_num, right_num, op);
            }
            integer_arithmetic(left_num, right_num, op)
        }
    }
}

fn integer_math_operand(numeric: Numeric) -> Result<i64, ValueError> {
    if let Some(kind) = numeric.integer_kind() {
        let bits = numeric.signed_integer()?;
        return Ok(match kind {
            IntKind::Integer => i64::from(bits as i16),
            IntKind::Long => i64::from(bits as i32),
            IntKind::LongLong => bits,
        });
    }
    let value = numeric.to_f64_value();
    let rounded = value.round_ties_even();
    if !rounded.is_finite() || rounded < f64::from(i32::MIN) || rounded > f64::from(i32::MAX) {
        return Err(ValueError::overflow("integer operand overflow"));
    }
    Ok(i64::from(rounded as i32))
}

fn integer_arithmetic(
    left: Numeric,
    right: Numeric,
    op: &ArithmeticOp,
) -> Result<Value, ValueError> {
    let left_is_bool = left.is_bool();
    let right_is_bool = right.is_bool();
    let left_kind = left.integer_kind().unwrap_or(IntKind::Integer);
    let right_kind = right.integer_kind().unwrap_or(IntKind::Integer);
    let mut result_kind = match (left_kind, right_kind) {
        (IntKind::LongLong, _) | (_, IntKind::LongLong) => IntKind::LongLong,
        (IntKind::Long, _) | (_, IntKind::Long) => IntKind::Long,
        _ => IntKind::Integer,
    };
    if matches!(left, Numeric::Byte(_)) && matches!(right, Numeric::Byte(_)) {
        result_kind = IntKind::Integer;
    }
    let a = left.signed_integer()?;
    let b = right.signed_integer()?;
    let result = match op {
        ArithmeticOp::Add => a.checked_add(b),
        ArithmeticOp::Sub => a.checked_sub(b),
        ArithmeticOp::Mul => a.checked_mul(b),
        _ => None,
    }
    .ok_or_else(|| ValueError::overflow("integer arithmetic overflow"))?;
    let value = result_kind
        .value_from_bits(result)
        .map_err(|_| ValueError::overflow("integer arithmetic overflow"))?;
    if left_is_bool && right_is_bool {
        return Ok(Value::Bool(match value {
            Value::Integer(v) => v != 0,
            Value::Long(v) => v != 0,
            Value::LongLong(v) => v != 0,
            _ => false,
        }));
    }
    Ok(value)
}

fn float_arithmetic(left: Numeric, right: Numeric, op: &ArithmeticOp) -> Result<Value, ValueError> {
    if (matches!(left, Numeric::Currency(_)) || matches!(right, Numeric::Currency(_)))
        && matches!(op, ArithmeticOp::Add | ArithmeticOp::Sub)
        && matches!(left, Numeric::Currency(_))
        && matches!(right, Numeric::Currency(_))
        && let (Numeric::Currency(a), Numeric::Currency(b)) = (left, right)
    {
        let result = match op {
            ArithmeticOp::Add => a.checked_add(b),
            ArithmeticOp::Sub => a.checked_sub(b),
            _ => None,
        };
        return result
            .map(Value::Currency)
            .ok_or_else(|| ValueError::overflow("Currency arithmetic overflow"));
    }
    if (matches!(left, Numeric::Single(_)) || matches!(right, Numeric::Single(_)))
        && !matches!(
            left,
            Numeric::Double(_) | Numeric::Currency(_) | Numeric::Decimal(_)
        )
        && !matches!(
            right,
            Numeric::Double(_) | Numeric::Currency(_) | Numeric::Decimal(_)
        )
    {
        let a = left.to_f64_value() as f32;
        let b = right.to_f64_value() as f32;
        let result = match op {
            ArithmeticOp::Add => a + b,
            ArithmeticOp::Sub => a - b,
            ArithmeticOp::Mul => a * b,
            _ => f32::NAN,
        };
        if !result.is_finite() {
            return Err(ValueError::overflow("Single arithmetic overflow"));
        }
        return Ok(Value::Single(result));
    }
    let a = left.to_f64_value();
    let b = right.to_f64_value();
    let result = match op {
        ArithmeticOp::Add => a + b,
        ArithmeticOp::Sub => a - b,
        ArithmeticOp::Mul => a * b,
        _ => f64::NAN,
    };
    if !result.is_finite() {
        return Err(ValueError::overflow("floating-point arithmetic overflow"));
    }
    Ok(Value::Double(result))
}
