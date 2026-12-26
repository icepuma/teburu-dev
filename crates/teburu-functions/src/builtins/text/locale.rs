use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_raw, arg_value,
    byte_bound_text, coerce_to_number, coerce_to_text, lift_unary_with_fuel,
};

use teburu_calc::coerce::{to_fullwidth, to_halfwidth};

fn width_transform(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    fullwidth: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match byte_bound_text(value, &locale) {
        Value::Text(text) => Value::Text(if fullwidth {
            to_fullwidth(&text)
        } else {
            to_halfwidth(&text)
        }),
        other => other,
    })
}

pub(super) fn fn_asc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    width_transform(ctx, args, false)
}

pub(super) fn fn_dbcs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    width_transform(ctx, args, true)
}

const THAI_DIGITS: [&str; 10] = [
    "ศูนย์",
    "หนึ่ง",
    "สอง",
    "สาม",
    "สี่",
    "ห้า",
    "หก",
    "เจ็ด",
    "แปด",
    "เก้า",
];

const THAI_POSITIONS: [&str; 6] = ["", "สิบ", "ร้อย", "พัน", "หมื่น", "แสน"];

const MAX_BAHT_INTEGER: f64 = 999_999_999_999.0;

fn thai_six_digit(mut group: u32, higher_groups: bool) -> String {
    let mut result = String::new();
    let mut emitted_higher = false;
    for position in (0..=5).rev() {
        let power = 10u32.pow(position as u32);
        let digit = (group / power) % 10;
        if digit == 0 {
            continue;
        }
        let word = THAI_DIGITS[digit as usize];
        match position {
            0 => {
                if digit == 1 && (emitted_higher || higher_groups) {
                    result.push_str("เอ็ด");
                } else {
                    result.push_str(word);
                }
            }
            1 => {
                if digit == 1 {
                    result.push_str("สิบ");
                } else if digit == 2 {
                    result.push_str("ยี่สิบ");
                } else {
                    result.push_str(word);
                    result.push_str("สิบ");
                }
            }
            _ => {
                result.push_str(word);
                result.push_str(THAI_POSITIONS[position as usize]);
            }
        }
        emitted_higher = true;
        group %= power;
    }
    result
}

fn thai_integer_text(mut value: u64) -> String {
    if value == 0 {
        return "ศูนย์".to_owned();
    }
    let mut chunks = Vec::new();
    while value > 0 {
        chunks.push((value % 1_000_000) as u32);
        value /= 1_000_000;
    }
    let mut output = String::new();
    for index in (0..chunks.len()).rev() {
        let chunk = chunks[index];
        if chunk == 0 {
            continue;
        }
        let higher_nonzero = chunks[index + 1..].iter().any(|value| *value != 0);
        output.push_str(&thai_six_digit(chunk, higher_nonzero));
        for _ in 0..index {
            output.push_str("ล้าน");
        }
    }
    output
}

fn baht_text(number: f64) -> Result<String, ExcelError> {
    if !number.is_finite() {
        return Err(ExcelError::Num);
    }
    if number.abs() > MAX_BAHT_INTEGER {
        return Err(ExcelError::Num);
    }
    let negative = number < 0.0;
    // Add a tiny decimal tie tolerance before rounding to satang so values
    // such as 1.005 (binary 1.0049999999999999) round as users expect.
    let scaled = (number.abs() * 100.0 + 1e-9).round();
    if !scaled.is_finite() || scaled < 0.0 {
        return Err(ExcelError::Num);
    }
    let total_satang = scaled as u64;
    let integer = total_satang / 100;
    let satang = total_satang % 100;
    if integer > 999_999_999_999 {
        return Err(ExcelError::Num);
    }
    let mut output = String::new();
    if negative && total_satang != 0 {
        output.push_str("ลบ");
    }
    output.push_str(&thai_integer_text(integer));
    output.push_str("บาท");
    if satang == 0 {
        output.push_str("ถ้วน");
    } else {
        output.push_str(&thai_integer_text(satang));
        output.push_str("สตางค์");
    }
    Ok(output)
}

pub(super) fn fn_bahttext(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match baht_text(number) {
                Ok(text) => Value::Text(text),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_phonetic(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = match arg_raw(ctx, args, 0)? {
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Err(ExcelError::Na.into());
            };
            let addr = area.top_left();
            let value = ctx.cell_value(&area.sheet_id, addr)?;
            // An input override can replace the imported text at this address.
            if let Value::Text(text) = &value
                && let Some(sheet) = ctx.workbook().sheet(&area.sheet_id)
                && let Some(guide) = sheet.data().phonetic(addr)
                && matches!(sheet.cell(addr).and_then(teburu_core::Cell::value),Some(teburu_core::CellValue::Text(base)) if base==text)
            {
                return Ok(Value::Text(guide.to_owned()));
            }
            value
        }
        value => value,
    };
    let scalar = match &value {
        Value::Array(array) => array.get(0, 0).unwrap_or(&Value::Empty),
        other => other,
    };
    Ok(Value::Text(coerce_to_text(scalar, ctx.locale())?))
}
