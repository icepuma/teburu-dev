use super::{
    ClipboardData, RuntimeWireError, RuntimeWireLimits, VbaCapabilityResult,
    VbaCapabilityResultDto, VbaClipboardDataDto, VbaClipboardOperation, VbaClipboardOperationDto,
    VbaFileEffect, VbaFileEffectDto, VbaFileEffectKind, VbaFileEffectKindDto, VbaFilePickerMode,
    VbaFilePickerModeDto, VbaFilePickerRequest, VbaFilePickerRequestDto, VbaHostControlOperation,
    VbaHostControlOperationDto, VbaHttpRequest, VbaHttpRequestDto, VbaHttpResponse,
    VbaHttpResponseDto, VbaMessageDto, VbaVfsResultDto, decode_b64, encode_b64, finite,
    form_response_from_dto, form_response_to_dto, invalid,
};

pub(super) fn validate_vfs_path(path: &str) -> Result<(), RuntimeWireError> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err(invalid(
            "vba vfs path",
            "path cannot be empty or contain NUL",
        ));
    }
    Ok(())
}

pub(super) fn http_request_to_dto(request: &VbaHttpRequest) -> VbaHttpRequestDto {
    VbaHttpRequestDto {
        method: request.method.clone(),
        url: request.url.clone(),
        headers: request.headers.clone(),
        body_base64: request.body.as_ref().map(|body| encode_b64(body)),
        timeout_ms: request.timeout_ms,
        follow_redirects: request.follow_redirects,
    }
}

