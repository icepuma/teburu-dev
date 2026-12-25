use super::{
    BTreeMap, CapabilityKind, CapabilityRequest, CapabilityResult, ClipboardData,
    ClipboardOperation, FormResponse, JsonValue, Map, WasmError, json, vba_form_spec_json,
    wire_base64,
};

pub(super) fn vba_capability_request_json(request: &CapabilityRequest) -> JsonValue {
    let kind = match &request.kind {
        CapabilityKind::Vfs(operation) => {
            let mut map = Map::new();
            map.insert("kind".to_owned(), json!("vfs"));
            map.insert("operation".to_owned(), json!(operation.name()));
            map.insert("path".to_owned(), json!(operation.path()));
            if let teburu::teburu_vba::VfsOperation::Write { data, .. }
            | teburu::teburu_vba::VfsOperation::Append { data, .. } = operation
            {
                map.insert("dataBase64".to_owned(), json!(wire_base64::encode(data)));
            }
            if let teburu::teburu_vba::VfsOperation::SetAttributes { attributes, .. } = operation {
                map.insert("attributes".into(), json!(attributes));
            }
            JsonValue::Object(map)
        }
        CapabilityKind::Http(http) => json!({
            "kind": "http",
            "method": http.method,
            "url": http.url,
            "headers": http.headers,
            "bodyBase64": wire_base64::encode(http.body.as_deref().unwrap_or(&[])),
            "timeoutMs": http.timeout_ms,
            "followRedirects": http.follow_redirects,
        }),
        CapabilityKind::EnvironmentLookup { name } => json!({
            "kind": "environment_lookup",
            "name": name,
        }),
        CapabilityKind::Clipboard(operation) => match operation {
            ClipboardOperation::ReadText => json!({"kind": "clipboard", "operation": "read_text"}),
            ClipboardOperation::ReadBytes => {
                json!({"kind": "clipboard", "operation": "read_bytes"})
            }
            ClipboardOperation::WriteText(text) => json!({
                "kind": "clipboard",
                "operation": "write_text",
                "text": text,
            }),
            ClipboardOperation::WriteBytes(bytes) => json!({
                "kind": "clipboard",
                "operation": "write_bytes",
                "bytesBase64": wire_base64::encode(bytes),
            }),
        },
        CapabilityKind::FilePicker(picker) => json!({
            "kind": "file_picker",
            "mode": format!("{:?}", picker.mode).to_ascii_lowercase(),
            "multiSelect": picker.multi_select,
            "title": picker.title,
            "initialDir": picker.initial_dir,
            "mediaTypes": picker.media_types,
            "maxBytes": picker.max_bytes,
        }),
        CapabilityKind::FormShow { name, spec } => json!({
            "kind": "form",
            "name": name,
            "spec": vba_form_spec_json(spec),
        }),
        CapabilityKind::HostObject(object) => json!({
            "kind": "host_object",
            "progId": object.prog_id,
            "arguments": object.arguments,
        }),
        CapabilityKind::ExternalData { source, query } => json!({
            "kind": "external_data",
            "source": source,
            "query": query,
        }),
        CapabilityKind::HostControl(operation) => json!({
            "kind": "host_control",
            "operation": operation.name(),
            "milliseconds": operation.milliseconds(),
        }),
    };
    json!({
        "id": request.id,
        "kind": kind.get("kind").cloned().unwrap_or(JsonValue::Null),
        "description": request.description,
        "origin": request.origin,
        "request": kind,
    })
}

