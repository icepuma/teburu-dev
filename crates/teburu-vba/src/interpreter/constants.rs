use super::{
    ArrayBound, ArrayDim, BTreeMap, Decimal, Expr, ExprKind, Literal, NumberBase, NumberLiteral,
    OptionCompare, Value, ValueError, VbaType, datetime, error_number,
};

pub(super) const COMPILE_MAX_ARRAY_CELLS: usize = 1_000_000;

pub(super) fn fixed_bounds_cells(bounds: &[ArrayDim]) -> usize {
    let mut total = 1usize;
    for dim in bounds {
        if dim.upper < dim.lower {
            return 0;
        }
        let Some(len) = dim.checked_len() else {
            return usize::MAX;
        };
        total = total.saturating_mul(len);
    }
    total
}

pub(super) fn eval_bounds_const(
    bounds: &[ArrayBound],
    base: u8,
    env: &BTreeMap<String, Value>,
) -> Result<Vec<ArrayDim>, String> {
    let mut dims = Vec::with_capacity(bounds.len());
    for bound in bounds {
        let lower = match &bound.lower {
            Some(expr) => const_eval_i32(expr, env)?,
            None => i32::from(base),
        };
        let upper = const_eval_i32(&bound.upper, env)?;
        dims.push(ArrayDim { lower, upper });
    }
    let cells = fixed_bounds_cells(&dims);
    if cells > COMPILE_MAX_ARRAY_CELLS {
        return Err(format!(
            "fixed array exceeds compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}"
        ));
    }
    Ok(dims)
}

fn const_eval_i32(expr: &Expr, env: &BTreeMap<String, Value>) -> Result<i32, String> {
    let value = const_eval_expr(expr, env)?;
    let number = value
        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
        .map_err(|error| error.message)?;
    Ok(number as i32)
}

pub(super) fn const_eval_expr(expr: &Expr, env: &BTreeMap<String, Value>) -> Result<Value, String> {
    match &expr.kind {
        ExprKind::Literal(literal) => match literal {
            Literal::Number(number) => {
                number_literal_to_value(number).map_err(|error| error.message)
            }
            Literal::String(text) => Ok(Value::String(text.clone())),
            Literal::DateLiteral(text) => datetime::parse_date_text(text)
                .map(Value::Date)
                .ok_or_else(|| format!("invalid date literal '#{text}#'")),
            Literal::Bool(value) => Ok(Value::Bool(*value)),
            Literal::Empty => Ok(Value::Empty),
            Literal::Null => Ok(Value::Null),
            Literal::Nothing => Ok(Value::Object(None)),
        },
        ExprKind::Name { name, .. } => {
            let lower = name.to_ascii_lowercase();
            if let Some(value) = env.get(&lower) {
                return Ok(value.clone());
            }
            if let Some(value) = crate::stdlib::intrinsic_constant(&lower) {
                return Ok(value);
            }
            Err(format!("name '{name}' is not a constant"))
        }
        ExprKind::Paren(inner) => const_eval_expr(inner, env),
        ExprKind::Unary { op, operand } => {
            let value = const_eval_expr(operand, env)?;
            value.unary(*op).map_err(|error| error.message)
        }
        ExprKind::Binary { op, left, right } => {
            let left = const_eval_expr(left, env)?;
            let right = const_eval_expr(right, env)?;
            left.binary(op, &right, OptionCompare::Binary)
                .map_err(|error| error.message)
        }
        _ => Err("expression is not supported in a constant context".to_string()),
    }
}

/// Converts a lexer numeric literal into a typed [`Value`].
pub(crate) fn number_literal_to_value(number: &NumberLiteral) -> Result<Value, ValueError> {
    let suffix = number.suffix;
    let raw = number.raw.as_str();
    if matches!(number.base, NumberBase::Hex | NumberBase::Octal) {
        let body_start = if raw.len() >= 2 && raw.starts_with('&') {
            2
        } else {
            raw.len()
        };
        let body_end = if suffix.is_some() && raw.len() > body_start {
            raw.len() - 1
        } else {
            raw.len()
        };
        let digits = raw.get(body_start..body_end).unwrap_or("");
        let radix = if matches!(number.base, NumberBase::Octal) {
            8
        } else {
            16
        };
        let unsigned = match u64::from_str_radix(digits, radix) {
            Ok(value) => value,
            Err(_) => match number.value {
                Some(value) => value as u64,
                None => {
                    return Err(ValueError::new(
                        error_number::INVALID_CALL,
                        "invalid numeric literal",
                    ));
                }
            },
        };
        return match suffix {
            Some('%') => Ok(Value::Integer(unsigned as u16 as i16)),
            Some('&') => {
                if unsigned <= u32::MAX as u64 {
                    Ok(Value::Long(unsigned as u32 as i32))
                } else {
                    Ok(Value::LongLong(unsigned as i64))
                }
            }
            Some('!') => Ok(Value::Single(unsigned as f32)),
            Some('#') => Ok(Value::Double(unsigned as f64)),
            Some('@') => Ok(Value::Decimal(Decimal::new(i128::from(unsigned), 0))),
            _ => {
                if unsigned <= 0xFFFF {
                    Ok(Value::Integer(unsigned as u16 as i16))
                } else if unsigned <= u32::MAX as u64 {
                    Ok(Value::Long(unsigned as u32 as i32))
                } else {
                    Ok(Value::LongLong(unsigned as i64))
                }
            }
        };
    }
    let numeric_text = if suffix.is_some() && raw.len() > 1 {
        &raw[..raw.len() - 1]
    } else {
        raw
    };
    let is_float = number.is_float
        || numeric_text.contains('.')
        || numeric_text.contains('e')
        || numeric_text.contains('E');
    if let Some(suffix) = suffix {
        let parsed = number
            .value
            .or_else(|| numeric_text.parse::<f64>().ok().filter(|v| v.is_finite()))
            .ok_or_else(|| ValueError::overflow("numeric literal overflow"))?;
        let value = Value::Double(parsed);
        return match suffix {
            '%' => value.coerce_to(&VbaType::Integer),
            '&' => value.coerce_to(&VbaType::Long),
            '!' => Ok(Value::Single(parsed as f32)),
            '#' => Ok(Value::Double(parsed)),
            '@' => value.coerce_to(&VbaType::Currency),
            _ => Ok(value),
        };
    }
    if !is_float && let Ok(parsed) = numeric_text.parse::<i128>() {
        if let Ok(value) = i16::try_from(parsed) {
            return Ok(Value::Integer(value));
        }
        if let Ok(value) = i32::try_from(parsed) {
            return Ok(Value::Long(value));
        }
        if let Ok(value) = i64::try_from(parsed) {
            return Ok(Value::LongLong(value));
        }
    }
    let value = number
        .value
        .or_else(|| numeric_text.parse::<f64>().ok().filter(|v| v.is_finite()))
        .ok_or_else(|| ValueError::overflow("numeric literal overflow"))?;
    Ok(Value::Double(value))
}
