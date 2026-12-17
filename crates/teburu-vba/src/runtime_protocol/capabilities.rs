use super::{
    BTreeMap, CUSTOM_FILE_PICKER, CUSTOM_HOST_CONTROL, CUSTOM_VFS_APPEND, CUSTOM_VFS_CHDIR,
    CUSTOM_VFS_CURDIR, CUSTOM_VFS_RMDIR, CUSTOM_VFS_STAT, CapabilityKind, CapabilityPolicy,
    CapabilityRequest, CapabilityResult, ClipboardData, ClipboardOperation, FilePickerMode,
    HostObjectRequest, HttpBuilderExt, HttpResponse, InputValue, RuntimeCapabilityKind,
    RuntimeCapabilityPolicy, RuntimeCapabilityRequest, RuntimeCapabilityResult,
    RuntimeClipboardOperation, RuntimeHttpMethod, RuntimeHttpRequestSpec, RuntimeVfsOperation,
    RuntimeVfsResult, VbaProtocolError, VfsOperation, VfsResult,
};

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn custom_request(
    id: &str,
    request: &CapabilityRequest,
    name: &str,
    parameters: BTreeMap<String, String>,
    origin: Option<String>,
) -> RuntimeCapabilityRequest {
    let policy = runtime_policy(&request.policy);
    let mut runtime = RuntimeCapabilityRequest::new(
        id.to_string(),
        RuntimeCapabilityKind::Custom {
            name: name.to_string(),
            parameters,
        },
    )
    .with_policy(policy)
    .with_description(request.description.clone());
    runtime.origin = origin.or_else(|| request.origin.clone());
    runtime
}

fn runtime_vfs_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let leading_slash = replaced.starts_with('/');
    let joined = replaced
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if leading_slash && !joined.is_empty() {
        format!("/{joined}")
    } else {
        joined
    }
}

fn runtime_policy(policy: &CapabilityPolicy) -> RuntimeCapabilityPolicy {
    RuntimeCapabilityPolicy {
        allowlist: policy.allowlist.clone(),
        require_consent: policy.require_consent,
        max_bytes: policy.max_bytes,
        timeout_ms: policy.timeout_ms,
        allow_redirects: policy.allow_redirects,
    }
}

fn http_method_to_runtime(method: &str) -> Result<RuntimeHttpMethod, VbaProtocolError> {
    match method.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(RuntimeHttpMethod::Get),
        "POST" => Ok(RuntimeHttpMethod::Post),
        "PUT" => Ok(RuntimeHttpMethod::Put),
        "DELETE" => Ok(RuntimeHttpMethod::Delete),
        "PATCH" => Ok(RuntimeHttpMethod::Patch),
        "HEAD" => Ok(RuntimeHttpMethod::Head),
        other => Err(VbaProtocolError::new(
            "vba.protocol.unsupported_http_method",
            format!("HTTP method {other:?} is not supported by the runtime protocol"),
        )),
    }
}

