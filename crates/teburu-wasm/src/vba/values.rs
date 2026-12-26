use super::{
    ArrayDim, JsValue, JsonValue, Map, Rc, RefCell, Value, VbaArray, VbaType, WasmError,
    js_to_json, json,
};

fn vba_value_from_json(value: &JsonValue) -> Result<Value, WasmError> {
    match value {
        JsonValue::Null => Ok(Value::Null),
        JsonValue::Bool(flag) => Ok(Value::Bool(*flag)),
        JsonValue::String(text) => Ok(Value::String(text.clone())),
        JsonValue::Number(number) => {
            if let Some(integer) = number.as_i64() {
                if let Ok(long) = i32::try_from(integer) {
                    Ok(Value::Long(long))
                } else {
                    Ok(Value::LongLong(integer))
                }
            } else if let Some(float) = number.as_f64() {
                if float.is_finite() {
                    Ok(Value::Double(float))
                } else {
                    Err(WasmError::invalid_argument(
                        "VBA numeric argument must be finite",
                    ))
                }
            } else {
                Err(WasmError::invalid_argument(
                    "VBA numeric argument is not representable",
                ))
            }
        }
        JsonValue::Array(items) => {
            let mut rows: Vec<Vec<Value>> = Vec::new();
            let mut all_rows = !items.is_empty();
            for item in items {
                if let JsonValue::Array(row) = item {
                    let mut converted = Vec::with_capacity(row.len());
                    for cell in row {
                        converted.push(vba_value_from_json(cell)?);
                    }
                    rows.push(converted);
                } else {
                    all_rows = false;
                    break;
                }
            }
            if all_rows && !rows.is_empty() {
                let cols = rows.first().map_or(0, Vec::len);
                let mut elements = Vec::new();
                for row in &rows {
                    if row.len() != cols {
                        return Err(WasmError::invalid_argument("ragged VBA array argument"));
                    }
                    elements.extend(row.iter().cloned());
                }
                let row_count = i32::try_from(rows.len())
                    .map_err(|_| WasmError::invalid_argument("VBA array is too large"))?;
                let col_count = i32::try_from(cols)
                    .map_err(|_| WasmError::invalid_argument("VBA array is too large"))?;
                Ok(Value::Array(Rc::new(RefCell::new(VbaArray {
                    dims: vec![
                        ArrayDim {
                            lower: 0,
                            upper: row_count - 1,
                        },
                        ArrayDim {
                            lower: 0,
                            upper: col_count - 1,
                        },
                    ],
                    elements,
                    base_type: VbaType::Variant,
                }))))
            } else if items.is_empty() {
                Ok(Value::Array(Rc::new(RefCell::new(VbaArray::unallocated(
                    VbaType::Variant,
                )))))
            } else {
                let mut elements = Vec::with_capacity(items.len());
                for item in items {
                    elements.push(vba_value_from_json(item)?);
                }
                let upper = i32::try_from(elements.len())
                    .map_err(|_| WasmError::invalid_argument("VBA array is too large"))?
                    - 1;
                Ok(Value::Array(Rc::new(RefCell::new(VbaArray {
                    dims: vec![ArrayDim { lower: 0, upper }],
                    elements,
                    base_type: VbaType::Variant,
                }))))
            }
        }
        JsonValue::Object(object) => {
            if let Some(kind) = object
                .get("type")
                .or_else(|| object.get("vbType"))
                .and_then(JsonValue::as_str)
            {
                let inner = object.get("value").unwrap_or(&JsonValue::Null);
                return typed_vba_value(kind, inner);
            }
            Err(WasmError::invalid_argument(
                "object VBA argument must use {type, value} typed Variant envelope",
            ))
        }
    }
}

fn typed_vba_value(kind: &str, value: &JsonValue) -> Result<Value, WasmError> {
    let as_number = || -> Result<f64, WasmError> {
        value
            .as_f64()
            .filter(|number| number.is_finite())
            .ok_or_else(|| WasmError::invalid_argument("VBA numeric argument must be finite"))
    };
    let as_int = || -> Result<i64, WasmError> {
        value
            .as_i64()
            .ok_or_else(|| WasmError::invalid_argument("VBA integer argument must be an integer"))
    };
    let as_text = || -> Result<String, WasmError> {
        value
            .as_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| WasmError::invalid_argument("VBA argument must be a string"))
    };
    match kind.to_ascii_lowercase().as_str() {
        "empty" => Ok(Value::Empty),
        "null" => Ok(Value::Null),
        "bool" | "boolean" => Ok(Value::Bool(value.as_bool().ok_or_else(|| {
            WasmError::invalid_argument("VBA boolean argument must be a bool")
        })?)),
        "byte" => {
            let integer = as_int()?;
            let byte = u8::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA Byte out of range"))?;
            Ok(Value::Byte(byte))
        }
        "integer" => {
            let integer = as_int()?;
            let value = i16::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA Integer out of range"))?;
            Ok(Value::Integer(value))
        }
        "long" => {
            let integer = as_int()?;
            let value = i32::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA Long out of range"))?;
            Ok(Value::Long(value))
        }
        "longlong" => Ok(Value::LongLong(as_int()?)),
        "longptr" => Ok(Value::LongPtr(as_int()?)),
        "single" => {
            let single = as_number()? as f32;
            if !single.is_finite() {
                return Err(WasmError::invalid_argument("VBA Single out of range"));
            }
            Ok(Value::Single(single))
        }
        "double" => Ok(Value::Double(as_number()?)),
        "currency" => {
            const MIN_SCALED: f64 = -9_223_372_036_854_775_808.0;
            const MAX_SCALED_EXCL: f64 = 9_223_372_036_854_775_808.0;
            let number = as_number()?;
            let scaled = (number * 10_000.0).round();
            if !scaled.is_finite() || !(MIN_SCALED..MAX_SCALED_EXCL).contains(&scaled) {
                return Err(WasmError::invalid_argument("VBA Currency out of range"));
            }
            Ok(Value::Currency(scaled as i64))
        }
        "decimal" => {
            let text = as_text()?;
            let decimal = teburu::teburu_vba::Decimal::parse(&text)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            Ok(Value::Decimal(decimal))
        }
        "date" => Ok(Value::Date(as_number()?)),
        "string" => Ok(Value::String(as_text()?)),
        "error" => {
            let integer = as_int()?;
            let number = i32::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA error number out of range"))?;
            Ok(Value::Error(number))
        }
        other => Err(WasmError::invalid_argument(format!(
            "unknown typed VBA argument type {other:?}"
        ))),
    }
}