pub(super) fn http_request_from_dto(
    dto: &VbaHttpRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaHttpRequest, RuntimeWireError> {
    let method = dto.method.to_ascii_uppercase();
    if !matches!(
        method.as_str(),
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD"
    ) {
        return Err(invalid(
            "vba http request",
            format!("unsupported HTTP method {:?}", dto.method),
        ));
    }
    if !(dto.url.starts_with("http://") || dto.url.starts_with("https://")) {
        return Err(invalid(
            "vba http request",
            "URL must use http:// or https://",
        ));
    }
    if dto.timeout_ms == Some(0) {
        return Err(invalid(
            "vba http request",
            "timeout_ms must be greater than zero",
        ));
    }
    Ok(VbaHttpRequest {
        method,
        url: dto.url.clone(),
        headers: dto.headers.clone(),
        body: dto
            .body_base64
            .as_deref()
            .map(|data| decode_b64("vba http request.body", data, limits))
            .transpose()?,
        timeout_ms: dto.timeout_ms,
        follow_redirects: dto.follow_redirects,
    })
}

fn http_response_to_dto(response: &VbaHttpResponse) -> VbaHttpResponseDto {
    VbaHttpResponseDto {
        status: response.status,
        headers: response.headers.clone(),
        body_base64: encode_b64(&response.body),
        final_url: response.final_url.clone(),
    }
}

fn http_response_from_dto(
    dto: &VbaHttpResponseDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaHttpResponse, RuntimeWireError> {
    if !(100..=599).contains(&dto.status) {
        return Err(invalid(
            "vba http response",
            format!("status {} is outside 100..=599", dto.status),
        ));
    }
    Ok(VbaHttpResponse {
        status: dto.status,
        headers: dto.headers.clone(),
        body: decode_b64("vba http response.body", &dto.body_base64, limits)?,
        final_url: dto.final_url.clone(),
    })
}

pub(super) fn clipboard_operation_to_dto(
    operation: &VbaClipboardOperation,
) -> VbaClipboardOperationDto {
    match operation {
        VbaClipboardOperation::ReadText => VbaClipboardOperationDto::ReadText,
        VbaClipboardOperation::WriteText(text) => {
            VbaClipboardOperationDto::WriteText { text: text.clone() }
        }
        VbaClipboardOperation::ReadBytes => VbaClipboardOperationDto::ReadBytes,
        VbaClipboardOperation::WriteBytes(data) => VbaClipboardOperationDto::WriteBytes {
            data_base64: encode_b64(data),
        },
    }
}

pub(super) fn clipboard_operation_from_dto(
    dto: &VbaClipboardOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaClipboardOperation, RuntimeWireError> {
    Ok(match dto {
        VbaClipboardOperationDto::ReadText => VbaClipboardOperation::ReadText,
        VbaClipboardOperationDto::WriteText { text } => {
            VbaClipboardOperation::WriteText(text.clone())
        }
        VbaClipboardOperationDto::ReadBytes => VbaClipboardOperation::ReadBytes,
        VbaClipboardOperationDto::WriteBytes { data_base64 } => VbaClipboardOperation::WriteBytes(
            decode_b64("vba clipboard.write_bytes", data_base64, limits)?,
        ),
    })
}

pub(super) fn file_picker_to_dto(request: &VbaFilePickerRequest) -> VbaFilePickerRequestDto {
    VbaFilePickerRequestDto {
        mode: match request.mode {
            VbaFilePickerMode::Open => VbaFilePickerModeDto::Open,
            VbaFilePickerMode::Save => VbaFilePickerModeDto::Save,
            VbaFilePickerMode::Folder => VbaFilePickerModeDto::Folder,
        },
        title: request.title.clone(),
        initial_dir: request.initial_dir.clone(),
        media_types: request.media_types.clone(),
        multi_select: request.multi_select,
        max_bytes: request.max_bytes,
    }
}

pub(super) fn file_picker_from_dto(
    dto: &VbaFilePickerRequestDto,
) -> Result<VbaFilePickerRequest, RuntimeWireError> {
    if dto.max_bytes == Some(0) {
        return Err(invalid(
            "vba file picker",
            "max_bytes must be greater than zero",
        ));
    }
    Ok(VbaFilePickerRequest {
        mode: match dto.mode {
            VbaFilePickerModeDto::Open => VbaFilePickerMode::Open,
            VbaFilePickerModeDto::Save => VbaFilePickerMode::Save,
            VbaFilePickerModeDto::Folder => VbaFilePickerMode::Folder,
        },
        title: dto.title.clone(),
        initial_dir: dto.initial_dir.clone(),
        media_types: dto.media_types.clone(),
        multi_select: dto.multi_select,
        max_bytes: dto.max_bytes,
    })
}

pub(super) fn host_control_to_dto(
    operation: &VbaHostControlOperation,
) -> VbaHostControlOperationDto {
    match operation {
        VbaHostControlOperation::DoEvents => VbaHostControlOperationDto::DoEvents,
        VbaHostControlOperation::Beep => VbaHostControlOperationDto::Beep,
        VbaHostControlOperation::Wait { milliseconds } => VbaHostControlOperationDto::Wait {
            milliseconds: *milliseconds,
        },
    }
}

pub(super) fn host_control_from_dto(dto: &VbaHostControlOperationDto) -> VbaHostControlOperation {
    match dto {
        VbaHostControlOperationDto::DoEvents => VbaHostControlOperation::DoEvents,
        VbaHostControlOperationDto::Beep => VbaHostControlOperation::Beep,
        VbaHostControlOperationDto::Wait { milliseconds } => VbaHostControlOperation::Wait {
            milliseconds: *milliseconds,
        },
    }
}

/// Converts a VBA capability result to wire DTO.
pub fn capability_result_to_dto(
    result: &VbaCapabilityResult,
) -> Result<VbaCapabilityResultDto, RuntimeWireError> {
    Ok(match result {
        VbaCapabilityResult::Vfs(result) => VbaCapabilityResultDto::Vfs {
            result: vfs_result_to_dto(result)?,
        },
        VbaCapabilityResult::Http(response) => VbaCapabilityResultDto::Http {
            response: http_response_to_dto(response),
        },
        VbaCapabilityResult::Environment(value) => VbaCapabilityResultDto::Environment {
            value: value.clone(),
        },
        VbaCapabilityResult::Clipboard(data) => VbaCapabilityResultDto::Clipboard {
            data: VbaClipboardDataDto {
                text: data.text.clone(),
                bytes_base64: data.bytes.as_ref().map(|bytes| encode_b64(bytes)),
            },
        },
        VbaCapabilityResult::FilePicker(selected) => VbaCapabilityResultDto::FilePicker {
            selected: selected.clone(),
        },
        VbaCapabilityResult::Form(response) => VbaCapabilityResultDto::Form {
            response: form_response_to_dto(response),
        },
        VbaCapabilityResult::HostObject { handle, properties } => {
            VbaCapabilityResultDto::HostObject {
                handle: handle.clone(),
                properties: properties.clone(),
            }
        }
        VbaCapabilityResult::ExternalData(payload) => VbaCapabilityResultDto::ExternalData {
            payload_base64: encode_b64(payload),
        },
        VbaCapabilityResult::HostControl => VbaCapabilityResultDto::HostControl,
        VbaCapabilityResult::Denied { code, detail } => VbaCapabilityResultDto::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        VbaCapabilityResult::Failed { detail } => VbaCapabilityResultDto::Failed {
            detail: detail.clone(),
        },
        VbaCapabilityResult::Timeout { detail } => VbaCapabilityResultDto::Timeout {
            detail: detail.clone(),
        },
        VbaCapabilityResult::Cancelled => VbaCapabilityResultDto::Cancelled,
    })
}

/// Converts a wire VBA capability result to the domain type.
pub fn capability_result_from_dto(
    dto: &VbaCapabilityResultDto,
) -> Result<VbaCapabilityResult, RuntimeWireError> {
    capability_result_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire VBA capability result using explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid Base64/values.
pub fn capability_result_from_dto_with_limits(
    dto: &VbaCapabilityResultDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaCapabilityResult, RuntimeWireError> {
    Ok(match dto {
        VbaCapabilityResultDto::Vfs { result } => {
            VbaCapabilityResult::Vfs(vfs_result_from_dto(result, limits)?)
        }
        VbaCapabilityResultDto::Http { response } => {
            VbaCapabilityResult::Http(http_response_from_dto(response, limits)?)
        }
        VbaCapabilityResultDto::Environment { value } => {
            VbaCapabilityResult::Environment(value.clone())
        }
        VbaCapabilityResultDto::Clipboard { data } => {
            VbaCapabilityResult::Clipboard(ClipboardData {
                text: data.text.clone(),
                bytes: data
                    .bytes_base64
                    .as_deref()
                    .map(|bytes| decode_b64("vba clipboard.bytes", bytes, limits))
                    .transpose()?,
            })
        }
        VbaCapabilityResultDto::FilePicker { selected } => {
            VbaCapabilityResult::FilePicker(selected.clone())
        }
        VbaCapabilityResultDto::Form { response } => {
            VbaCapabilityResult::Form(form_response_from_dto(response))
        }
        VbaCapabilityResultDto::HostObject { handle, properties } => {
            VbaCapabilityResult::HostObject {
                handle: handle.clone(),
                properties: properties.clone(),
            }
        }
        VbaCapabilityResultDto::ExternalData { payload_base64 } => {
            VbaCapabilityResult::ExternalData(decode_b64(
                "vba external data.payload",
                payload_base64,
                limits,
            )?)
        }
        VbaCapabilityResultDto::HostControl => VbaCapabilityResult::HostControl,
        VbaCapabilityResultDto::Denied { code, detail } => VbaCapabilityResult::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        VbaCapabilityResultDto::Failed { detail } => VbaCapabilityResult::Failed {
            detail: detail.clone(),
        },
        VbaCapabilityResultDto::Timeout { detail } => VbaCapabilityResult::Timeout {
            detail: detail.clone(),
        },
        VbaCapabilityResultDto::Cancelled => VbaCapabilityResult::Cancelled,
    })
}

fn vfs_result_to_dto(result: &teburu_vba::VfsResult) -> Result<VbaVfsResultDto, RuntimeWireError> {
    Ok(match result {
        teburu_vba::VfsResult::Data(data) => VbaVfsResultDto::Data {
            data_base64: encode_b64(data),
        },
        teburu_vba::VfsResult::Exists(exists) => VbaVfsResultDto::Exists { exists: *exists },
        teburu_vba::VfsResult::Listing(entries) => VbaVfsResultDto::Listing {
            entries: entries.clone(),
        },
        teburu_vba::VfsResult::Written(bytes) => VbaVfsResultDto::Written { bytes: *bytes },
        teburu_vba::VfsResult::Ok => VbaVfsResultDto::Ok,
        teburu_vba::VfsResult::Metadata {
            attributes,
            is_dir,
            len,
            modified,
        } => VbaVfsResultDto::Metadata {
            attributes: *attributes,
            is_dir: *is_dir,
            len: *len,
            modified: finite("vba vfs result.modified", *modified)?,
        },
        teburu_vba::VfsResult::Path(path) => VbaVfsResultDto::Path { path: path.clone() },
    })
}

fn vfs_result_from_dto(
    dto: &VbaVfsResultDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::VfsResult, RuntimeWireError> {
    Ok(match dto {
        VbaVfsResultDto::Data { data_base64 } => {
            teburu_vba::VfsResult::Data(decode_b64("vba vfs result.data", data_base64, limits)?)
        }
        VbaVfsResultDto::Exists { exists } => teburu_vba::VfsResult::Exists(*exists),
        VbaVfsResultDto::Listing { entries } => teburu_vba::VfsResult::Listing(entries.clone()),
        VbaVfsResultDto::Written { bytes } => teburu_vba::VfsResult::Written(*bytes),
        VbaVfsResultDto::Ok => teburu_vba::VfsResult::Ok,
        VbaVfsResultDto::Metadata {
            attributes,
            is_dir,
            len,
            modified,
        } => teburu_vba::VfsResult::Metadata {
            attributes: *attributes,
            is_dir: *is_dir,
            len: *len,
            modified: finite("vba vfs result.modified", *modified)?,
        },
        VbaVfsResultDto::Path { path } => teburu_vba::VfsResult::Path(path.clone()),
    })
}

/// Converts a VBA message to wire DTO.
#[must_use]
pub fn message_to_dto(message: &teburu_vba::VbaMessage) -> VbaMessageDto {
    VbaMessageDto {
        prompt: message.prompt.clone(),
        buttons: message.buttons,
        kind: message.kind,
        title: message.title.clone(),
    }
}

/// Converts a wire message DTO to the domain type.
///
/// # Errors
///
/// Returns a wire error for an empty prompt.
pub fn message_from_dto(dto: &VbaMessageDto) -> Result<teburu_vba::VbaMessage, RuntimeWireError> {
    if dto.prompt.is_empty() {
        return Err(invalid("vba message", "prompt cannot be empty"));
    }
    Ok(teburu_vba::VbaMessage {
        prompt: dto.prompt.clone(),
        buttons: dto.buttons,
        kind: dto.kind,
        title: dto.title.clone(),
    })
}

pub(super) fn file_effect_to_dto(effect: &VbaFileEffect) -> VbaFileEffectDto {
    VbaFileEffectDto {
        kind: match effect.kind {
            VbaFileEffectKind::Write => VbaFileEffectKindDto::Write,
            VbaFileEffectKind::CreateDir => VbaFileEffectKindDto::CreateDir,
            VbaFileEffectKind::Remove => VbaFileEffectKindDto::Remove,
            VbaFileEffectKind::Copy => VbaFileEffectKindDto::Copy,
            VbaFileEffectKind::SetAttributes => VbaFileEffectKindDto::SetAttributes,
            VbaFileEffectKind::Rename => VbaFileEffectKindDto::Rename,
        },
        path: effect.path.clone(),
        source: effect.source.clone(),
        bytes: effect.bytes,
    }
}

pub(super) fn file_effect_from_dto(dto: &VbaFileEffectDto) -> VbaFileEffect {
    VbaFileEffect {
        kind: match dto.kind {
            VbaFileEffectKindDto::Write => VbaFileEffectKind::Write,
            VbaFileEffectKindDto::CreateDir => VbaFileEffectKind::CreateDir,
            VbaFileEffectKindDto::Remove => VbaFileEffectKind::Remove,
            VbaFileEffectKindDto::Copy => VbaFileEffectKind::Copy,
            VbaFileEffectKindDto::SetAttributes => VbaFileEffectKind::SetAttributes,
            VbaFileEffectKindDto::Rename => VbaFileEffectKind::Rename,
        },
        path: dto.path.clone(),
        source: dto.source.clone(),
        bytes: dto.bytes,
    }
}