/// Converts a VBA capability request to a runtime capability request.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] for HTTP methods outside GET/POST/PUT/DELETE/
/// PATCH/HEAD.
pub fn capability_request_to_runtime(
    id: &str,
    request: &CapabilityRequest,
    origin: Option<String>,
) -> Result<RuntimeCapabilityRequest, VbaProtocolError> {
    let policy = runtime_policy(&request.policy);
    let kind = match &request.kind {
        CapabilityKind::Vfs(operation) => match operation {
            VfsOperation::Read { path } => RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Read {
                path: runtime_vfs_path(path),
            }),
            VfsOperation::Write { path, data } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Write {
                    path: runtime_vfs_path(path),
                    data: data.clone(),
                })
            }
            VfsOperation::Append { path, data } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                params.insert("data_hex".to_string(), encode_hex(data));
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_APPEND,
                    params,
                    origin,
                ));
            }
            VfsOperation::Exists { path } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Exists {
                    path: runtime_vfs_path(path),
                })
            }
            VfsOperation::List { path } => RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::List {
                path: runtime_vfs_path(path),
            }),
            VfsOperation::CreateDir { path } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::CreateDir {
                    path: runtime_vfs_path(path),
                })
            }
            VfsOperation::Remove { path } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Remove {
                    path: runtime_vfs_path(path),
                })
            }
            VfsOperation::SetAttributes { path, attributes } => {
                let params = BTreeMap::from([
                    ("path".into(), runtime_vfs_path(path)),
                    ("attributes".into(), attributes.to_string()),
                ]);
                return Ok(custom_request(
                    id,
                    request,
                    "vba.vfs.set_attributes",
                    params,
                    origin,
                ));
            }
            VfsOperation::Stat { path } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                return Ok(custom_request(id, request, CUSTOM_VFS_STAT, params, origin));
            }
            VfsOperation::ChDir { path } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_CHDIR,
                    params,
                    origin,
                ));
            }
            VfsOperation::CurrentDir => {
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_CURDIR,
                    BTreeMap::new(),
                    origin,
                ));
            }
            VfsOperation::RemoveDir { path } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_RMDIR,
                    params,
                    origin,
                ));
            }
        },
        CapabilityKind::Http(http) => {
            let method = http_method_to_runtime(&http.method)?;
            let mut spec = RuntimeHttpRequestSpec::new(method, http.url.clone())
                .with_timeout_ms_opt(http.timeout_ms)
                .with_follow_redirects(http.follow_redirects);
            spec.headers = http.headers.clone();
            spec.body = http.body.clone();
            RuntimeCapabilityKind::Http(spec)
        }
        CapabilityKind::EnvironmentLookup { name } => {
            RuntimeCapabilityKind::EnvironmentLookup { name: name.clone() }
        }
        CapabilityKind::Clipboard(operation) => RuntimeCapabilityKind::Clipboard(match operation {
            ClipboardOperation::ReadText => RuntimeClipboardOperation::ReadText,
            ClipboardOperation::WriteText(text) => {
                RuntimeClipboardOperation::WriteText { text: text.clone() }
            }
            ClipboardOperation::ReadBytes => RuntimeClipboardOperation::ReadBytes,
            ClipboardOperation::WriteBytes(data) => {
                RuntimeClipboardOperation::WriteBytes { data: data.clone() }
            }
        }),
        CapabilityKind::FilePicker(picker) => {
            let mut params = BTreeMap::new();
            params.insert(
                "mode".to_string(),
                match picker.mode {
                    FilePickerMode::Open => "open",
                    FilePickerMode::Save => "save",
                    FilePickerMode::Folder => "folder",
                }
                .to_string(),
            );
            params.insert("title".to_string(), picker.title.clone());
            params.insert(
                "initial_dir".to_string(),
                picker.initial_dir.clone().unwrap_or_default(),
            );
            params.insert("media_types".to_string(), picker.media_types.join(","));
            params.insert("multi_select".to_string(), picker.multi_select.to_string());
            params.insert(
                "max_bytes".to_string(),
                picker
                    .max_bytes
                    .map_or_else(String::new, |value| value.to_string()),
            );
            return Ok(custom_request(
                id,
                request,
                CUSTOM_FILE_PICKER,
                params,
                origin,
            ));
        }
        CapabilityKind::FormShow { .. } => {
            return Err(VbaProtocolError::new(
                "vba.protocol.form_requires_input",
                "UserForm capability requests map to runtime input form requests",
            ));
        }
        CapabilityKind::HostObject(HostObjectRequest { prog_id, arguments }) => {
            RuntimeCapabilityKind::HostObject {
                class: prog_id.clone(),
                arguments: arguments
                    .iter()
                    .map(|argument| InputValue::Text(argument.clone()))
                    .collect(),
            }
        }
        CapabilityKind::ExternalData { source, query } => RuntimeCapabilityKind::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        CapabilityKind::HostControl(operation) => {
            let mut params = BTreeMap::new();
            params.insert("operation".to_string(), operation.name().to_string());
            params.insert(
                "milliseconds".to_string(),
                operation.milliseconds().to_string(),
            );
            return Ok(custom_request(
                id,
                request,
                CUSTOM_HOST_CONTROL,
                params,
                origin,
            ));
        }
    };
    let mut runtime = RuntimeCapabilityRequest::new(id.to_string(), kind)
        .with_policy(policy)
        .with_description(request.description.clone());
    runtime.origin = origin.or_else(|| request.origin.clone());
    Ok(runtime)
}