pub(super) fn vba_value_to_json(value: &Value) -> JsonValue {
    json!({
        "type": value.type_name(),
        "value": vba_raw_value_to_json(value),
    })
}

fn vba_raw_value_to_json(value: &Value) -> JsonValue {
    match value {
        Value::Empty | Value::Null | Value::Missing => JsonValue::Null,
        Value::Bool(flag) => JsonValue::Bool(*flag),
        Value::Byte(number) => json!(number),
        Value::Integer(number) => json!(number),
        Value::Long(number) => json!(number),
        Value::LongLong(number) | Value::LongPtr(number) => json!(number),
        Value::Single(number) => serde_json::Number::from_f64(f64::from(*number))
            .map_or(JsonValue::Null, JsonValue::Number),
        Value::Double(number) => {
            serde_json::Number::from_f64(*number).map_or(JsonValue::Null, JsonValue::Number)
        }
        Value::Currency(number) => json!(*number as f64 / 10_000.0),
        Value::Decimal(decimal) => JsonValue::String(decimal.to_plain_string()),
        Value::Date(serial) => {
            serde_json::Number::from_f64(*serial).map_or(JsonValue::Null, JsonValue::Number)
        }
        Value::String(text) => JsonValue::String(text.clone()),
        Value::Error(number) => json!({
            "number": number,
            "description": teburu::teburu_vba::vba_error_description(*number),
        }),
        Value::Object(object) => json!({
            "object": object.as_ref().map_or_else(|| "Nothing".to_owned(), teburu::teburu_vba::ObjectRef::describe),
        }),
        Value::Array(array) => match array.try_borrow() {
            Ok(array) => {
                let dims = &array.dims;
                if dims.len() == 2 {
                    let cols = dims[1].len();
                    let mut rows = Vec::new();
                    let mut index = 0usize;
                    while index < array.elements.len() {
                        let end = (index + cols).min(array.elements.len());
                        rows.push(JsonValue::Array(
                            array.elements[index..end]
                                .iter()
                                .map(vba_raw_value_to_json)
                                .collect(),
                        ));
                        index = end;
                        if cols == 0 {
                            break;
                        }
                    }
                    JsonValue::Array(rows)
                } else {
                    JsonValue::Array(array.elements.iter().map(vba_raw_value_to_json).collect())
                }
            }
            Err(_) => JsonValue::Null,
        },
        Value::Udt(udt) => match udt.try_borrow() {
            Ok(udt) => {
                let mut map = Map::new();
                map.insert(
                    "typeName".to_owned(),
                    JsonValue::String(udt.type_name.clone()),
                );
                let mut fields = Map::new();
                for (name, field) in &udt.fields {
                    fields.insert(name.clone(), vba_raw_value_to_json(&field.value));
                }
                map.insert("fields".to_owned(), JsonValue::Object(fields));
                JsonValue::Object(map)
            }
            Err(_) => JsonValue::Null,
        },
    }
}

pub(super) fn vba_args_from_js(args: Option<JsValue>) -> Result<Vec<Value>, WasmError> {
    let Some(args) = args else {
        return Ok(Vec::new());
    };
    if args.is_undefined() || args.is_null() {
        return Ok(Vec::new());
    }
    let json = js_to_json(args)?;
    match json {
        JsonValue::Array(items) => items.iter().map(vba_value_from_json).collect(),
        other => Ok(vec![vba_value_from_json(&other)?]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_single_and_currency_reject_overflow() {
        assert!(matches!(
            typed_vba_value("single", &json!(1.5)).expect("valid single"),
            Value::Single(_)
        ));
        assert!(matches!(
            typed_vba_value("currency", &json!(123.4567)).expect("valid currency"),
            Value::Currency(1_234_567)
        ));
        for (kind, value) in [
            ("single", json!(1e308)),
            ("single", json!(-1e308)),
            ("currency", json!(1e20)),
            ("currency", json!(-1e20)),
        ] {
            let err = typed_vba_value(kind, &value).expect_err("overflow must fail");
            assert_eq!(err.code, "teburu.invalid_argument");
        }
    }
}
