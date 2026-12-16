//! Shared capability payload decoding for cube, web, and external functions.
//!
//! Host environments inject capabilities as deterministic string values via
//! [`teburu_calc::env::CalcEnvironment::capability`]. Built-in capability functions
//! use a small, documented payload grammar:
//!
//! * plain text -> text value;
//! * a string parsing as a finite number -> numeric value;
//! * `num:...`, `text:...`/`str:...`, `bool:TRUE|FALSE` explicit typing;
//! * `array:row1c1,row1c2;row2c1,row2c2` -> bounded 2D array (quote cells with
//!   `"..."` and double embedded quotes to force text);
//! * `pending` / `#GETTING_DATA` -> transient `#GETTING_DATA`;
//! * `enabled` / `ready` / `mock` -> capability available but no mock payload
//!   yet, mapped to `#GETTING_DATA`;
//! * any Excel error literal (`#N/A`, `#BLOCKED!`, ...) -> that error value.
//!
//! Specific call responses are looked up as
//! `<capability>.<FUNCTION>.<arguments joined by |>` then
//! `<capability>.<FUNCTION>`, before falling back to the base capability
//! payload. A missing required capability records a `TB-CALC-CAPABILITY-UNAVAILABLE`
//! diagnostic through [`teburu_calc::registry::FunctionContext::record_capability_issue`].

use teburu_core::value::ExcelError;

use teburu_calc::registry::FunctionContext;
use teburu_calc::value::{Array, Value};

pub(crate) enum CapabilityLookup {
    Missing,
    Pending,
    Value(Value),
}

fn parse_cell(raw: &str) -> Value {
    let cell = raw.trim();
    if cell.is_empty() {
        return Value::Empty;
    }
    if cell.len() >= 2 && cell.starts_with('"') && cell.ends_with('"') {
        let inner = &cell[1..cell.len() - 1];
        return Value::Text(inner.replace("\"\"", "\""));
    }
    if let Ok(number) = cell.parse::<f64>()
        && number.is_finite()
    {
        return Value::Number(number);
    }
    Value::Text(cell.to_owned())
}

pub(crate) fn parse_payload(raw: &str) -> Value {
    let text = raw.trim();
    let lower = text.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "pending"
            | "waiting"
            | "getting_data"
            | "#getting_data"
            | "enabled"
            | "ready"
            | "mock"
            | "ok"
    ) {
        return Value::Error(ExcelError::GettingData);
    }
    if matches!(lower.as_str(), "blocked" | "denied" | "#blocked!") {
        return Value::Error(ExcelError::Blocked);
    }
    if let Ok(error) = ExcelError::parse(text) {
        return Value::Error(error);
    }
    if let Some(rest) = text.strip_prefix("num:") {
        return match rest.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => Value::Number(number),
            _ => Value::Error(ExcelError::Value),
        };
    }
    if let Some(rest) = text
        .strip_prefix("text:")
        .or_else(|| text.strip_prefix("str:"))
    {
        return Value::Text(rest.to_owned());
    }
    if let Some(rest) = text.strip_prefix("bool:") {
        return match rest.trim().to_ascii_uppercase().as_str() {
            "TRUE" | "1" => Value::Bool(true),
            "FALSE" | "0" => Value::Bool(false),
            _ => Value::Error(ExcelError::Value),
        };
    }
    if let Some(rest) = text.strip_prefix("array:") {
        let rows: Vec<&str> = rest.split(';').collect();
        let width = rows.first().map_or(0, |row| row.split(',').count());
        if rows.is_empty() || width == 0 {
            return Value::Error(ExcelError::Value);
        }
        let mut values = Vec::with_capacity(rows.len().saturating_mul(width));
        for row in &rows {
            let cells: Vec<&str> = row.split(',').collect();
            if cells.len() != width {
                return Value::Error(ExcelError::Value);
            }
            for cell in cells {
                values.push(parse_cell(cell));
            }
        }
        return match Array::new_bounded(rows.len(), width, values, 100_000) {
            Ok(array) => Value::Array(array),
            Err(_) => Value::Error(ExcelError::Value),
        };
    }
    if let Ok(number) = text.parse::<f64>()
        && number.is_finite()
    {
        return Value::Number(number);
    }
    Value::Text(text.to_owned())
}

/// Looks up a capability response using deterministic function/argument keys.
///
/// `argument_key` is the canonical `|`-joined string of evaluated arguments
/// (empty when the call has no arguments). Invalid or denied calls are reported
/// as `Missing` after recording a capability diagnostic.
pub(crate) fn lookup_capability(
    ctx: &mut dyn FunctionContext,
    function: &str,
    required: &[&str],
    argument_key: &str,
) -> CapabilityLookup {
    for capability in required {
        if ctx.capability(capability).is_none() {
            ctx.record_capability_issue(function, capability);
            return CapabilityLookup::Missing;
        }
    }
    for capability in required {
        let keyed = if argument_key.is_empty() {
            format!("{capability}.{function}")
        } else {
            format!("{capability}.{function}.{argument_key}")
        };
        if let Some(payload) = ctx.capability(&keyed) {
            return decode_payload(&payload);
        }
        let by_function = format!("{capability}.{function}");
        if let Some(payload) = ctx.capability(&by_function) {
            return decode_payload(&payload);
        }
    }
    let mut fallback: Option<String> = None;
    for capability in required {
        if let Some(payload) = ctx.capability(capability) {
            fallback = Some(payload);
            break;
        }
    }
    match fallback {
        Some(payload) => decode_payload(&payload),
        None => CapabilityLookup::Missing,
    }
}

fn decode_payload(payload: &str) -> CapabilityLookup {
    let value = parse_payload(payload);
    match value {
        Value::Error(ExcelError::GettingData) => CapabilityLookup::Pending,
        Value::Error(ExcelError::Blocked) => {
            // Payload-level blocked state is represented as a capability denial
            // value; keep the Excel error visible.
            CapabilityLookup::Value(Value::Error(ExcelError::Blocked))
        }
        other => CapabilityLookup::Value(other),
    }
}

/// Joins evaluated text arguments with `|` for capability lookup keys.
///
/// # Errors
///
/// Propagates Excel error values as `FunctionError::Excel`.
pub(crate) fn argument_key_from_values(
    values: &[Value],
    locale: &teburu_calc::coerce::Locale,
) -> Result<String, ExcelError> {
    let mut parts = Vec::with_capacity(values.len());
    for value in values {
        parts.push(teburu_calc::coerce::coerce_to_text(value, locale)?);
    }
    Ok(parts.join("|"))
}
