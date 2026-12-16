use super::{
    CapabilityKind, CapabilityKindDto, CapabilityPolicy, CapabilityPolicyDto, CapabilityRequest,
    CapabilityRequestDto, CapabilityResult, CapabilityResultDto, ClipboardOperation,
    ClipboardOperationDto, HttpMethod, HttpMethodDto, HttpRequestSpec, HttpRequestSpecDto,
    HttpResponse, HttpResponseDto, Limits, RequestId, RuntimeWireError, RuntimeWireLimits,
    VfsOperation, VfsOperationDto, VfsResult, VfsResultDto, decode_bytes_base64,
    encode_bytes_base64, input_value_from_dto, input_value_to_dto,
};

fn http_method_to_dto(method: HttpMethod) -> HttpMethodDto {
    match method {
        HttpMethod::Get => HttpMethodDto::Get,
        HttpMethod::Post => HttpMethodDto::Post,
        HttpMethod::Put => HttpMethodDto::Put,
        HttpMethod::Delete => HttpMethodDto::Delete,
        HttpMethod::Patch => HttpMethodDto::Patch,
        HttpMethod::Head => HttpMethodDto::Head,
    }
}

fn http_method_from_dto(method: HttpMethodDto) -> HttpMethod {
    match method {
        HttpMethodDto::Get => HttpMethod::Get,
        HttpMethodDto::Post => HttpMethod::Post,
        HttpMethodDto::Put => HttpMethod::Put,
        HttpMethodDto::Delete => HttpMethod::Delete,
        HttpMethodDto::Patch => HttpMethod::Patch,
        HttpMethodDto::Head => HttpMethod::Head,
    }
}

fn http_request_to_dto(spec: &HttpRequestSpec) -> HttpRequestSpecDto {
    HttpRequestSpecDto {
        method: http_method_to_dto(spec.method),
        url: spec.url.clone(),
        headers: spec.headers.clone(),
        body_base64: spec
            .body
            .as_ref()
            .map(|body| encode_bytes_base64("http request.body", body)),
        timeout_ms: spec.timeout_ms,
        follow_redirects: spec.follow_redirects,
    }
}

fn http_request_from_dto(
    dto: &HttpRequestSpecDto,
    limits: &RuntimeWireLimits,
) -> Result<HttpRequestSpec, RuntimeWireError> {
    Ok(HttpRequestSpec {
        method: http_method_from_dto(dto.method),
        url: dto.url.clone(),
        headers: dto.headers.clone(),
        body: dto
            .body_base64
            .as_deref()
            .map(|body| decode_bytes_base64("http request.body", body, limits))
            .transpose()?,
        timeout_ms: dto.timeout_ms,
        follow_redirects: dto.follow_redirects,
    })
}

fn vfs_operation_to_dto(operation: &VfsOperation) -> VfsOperationDto {
    match operation {
        VfsOperation::Read { path } => VfsOperationDto::Read { path: path.clone() },
        VfsOperation::Write { path, data } => VfsOperationDto::Write {
            path: path.clone(),
            data_base64: encode_bytes_base64("vfs write.data", data),
        },
        VfsOperation::Exists { path } => VfsOperationDto::Exists { path: path.clone() },
        VfsOperation::List { path } => VfsOperationDto::List { path: path.clone() },
        VfsOperation::CreateDir { path } => VfsOperationDto::CreateDir { path: path.clone() },
        VfsOperation::Remove { path } => VfsOperationDto::Remove { path: path.clone() },
    }
}

