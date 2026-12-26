use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_number, arg_number_or,
    arg_value, coerce_to_number, coerce_to_text, lift_unary_with_fuel, number_value, trunc_i64,
};

fn digit_char(digit: u32) -> char {
    const DIGITS: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    DIGITS
        .get(usize::try_from(digit).unwrap_or(0))
        .map_or('0', |byte| char::from(*byte))
}

fn digit_value(ch: char) -> Option<u32> {
    match ch.to_ascii_uppercase() {
        '0'..='9' => Some(u32::from(ch) - u32::from('0')),
        'A'..='Z' => Some(u32::from(ch) - u32::from('A') + 10),
        _ => None,
    }
}

fn base_text(number: f64, radix: u32, min_length: usize) -> Result<String, ExcelError> {
    let Some(number) = trunc_i64(number) else {
        return Err(ExcelError::Num);
    };
    if !(0..=9_007_199_254_740_992i64).contains(&number) {
        return Err(ExcelError::Num);
    }
    let mut number = number as u64;
    let mut digits = Vec::new();
    loop {
        digits.push(digit_char((number % u64::from(radix)) as u32));
        number /= u64::from(radix);
        if number == 0 {
            break;
        }
    }
    while digits.len() < min_length {
        digits.push('0');
    }
    digits.reverse();
    Ok(digits.into_iter().collect())
}

pub(super) fn fn_base(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let radix = arg_number(ctx, args, 1)?;
    let min_length = arg_number_or(ctx, args, 2, 0.0)?;
    if !radix.is_finite() || !(2.0..=36.0).contains(&radix) {
        return Err(ExcelError::Num.into());
    }
    let radix = radix.trunc() as u32;
    if !min_length.is_finite() || min_length < 0.0 {
        return Err(ExcelError::Num.into());
    }
    if min_length > 255.0 {
        return Err(ExcelError::Value.into());
    }
    let min_length = min_length.trunc() as usize;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match base_text(number, radix, min_length) {
                Ok(text) => Value::Text(text),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_decimal(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let radix = arg_number(ctx, args, 1)?;
    if !radix.is_finite() || !(2.0..=36.0).contains(&radix) {
        return Err(ExcelError::Num.into());
    }
    let radix = radix.trunc() as u32;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match decimal_text(&text, radix) {
                Ok(number) => number_value(number),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn decimal_text(text: &str, radix: u32) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0.0);
    }
    let (negative, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };
    let body = if radix == 16 {
        body.strip_prefix("0x")
            .or_else(|| body.strip_prefix("0X"))
            .unwrap_or(body)
    } else if radix == 2 {
        body.strip_prefix("0b")
            .or_else(|| body.strip_prefix("0B"))
            .unwrap_or(body)
    } else {
        body
    };
    if body.is_empty() {
        return Err(ExcelError::Num);
    }
    let mut value = 0f64;
    for ch in body.chars() {
        let Some(digit) = digit_value(ch) else {
            return Err(ExcelError::Num);
        };
        if digit >= radix {
            return Err(ExcelError::Num);
        }
        value = value * f64::from(radix) + f64::from(digit);
        if value > 9_007_199_254_740_992.0 {
            return Err(ExcelError::Num);
        }
    }
    Ok(if negative { -value } else { value })
}

const ROMAN_CLASSIC: &[(i32, &str)] = &[
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM1: &[(i32, &str)] = &[
    (1000, "M"),
    (950, "LM"),
    (500, "D"),
    (450, "LD"),
    (100, "C"),
    (95, "VC"),
    (50, "L"),
    (45, "VL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM2: &[(i32, &str)] = &[
    (1000, "M"),
    (990, "XM"),
    (500, "D"),
    (490, "XD"),
    (100, "C"),
    (99, "IC"),
    (50, "L"),
    (49, "IL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM3: &[(i32, &str)] = &[
    (1000, "M"),
    (995, "VM"),
    (500, "D"),
    (495, "VD"),
    (100, "C"),
    (95, "VC"),
    (50, "L"),
    (45, "VL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM4: &[(i32, &str)] = &[
    (1000, "M"),
    (999, "IM"),
    (500, "D"),
    (499, "ID"),
    (100, "C"),
    (99, "IC"),
    (50, "L"),
    (49, "IL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

fn roman_table(form: i64) -> Option<&'static [(i32, &'static str)]> {
    match form {
        0 => Some(ROMAN_CLASSIC),
        1 => Some(ROMAN_FORM1),
        2 => Some(ROMAN_FORM2),
        3 => Some(ROMAN_FORM3),
        4 => Some(ROMAN_FORM4),
        _ => None,
    }
}

pub(super) fn fn_roman(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let form = arg_number_or(ctx, args, 1, 0.0)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    if !form.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let Some(table) = roman_table(form.trunc() as i64) else {
        return Err(ExcelError::Value.into());
    };
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if !number.is_finite() {
                    return Value::Error(ExcelError::Value);
                }
                let number = number.trunc();
                if !(0.0..=3999.0).contains(&number) {
                    return Value::Error(ExcelError::Value);
                }
                let mut remaining = number as i32;
                let mut result = String::new();
                for (amount, symbol) in table {
                    while remaining >= *amount {
                        result.push_str(symbol);
                        remaining -= *amount;
                    }
                }
                Value::Text(result)
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn roman_value(ch: char) -> Option<i32> {
    match ch.to_ascii_uppercase() {
        'I' => Some(1),
        'V' => Some(5),
        'X' => Some(10),
        'L' => Some(50),
        'C' => Some(100),
        'D' => Some(500),
        'M' => Some(1000),
        _ => None,
    }
}

fn arabic_value(text: &str) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0.0);
    }
    let (negative, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else {
        (false, trimmed)
    };
    if body.is_empty() {
        return Err(ExcelError::Value);
    }
    let mut values = Vec::with_capacity(body.len());
    for ch in body.chars() {
        let Some(value) = roman_value(ch) else {
            return Err(ExcelError::Value);
        };
        values.push(value);
    }
    let mut total = 0i32;
    for (index, value) in values.iter().enumerate() {
        if values.get(index + 1).is_some_and(|next| *next > *value) {
            total -= *value;
        } else {
            total += *value;
        }
    }
    if total > 3999 {
        return Err(ExcelError::Value);
    }
    Ok(if negative {
        -f64::from(total)
    } else {
        f64::from(total)
    })
}

pub(super) fn fn_arabic(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match arabic_value(&text) {
                Ok(number) => number_value(number),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}