/// Converts a runtime capability result back into the VBA result expected for
/// `request`.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] when the result shape does not match the
/// request kind or custom payload is malformed.
pub fn capability_result_from_runtime(
    request: &CapabilityRequest,
    result: &RuntimeCapabilityResult,
) -> Result<CapabilityResult, VbaProtocolError> {
    match result {
        RuntimeCapabilityResult::Denied { reason } => Ok(CapabilityResult::Denied {
            code: "vba.capability.denied".to_string(),
            detail: reason.clone(),
        }),
        RuntimeCapabilityResult::Failed { message } => Ok(CapabilityResult::Failed {
            detail: message.clone(),
        }),
        RuntimeCapabilityResult::Timeout { message } => Ok(CapabilityResult::Timeout {
            detail: message.clone(),
        }),
        RuntimeCapabilityResult::Custom { value } => decode_custom_result(request, value),
        other => match &request.kind {
            CapabilityKind::Vfs(operation) => match (operation, other) {
                (_, RuntimeCapabilityResult::Vfs(runtime)) => {
                    Ok(CapabilityResult::Vfs(vfs_result_from_runtime(runtime)))
                }
                _ => Err(mismatch("vfs", other)),
            },
            CapabilityKind::Http(_) => match other {
                RuntimeCapabilityResult::Http(response) => {
                    Ok(CapabilityResult::Http(HttpResponse {
                        status: response.status,
                        headers: response.headers.clone(),
                        body: response.body.clone(),
                        final_url: response.final_url.clone(),
                    }))
                }
                _ => Err(mismatch("http", other)),
            },
            CapabilityKind::EnvironmentLookup { .. } => match other {
                RuntimeCapabilityResult::EnvironmentLookup { value } => {
                    Ok(CapabilityResult::Environment(value.clone()))
                }
                _ => Err(mismatch("environment", other)),
            },
            CapabilityKind::Clipboard(_) => match other {
                RuntimeCapabilityResult::Clipboard { text, bytes } => {
                    Ok(CapabilityResult::Clipboard(ClipboardData {
                        text: text.clone(),
                        bytes: bytes.clone(),
                    }))
                }
                _ => Err(mismatch("clipboard", other)),
            },
            CapabilityKind::HostObject(_) => match other {
                RuntimeCapabilityResult::HostObject { handle, properties } => {
                    Ok(CapabilityResult::HostObject {
                        handle: handle.clone(),
                        properties: properties.clone(),
                    })
                }
                _ => Err(mismatch("host_object", other)),
            },
            CapabilityKind::ExternalData { .. } => match other {
                RuntimeCapabilityResult::ExternalData { payload } => {
                    Ok(CapabilityResult::ExternalData(payload.clone()))
                }
                _ => Err(mismatch("external_data", other)),
            },
            CapabilityKind::FormShow { .. } => match other {
                RuntimeCapabilityResult::Denied { .. }
                | RuntimeCapabilityResult::Failed { .. }
                | RuntimeCapabilityResult::Timeout { .. } => unreachable!(),
                _ => Err(mismatch("form", other)),
            },
            CapabilityKind::FilePicker(_) | CapabilityKind::HostControl(_) => {
                Err(mismatch("custom", other))
            }
        },
    }
}

fn mismatch(expected: &str, result: &RuntimeCapabilityResult) -> VbaProtocolError {
    VbaProtocolError::new(
        "vba.protocol.capability_mismatch",
        format!("expected {expected} capability result, got {result:?}"),
    )
}

fn vfs_result_from_runtime(result: &RuntimeVfsResult) -> VfsResult {
    match result {
        RuntimeVfsResult::Data(data) => VfsResult::Data(data.clone()),
        RuntimeVfsResult::Exists(flag) => VfsResult::Exists(*flag),
        RuntimeVfsResult::Listing(entries) => VfsResult::Listing(entries.clone()),
        RuntimeVfsResult::Written { bytes } => VfsResult::Written(*bytes),
        RuntimeVfsResult::Created | RuntimeVfsResult::Removed | RuntimeVfsResult::Ok => {
            VfsResult::Ok
        }
    }
}