fn vfs_operation_from_dto(
    dto: &VfsOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<VfsOperation, RuntimeWireError> {
    match dto {
        VfsOperationDto::Read { path } => Ok(VfsOperation::Read { path: path.clone() }),
        VfsOperationDto::Write { path, data_base64 } => Ok(VfsOperation::Write {
            path: path.clone(),
            data: decode_bytes_base64("vfs write.data", data_base64, limits)?,
        }),
        VfsOperationDto::Exists { path } => Ok(VfsOperation::Exists { path: path.clone() }),
        VfsOperationDto::List { path } => Ok(VfsOperation::List { path: path.clone() }),
        VfsOperationDto::CreateDir { path } => Ok(VfsOperation::CreateDir { path: path.clone() }),
        VfsOperationDto::Remove { path } => Ok(VfsOperation::Remove { path: path.clone() }),
    }
}

fn clipboard_operation_to_dto(operation: &ClipboardOperation) -> ClipboardOperationDto {
    match operation {
        ClipboardOperation::ReadText => ClipboardOperationDto::ReadText,
        ClipboardOperation::WriteText { text } => {
            ClipboardOperationDto::WriteText { text: text.clone() }
        }
        ClipboardOperation::ReadBytes => ClipboardOperationDto::ReadBytes,
        ClipboardOperation::WriteBytes { data } => ClipboardOperationDto::WriteBytes {
            data_base64: encode_bytes_base64("clipboard write.data", data),
        },
    }
}

fn clipboard_operation_from_dto(
    dto: &ClipboardOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<ClipboardOperation, RuntimeWireError> {
    match dto {
        ClipboardOperationDto::ReadText => Ok(ClipboardOperation::ReadText),
        ClipboardOperationDto::WriteText { text } => {
            Ok(ClipboardOperation::WriteText { text: text.clone() })
        }
        ClipboardOperationDto::ReadBytes => Ok(ClipboardOperation::ReadBytes),
        ClipboardOperationDto::WriteBytes { data_base64 } => Ok(ClipboardOperation::WriteBytes {
            data: decode_bytes_base64("clipboard write.data", data_base64, limits)?,
        }),
    }
}

fn capability_kind_to_dto(kind: &CapabilityKind) -> Result<CapabilityKindDto, RuntimeWireError> {
    Ok(match kind {
        CapabilityKind::Vfs(operation) => CapabilityKindDto::Vfs {
            operation: vfs_operation_to_dto(operation),
        },
        CapabilityKind::Http(request) => CapabilityKindDto::Http {
            request: http_request_to_dto(request),
        },
        CapabilityKind::EnvironmentLookup { name } => {
            CapabilityKindDto::EnvironmentLookup { name: name.clone() }
        }
        CapabilityKind::Clipboard(operation) => CapabilityKindDto::Clipboard {
            operation: clipboard_operation_to_dto(operation),
        },
        CapabilityKind::HostObject { class, arguments } => CapabilityKindDto::HostObject {
            class: class.clone(),
            arguments: arguments
                .iter()
                .map(input_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
        CapabilityKind::ExternalData { source, query } => CapabilityKindDto::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        CapabilityKind::Custom { name, parameters } => CapabilityKindDto::Custom {
            name: name.clone(),
            parameters: parameters.clone(),
        },
    })
}

fn capability_kind_from_dto(
    dto: &CapabilityKindDto,
    limits: &RuntimeWireLimits,
) -> Result<CapabilityKind, RuntimeWireError> {
    Ok(match dto {
        CapabilityKindDto::Vfs { operation } => {
            CapabilityKind::Vfs(vfs_operation_from_dto(operation, limits)?)
        }
        CapabilityKindDto::Http { request } => {
            CapabilityKind::Http(http_request_from_dto(request, limits)?)
        }
        CapabilityKindDto::EnvironmentLookup { name } => {
            CapabilityKind::EnvironmentLookup { name: name.clone() }
        }
        CapabilityKindDto::Clipboard { operation } => {
            CapabilityKind::Clipboard(clipboard_operation_from_dto(operation, limits)?)
        }
        CapabilityKindDto::HostObject { class, arguments } => CapabilityKind::HostObject {
            class: class.clone(),
            arguments: arguments
                .iter()
                .map(|value| input_value_from_dto(value, limits))
                .collect::<Result<Vec<_>, _>>()?,
        },
        CapabilityKindDto::ExternalData { source, query } => CapabilityKind::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        CapabilityKindDto::Custom { name, parameters } => CapabilityKind::Custom {
            name: name.clone(),
            parameters: parameters.clone(),
        },
    })
}

fn capability_policy_to_dto(policy: &CapabilityPolicy) -> CapabilityPolicyDto {
    CapabilityPolicyDto {
        allowlist: policy.allowlist.clone(),
        require_consent: policy.require_consent,
        max_bytes: policy.max_bytes,
        timeout_ms: policy.timeout_ms,
        allow_redirects: policy.allow_redirects,
    }
}

fn capability_policy_from_dto(
    dto: &CapabilityPolicyDto,
) -> Result<CapabilityPolicy, RuntimeWireError> {
    let policy = CapabilityPolicy {
        allowlist: dto.allowlist.clone(),
        require_consent: dto.require_consent,
        max_bytes: dto.max_bytes,
        timeout_ms: dto.timeout_ms,
        allow_redirects: dto.allow_redirects,
    };
    policy
        .validate()
        .map_err(|reason| RuntimeWireError::invalid("capability policy", reason))?;
    Ok(policy)
}

/// Converts a capability request to its wire DTO.
pub(crate) fn capability_request_to_dto(
    request: &CapabilityRequest,
) -> Result<CapabilityRequestDto, RuntimeWireError> {
    if request.id.as_str().trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "capability request",
            "request id cannot be empty",
        ));
    }
    request
        .validate_definition(&Limits::default())
        .map_err(|reason| RuntimeWireError::invalid("capability request", reason))?;
    Ok(CapabilityRequestDto {
        id: request.id.as_str().to_owned(),
        kind: capability_kind_to_dto(&request.kind)?,
        policy: capability_policy_to_dto(&request.policy),
        description: request.description.clone(),
        origin: request.origin.clone(),
    })
}

/// Converts a capability request DTO to the domain type.
pub(crate) fn capability_request_from_dto(
    dto: &CapabilityRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<CapabilityRequest, RuntimeWireError> {
    if dto.id.trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "capability request",
            "request id cannot be empty",
        ));
    }
    let request = CapabilityRequest {
        id: RequestId::new(dto.id.clone()),
        kind: capability_kind_from_dto(&dto.kind, limits)?,
        policy: capability_policy_from_dto(&dto.policy)?,
        description: dto.description.clone(),
        origin: dto.origin.clone(),
    };
    request
        .validate_definition(&Limits::default())
        .map_err(|reason| RuntimeWireError::invalid("capability request", reason))?;
    Ok(request)
}

