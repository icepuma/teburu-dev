use super::{JsValue, JsonValue, RangeRef, WasmError, WorkbookEvent, js_to_json};

pub(super) fn workbook_event_from_js(value: JsValue) -> Result<WorkbookEvent, WasmError> {
    let json = js_to_json(value)?;
    match json {
        JsonValue::String(name) => parallel_event_from_name(&name, &JsonValue::Null),
        JsonValue::Object(object) => {
            let kind = object
                .get("type")
                .or_else(|| object.get("kind"))
                .or_else(|| object.get("event"))
                .and_then(JsonValue::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| {
                    WasmError::invalid_argument("event object requires a string `type` or `event`")
                })?;
            let value = JsonValue::Object(object);
            parallel_event_from_name(&kind, &value)
        }
        _ => Err(WasmError::invalid_argument(
            "event must be an event name string or object",
        )),
    }
}

fn parallel_event_from_name(name: &str, object: &JsonValue) -> Result<WorkbookEvent, WasmError> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "open" | "workbook_open" => Ok(WorkbookEvent::WorkbookOpen),
        "beforeclose" | "workbook_beforeclose" | "workbook_before_close" => {
            Ok(WorkbookEvent::WorkbookBeforeClose)
        }
        "beforesave" | "workbook_beforesave" | "workbook_before_save" => {
            Ok(WorkbookEvent::WorkbookBeforeSave {
                save_as_ui: object
                    .get("saveAsUI")
                    .or_else(|| object.get("saveAsUi"))
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false),
            })
        }
        "sheetchange" | "sheet_change" | "worksheet_change" => {
            let sheet = object
                .get("sheet")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| WasmError::invalid_argument("sheet change event needs `sheet`"))?;
            let range_text = object
                .get("range")
                .or_else(|| object.get("cell"))
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument("sheet change event needs `range` or `cell`")
                })?;
            let range = if range_text.contains(':') {
                RangeRef::parse_a1(range_text).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid range {range_text:?}: {error}"))
                })?
            } else {
                let addr = teburu::teburu_core::address::CellAddr::parse_a1(range_text).map_err(
                    |error| {
                        WasmError::invalid_argument(format!(
                            "invalid cell address {range_text:?}: {error}"
                        ))
                    },
                )?;
                RangeRef::from_addrs(addr, addr).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid range: {error}"))
                })?
            };
            Ok(WorkbookEvent::SheetChange {
                sheet: sheet.to_owned(),
                range,
            })
        }
        "sheetcalculate" | "sheet_calculate" | "worksheet_calculate" => {
            let sheet = object
                .get("sheet")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument("sheet calculate event needs `sheet`")
                })?;
            Ok(WorkbookEvent::SheetCalculate {
                sheet: sheet.to_owned(),
            })
        }
        other => {
            if let Some(rest) = other.strip_prefix("application_") {
                let application_name = object.get("name").and_then(JsonValue::as_str).map_or_else(
                    || {
                        let mut chars = rest.chars();
                        match chars.next() {
                            Some(first) => {
                                format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                            }
                            None => String::new(),
                        }
                    },
                    ToOwned::to_owned,
                );
                Ok(WorkbookEvent::Application {
                    name: application_name,
                })
            } else {
                Ok(WorkbookEvent::Custom {
                    name: name.to_owned(),
                })
            }
        }
    }
}