pub(super) fn vba_capability_result_from_json(
    value: &JsonValue,
) -> Result<CapabilityResult, WasmError> {
    let object = value
        .as_object()
        .ok_or_else(|| WasmError::invalid_argument("capability result must be an object"))?;
    let kind = object
        .get("kind")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| WasmError::invalid_argument("capability result missing string `kind`"))?;
    match kind {
        "vfs" => {
            let variant = object
                .get("variant")
                .and_then(JsonValue::as_str)
                .unwrap_or("ok");
            let result = match variant {
                "data" => {
                    let bytes = object
                        .get("dataBase64")
                        .and_then(JsonValue::as_str)
                        .map(wire_base64::decode)
                        .transpose()
                        .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                        .unwrap_or_default();
                    teburu::teburu_vba::VfsResult::Data(bytes)
                }
                "exists" => teburu::teburu_vba::VfsResult::Exists(
                    object
                        .get("exists")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false),
                ),
                "listing" => teburu::teburu_vba::VfsResult::Listing(
                    object
                        .get("entries")
                        .and_then(JsonValue::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(JsonValue::as_str)
                                .map(ToOwned::to_owned)
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
                "written" => teburu::teburu_vba::VfsResult::Written(
                    object.get("bytes").and_then(JsonValue::as_u64).unwrap_or(0),
                ),
                "path" => teburu::teburu_vba::VfsResult::Path(
                    object
                        .get("path")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                "metadata" => teburu::teburu_vba::VfsResult::Metadata {
                    attributes: match object.get("attributes") {
                        None => 0,
                        Some(value) => {
                            value.as_u64().filter(|n| n & !55 == 0).ok_or_else(|| {
                                WasmError::invalid_argument("Invalid VFS attributes")
                            })? as u8
                        }
                    },
                    is_dir: object
                        .get("isDir")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false),
                    len: object.get("len").and_then(JsonValue::as_u64).unwrap_or(0),
                    modified: object
                        .get("modified")
                        .and_then(JsonValue::as_f64)
                        .unwrap_or(0.0),
                },
                _ => teburu::teburu_vba::VfsResult::Ok,
            };
            Ok(CapabilityResult::Vfs(result))
        }
        "http" => {
            let body = object
                .get("bodyBase64")
                .and_then(JsonValue::as_str)
                .map(wire_base64::decode)
                .transpose()
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                .or_else(|| {
                    object
                        .get("body")
                        .and_then(JsonValue::as_str)
                        .map(|text| text.as_bytes().to_vec())
                })
                .unwrap_or_default();
            let headers = object
                .get("headers")
                .and_then(JsonValue::as_object)
                .map(|headers| {
                    headers
                        .iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|text| (key.clone(), text.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let status = match object.get("status") {
                None | Some(JsonValue::Null) => 200_u16,
                Some(value) => value
                    .as_u64()
                    .and_then(|raw| u16::try_from(raw).ok())
                    .ok_or_else(|| {
                        WasmError::invalid_argument(
                            "HTTP capability result `status` must be an integer in 0..=65535",
                        )
                    })?,
            };
            Ok(CapabilityResult::Http(teburu::teburu_vba::HttpResponse {
                status,
                headers,
                body,
                final_url: object
                    .get("finalUrl")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned),
            }))
        }
        "environment" | "environment_lookup" => Ok(CapabilityResult::Environment(
            object
                .get("value")
                .and_then(|value| value.as_str().map(ToOwned::to_owned)),
        )),
        "clipboard" => {
            let bytes = object
                .get("bytesBase64")
                .and_then(JsonValue::as_str)
                .map(wire_base64::decode)
                .transpose()
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            Ok(CapabilityResult::Clipboard(ClipboardData {
                text: object
                    .get("text")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned),
                bytes,
            }))
        }
        "file_picker" => Ok(CapabilityResult::FilePicker(
            object
                .get("selected")
                .and_then(JsonValue::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(JsonValue::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        )),
        "form" => {
            let mut values = BTreeMap::new();
            if let Some(map) = object.get("values").and_then(JsonValue::as_object) {
                for (key, value) in map {
                    if let Some(text) = value.as_str() {
                        values.insert(key.clone(), text.to_owned());
                    } else if value.is_null() {
                        values.insert(key.clone(), String::new());
                    }
                }
            }
            Ok(CapabilityResult::Form(FormResponse {
                values,
                cancelled: object
                    .get("cancelled")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false),
            }))
        }
        "host_object" => Ok(CapabilityResult::HostObject {
            handle: object
                .get("handle")
                .and_then(JsonValue::as_str)
                .unwrap_or("host-object")
                .to_owned(),
            properties: object
                .get("properties")
                .and_then(JsonValue::as_object)
                .map(|properties| {
                    properties
                        .iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|text| (key.clone(), text.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }),
        "external_data" => {
            let payload = object
                .get("payloadBase64")
                .and_then(JsonValue::as_str)
                .map(wire_base64::decode)
                .transpose()
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                .or_else(|| {
                    object
                        .get("payload")
                        .and_then(JsonValue::as_str)
                        .map(|text| text.as_bytes().to_vec())
                })
                .unwrap_or_default();
            Ok(CapabilityResult::ExternalData(payload))
        }
        "host_control" => Ok(CapabilityResult::HostControl),
        "denied" => Ok(CapabilityResult::Denied {
            code: object
                .get("code")
                .and_then(JsonValue::as_str)
                .unwrap_or("vba.capability.denied")
                .to_owned(),
            detail: object
                .get("detail")
                .and_then(JsonValue::as_str)
                .unwrap_or("capability denied")
                .to_owned(),
        }),
        "failed" => Ok(CapabilityResult::Failed {
            detail: object
                .get("detail")
                .or_else(|| object.get("message"))
                .and_then(JsonValue::as_str)
                .unwrap_or("capability failed")
                .to_owned(),
        }),
        "timeout" => Ok(CapabilityResult::Timeout {
            detail: object
                .get("detail")
                .or_else(|| object.get("message"))
                .and_then(JsonValue::as_str)
                .unwrap_or("capability timed out")
                .to_owned(),
        }),
        "cancelled" | "cancel" => Ok(CapabilityResult::Cancelled),
        other => Err(WasmError::invalid_argument(format!(
            "unknown VBA capability result kind {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_capability_status_validates_u16_range() {
        let omitted = vba_capability_result_from_json(&json!({ "kind": "http" }))
            .expect("omitted status defaults to 200");
        assert!(matches!(
            omitted,
            CapabilityResult::Http(teburu::teburu_vba::HttpResponse { status: 200, .. })
        ));

        let ok = vba_capability_result_from_json(&json!({ "kind": "http", "status": 204 }))
            .expect("valid status accepted");
        assert!(matches!(
            ok,
            CapabilityResult::Http(teburu::teburu_vba::HttpResponse { status: 204, .. })
        ));

        for invalid in [
            json!(65736),
            json!(-1),
            json!(200.5),
            json!("200"),
            json!(true),
        ] {
            let err = vba_capability_result_from_json(&json!({
                "kind": "http",
                "status": invalid,
            }))
            .expect_err("out-of-range or non-integer status must fail");
            assert_eq!(err.code, "teburu.invalid_argument");
        }
    }
}