fn vfs_result_to_dto(result: &VfsResult) -> VfsResultDto {
    match result {
        VfsResult::Data(data) => VfsResultDto::Data {
            data_base64: encode_bytes_base64("vfs result.data", data),
        },
        VfsResult::Exists(exists) => VfsResultDto::Exists { exists: *exists },
        VfsResult::Listing(entries) => VfsResultDto::Listing {
            entries: entries.clone(),
        },
        VfsResult::Written { bytes } => VfsResultDto::Written { bytes: *bytes },
        VfsResult::Created => VfsResultDto::Created,
        VfsResult::Removed => VfsResultDto::Removed,
        VfsResult::Ok => VfsResultDto::Ok,
    }
}

fn vfs_result_from_dto(
    dto: &VfsResultDto,
    limits: &RuntimeWireLimits,
) -> Result<VfsResult, RuntimeWireError> {
    Ok(match dto {
        VfsResultDto::Data { data_base64 } => {
            VfsResult::Data(decode_bytes_base64("vfs result.data", data_base64, limits)?)
        }
        VfsResultDto::Exists { exists } => VfsResult::Exists(*exists),
        VfsResultDto::Listing { entries } => VfsResult::Listing(entries.clone()),
        VfsResultDto::Written { bytes } => VfsResult::Written { bytes: *bytes },
        VfsResultDto::Created => VfsResult::Created,
        VfsResultDto::Removed => VfsResult::Removed,
        VfsResultDto::Ok => VfsResult::Ok,
    })
}

fn http_response_to_dto(response: &HttpResponse) -> HttpResponseDto {
    HttpResponseDto {
        status: response.status,
        headers: response.headers.clone(),
        body_base64: encode_bytes_base64("http response.body", &response.body),
        final_url: response.final_url.clone(),
    }
}