fn decode_custom_result(
    request: &CapabilityRequest,
    value: &InputValue,
) -> Result<CapabilityResult, VbaProtocolError> {
    let CapabilityKind::Vfs(operation) = &request.kind else {
        return match &request.kind {
            CapabilityKind::FilePicker(_) => match value {
                InputValue::Text(text) => Ok(CapabilityResult::FilePicker(
                    text.lines()
                        .filter(|line| !line.is_empty())
                        .map(ToOwned::to_owned)
                        .collect(),
                )),
                InputValue::Form(fields) => {
                    let cancelled = match fields.get("cancelled") {
                        Some(InputValue::Bool(flag)) => *flag,
                        _ => false,
                    };
                    if cancelled {
                        return Ok(CapabilityResult::FilePicker(Vec::new()));
                    }
                    let mut selected = Vec::new();
                    if let Some(InputValue::Text(text)) = fields.get("path") {
                        selected.push(text.clone());
                    }
                    if let Some(InputValue::Matrix(matrix)) = fields.get("selected") {
                        for item in matrix.values() {
                            if let InputValue::Text(text) = item {
                                selected.push(text.clone());
                            }
                        }
                    }
                    Ok(CapabilityResult::FilePicker(selected))
                }
                other => Err(VbaProtocolError::new(
                    "vba.protocol.invalid_custom_result",
                    format!(
                        "file picker custom result must be text or form, got {}",
                        other.kind_name()
                    ),
                )),
            },
            CapabilityKind::HostControl(_) => match value {
                InputValue::Empty | InputValue::Bool(true) | InputValue::Text(_) => {
                    Ok(CapabilityResult::HostControl)
                }
                InputValue::Bool(false) => Ok(CapabilityResult::Denied {
                    code: "vba.capability.host_control_denied".to_string(),
                    detail: "host denied deterministic control".to_string(),
                }),
                other => Err(VbaProtocolError::new(
                    "vba.protocol.invalid_custom_result",
                    format!(
                        "host-control custom result has invalid type {}",
                        other.kind_name()
                    ),
                )),
            },
            _ => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!(
                    "unexpected custom capability result for {}",
                    request.kind_name()
                ),
            )),
        };
    };
    match operation {
        VfsOperation::Append { .. } => {
            let bytes = match value {
                InputValue::Integer(bytes) => u64::try_from(*bytes).map_err(|_| {
                    VbaProtocolError::new(
                        "vba.protocol.invalid_custom_result",
                        "append byte count cannot be negative",
                    )
                })?,
                InputValue::Number(number) if number.is_finite() && *number >= 0.0 => {
                    *number as u64
                }
                InputValue::Text(text) => text.parse::<u64>().map_err(|_| {
                    VbaProtocolError::new(
                        "vba.protocol.invalid_custom_result",
                        "append byte count is not an unsigned integer",
                    )
                })?,
                other => {
                    return Err(VbaProtocolError::new(
                        "vba.protocol.invalid_custom_result",
                        format!(
                            "append custom result must be a byte count, got {}",
                            other.kind_name()
                        ),
                    ));
                }
            };
            Ok(CapabilityResult::Vfs(VfsResult::Written(bytes)))
        }
        VfsOperation::Stat { .. } => match value {
            InputValue::Form(fields) => {
                let is_dir = matches!(fields.get("is_dir"), Some(InputValue::Bool(true)));
                let len = match fields.get("len") {
                    Some(InputValue::Integer(value)) => u64::try_from(*value).unwrap_or(0),
                    Some(InputValue::Number(value)) if value.is_finite() && *value >= 0.0 => {
                        *value as u64
                    }
                    _ => 0,
                };
                let modified = match fields.get("modified") {
                    Some(InputValue::Number(value)) if value.is_finite() => *value,
                    Some(InputValue::Integer(value)) => *value as f64,
                    _ => 0.0,
                };
                Ok(CapabilityResult::Vfs(VfsResult::Metadata {
                    attributes: match fields.get("attributes") {
                        None => 0,
                        Some(InputValue::Integer(n)) if (0..=55).contains(n) && n & 8 == 0 => {
                            *n as u8
                        }
                        _ => {
                            return Err(VbaProtocolError::new(
                                "vba.protocol.invalid_custom_result",
                                "Invalid VFS attributes",
                            ));
                        }
                    },
                    is_dir,
                    len,
                    modified,
                }))
            }
            other => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!(
                    "stat custom result must be a form, got {}",
                    other.kind_name()
                ),
            )),
        },
        VfsOperation::SetAttributes { .. }
        | VfsOperation::ChDir { .. }
        | VfsOperation::RemoveDir { .. } => match value {
            InputValue::Empty | InputValue::Bool(true) => Ok(CapabilityResult::Vfs(VfsResult::Ok)),
            InputValue::Bool(false) => Ok(CapabilityResult::Denied {
                code: "vba.vfs.failed".to_string(),
                detail: "VFS operation failed".to_string(),
            }),
            other => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!(
                    "VFS directory result must be empty/boolean, got {}",
                    other.kind_name()
                ),
            )),
        },
        VfsOperation::CurrentDir => match value {
            InputValue::Text(path) => Ok(CapabilityResult::Vfs(VfsResult::Path(path.clone()))),
            other => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!("curdir result must be text, got {}", other.kind_name()),
            )),
        },
        _ => Err(VbaProtocolError::new(
            "vba.protocol.invalid_custom_result",
            "custom result is not valid for this VFS operation",
        )),
    }
}