fn http_response_from_dto(
    dto: &HttpResponseDto,
    limits: &RuntimeWireLimits,
) -> Result<HttpResponse, RuntimeWireError> {
    Ok(HttpResponse {
        status: dto.status,
        headers: dto.headers.clone(),
        body: decode_bytes_base64("http response.body", &dto.body_base64, limits)?,
        final_url: dto.final_url.clone(),
    })
}

/// Converts a capability result to its wire DTO.
pub(crate) fn capability_result_to_dto(
    result: &CapabilityResult,
) -> Result<CapabilityResultDto, RuntimeWireError> {
    Ok(match result {
        CapabilityResult::Vfs(vfs) => CapabilityResultDto::Vfs {
            result: vfs_result_to_dto(vfs),
        },
        CapabilityResult::Http(response) => CapabilityResultDto::Http {
            response: http_response_to_dto(response),
        },
        CapabilityResult::EnvironmentLookup { value } => CapabilityResultDto::EnvironmentLookup {
            value: value.clone(),
        },
        CapabilityResult::Clipboard { text, bytes } => CapabilityResultDto::Clipboard {
            text: text.clone(),
            bytes_base64: bytes
                .as_ref()
                .map(|bytes| encode_bytes_base64("clipboard result.bytes", bytes)),
        },
        CapabilityResult::HostObject { handle, properties } => CapabilityResultDto::HostObject {
            handle: handle.clone(),
            properties: properties.clone(),
        },
        CapabilityResult::ExternalData { payload } => CapabilityResultDto::ExternalData {
            payload_base64: encode_bytes_base64("external data.payload", payload),
        },
        CapabilityResult::Custom { value } => CapabilityResultDto::Custom {
            value: input_value_to_dto(value)?,
        },
        CapabilityResult::Denied { reason } => CapabilityResultDto::Denied {
            reason: reason.clone(),
        },
        CapabilityResult::Failed { message } => CapabilityResultDto::Failed {
            message: message.clone(),
        },
        CapabilityResult::Timeout { message } => CapabilityResultDto::Timeout {
            message: message.clone(),
        },
    })
}

/// Converts a capability result DTO to the domain type.
pub(crate) fn capability_result_from_dto(
    dto: &CapabilityResultDto,
    limits: &RuntimeWireLimits,
) -> Result<CapabilityResult, RuntimeWireError> {
    Ok(match dto {
        CapabilityResultDto::Vfs { result } => {
            CapabilityResult::Vfs(vfs_result_from_dto(result, limits)?)
        }
        CapabilityResultDto::Http { response } => {
            CapabilityResult::Http(http_response_from_dto(response, limits)?)
        }
        CapabilityResultDto::EnvironmentLookup { value } => CapabilityResult::EnvironmentLookup {
            value: value.clone(),
        },
        CapabilityResultDto::Clipboard { text, bytes_base64 } => CapabilityResult::Clipboard {
            text: text.clone(),
            bytes: bytes_base64
                .as_deref()
                .map(|bytes| decode_bytes_base64("clipboard result.bytes", bytes, limits))
                .transpose()?,
        },
        CapabilityResultDto::HostObject { handle, properties } => CapabilityResult::HostObject {
            handle: handle.clone(),
            properties: properties.clone(),
        },
        CapabilityResultDto::ExternalData { payload_base64 } => CapabilityResult::ExternalData {
            payload: decode_bytes_base64("external data.payload", payload_base64, limits)?,
        },
        CapabilityResultDto::Custom { value } => CapabilityResult::Custom {
            value: input_value_from_dto(value, limits)?,
        },
        CapabilityResultDto::Denied { reason } => CapabilityResult::Denied {
            reason: reason.clone(),
        },
        CapabilityResultDto::Failed { message } => CapabilityResult::Failed {
            message: message.clone(),
        },
        CapabilityResultDto::Timeout { message } => CapabilityResult::Timeout {
            message: message.clone(),
        },
    })
}
