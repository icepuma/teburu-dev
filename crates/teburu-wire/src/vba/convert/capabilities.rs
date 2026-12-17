use super::{
    RuntimeWireError, RuntimeWireLimits, VbaCapabilityKind, VbaCapabilityKindDto,
    VbaCapabilityPolicy, VbaCapabilityPolicyDto, VbaCapabilityRequest, VbaCapabilityRequestDto,
    VbaHostObjectRequest, VbaHostObjectRequestDto, VbaVfsOperationDto,
    clipboard_operation_from_dto, clipboard_operation_to_dto, decode_b64, encode_b64,
    file_picker_from_dto, file_picker_to_dto, form_spec_from_dto, form_spec_to_dto,
    host_control_from_dto, host_control_to_dto, http_request_from_dto, http_request_to_dto,
    invalid, validate_vfs_path,
};

/// Converts a VBA capability request to wire DTO.
pub fn capability_request_to_dto(
    request: &VbaCapabilityRequest,
) -> Result<VbaCapabilityRequestDto, RuntimeWireError> {
    if request.id.is_empty() {
        return Err(invalid("vba capability request", "id cannot be empty"));
    }
    Ok(VbaCapabilityRequestDto {
        id: request.id.clone(),
        kind: capability_kind_to_dto(&request.kind)?,
        policy: capability_policy_to_dto(&request.policy)?,
        description: request.description.clone(),
        origin: request.origin.clone(),
    })
}

/// Converts a wire VBA capability request to the domain type.
pub fn capability_request_from_dto(
    dto: &VbaCapabilityRequestDto,
) -> Result<VbaCapabilityRequest, RuntimeWireError> {
    capability_request_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire VBA capability request using explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid request data or exceeded limits.
pub fn capability_request_from_dto_with_limits(
    dto: &VbaCapabilityRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaCapabilityRequest, RuntimeWireError> {
    if dto.id.is_empty() {
        return Err(invalid("vba capability request", "id cannot be empty"));
    }
    Ok(VbaCapabilityRequest {
        id: dto.id.clone(),
        kind: capability_kind_from_dto(&dto.kind, limits)?,
        policy: capability_policy_from_dto(&dto.policy)?,
        description: dto.description.clone(),
        origin: dto.origin.clone(),
    })
}

fn capability_policy_to_dto(
    policy: &VbaCapabilityPolicy,
) -> Result<VbaCapabilityPolicyDto, RuntimeWireError> {
    Ok(VbaCapabilityPolicyDto {
        allowlist: policy.allowlist.clone(),
        require_consent: policy.require_consent,
        max_bytes: policy.max_bytes,
        timeout_ms: policy.timeout_ms,
        allow_redirects: policy.allow_redirects,
        max_redirects: policy.max_redirects,
    })
}

fn capability_policy_from_dto(
    dto: &VbaCapabilityPolicyDto,
) -> Result<VbaCapabilityPolicy, RuntimeWireError> {
    if dto.max_bytes == Some(0) || dto.timeout_ms == Some(0) {
        return Err(invalid(
            "vba capability policy",
            "max_bytes/timeout_ms must be greater than zero",
        ));
    }
    if dto.allowlist.iter().any(|entry| entry.trim().is_empty()) {
        return Err(invalid(
            "vba capability policy",
            "allowlist entries cannot be empty",
        ));
    }
    Ok(VbaCapabilityPolicy {
        allowlist: dto.allowlist.clone(),
        require_consent: dto.require_consent,
        max_bytes: dto.max_bytes,
        timeout_ms: dto.timeout_ms,
        allow_redirects: dto.allow_redirects,
        max_redirects: dto.max_redirects,
    })
}

fn capability_kind_to_dto(
    kind: &VbaCapabilityKind,
) -> Result<VbaCapabilityKindDto, RuntimeWireError> {
    Ok(match kind {
        VbaCapabilityKind::Vfs(operation) => VbaCapabilityKindDto::Vfs {
            operation: vfs_operation_to_dto(operation),
        },
        VbaCapabilityKind::Http(request) => VbaCapabilityKindDto::Http {
            request: http_request_to_dto(request),
        },
        VbaCapabilityKind::EnvironmentLookup { name } => {
            VbaCapabilityKindDto::EnvironmentLookup { name: name.clone() }
        }
        VbaCapabilityKind::Clipboard(operation) => VbaCapabilityKindDto::Clipboard {
            operation: clipboard_operation_to_dto(operation),
        },
        VbaCapabilityKind::FilePicker(request) => VbaCapabilityKindDto::FilePicker {
            request: file_picker_to_dto(request),
        },
        VbaCapabilityKind::FormShow { name, spec } => VbaCapabilityKindDto::FormShow {
            name: name.clone(),
            spec: form_spec_to_dto(spec)?,
        },
        VbaCapabilityKind::HostObject(request) => VbaCapabilityKindDto::HostObject {
            request: VbaHostObjectRequestDto {
                prog_id: request.prog_id.clone(),
                arguments: request.arguments.clone(),
            },
        },
        VbaCapabilityKind::ExternalData { source, query } => VbaCapabilityKindDto::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        VbaCapabilityKind::HostControl(operation) => VbaCapabilityKindDto::HostControl {
            operation: host_control_to_dto(operation),
        },
    })
}

fn capability_kind_from_dto(
    dto: &VbaCapabilityKindDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaCapabilityKind, RuntimeWireError> {
    Ok(match dto {
        VbaCapabilityKindDto::Vfs { operation } => {
            VbaCapabilityKind::Vfs(vfs_operation_from_dto(operation, limits)?)
        }
        VbaCapabilityKindDto::Http { request } => {
            VbaCapabilityKind::Http(http_request_from_dto(request, limits)?)
        }
        VbaCapabilityKindDto::EnvironmentLookup { name } => {
            if name.is_empty() {
                return Err(invalid(
                    "vba capability",
                    "environment name cannot be empty",
                ));
            }
            VbaCapabilityKind::EnvironmentLookup { name: name.clone() }
        }
        VbaCapabilityKindDto::Clipboard { operation } => {
            VbaCapabilityKind::Clipboard(clipboard_operation_from_dto(operation, limits)?)
        }
        VbaCapabilityKindDto::FilePicker { request } => {
            VbaCapabilityKind::FilePicker(file_picker_from_dto(request)?)
        }
        VbaCapabilityKindDto::FormShow { name, spec } => {
            if name.is_empty() {
                return Err(invalid("vba capability", "form name cannot be empty"));
            }
            VbaCapabilityKind::FormShow {
                name: name.clone(),
                spec: form_spec_from_dto(spec)?,
            }
        }
        VbaCapabilityKindDto::HostObject { request } => {
            if request.prog_id.is_empty() {
                return Err(invalid(
                    "vba capability",
                    "host object ProgID cannot be empty",
                ));
            }
            VbaCapabilityKind::HostObject(VbaHostObjectRequest {
                prog_id: request.prog_id.clone(),
                arguments: request.arguments.clone(),
            })
        }
        VbaCapabilityKindDto::ExternalData { source, query } => {
            if source.is_empty() {
                return Err(invalid(
                    "vba capability",
                    "external data source cannot be empty",
                ));
            }
            VbaCapabilityKind::ExternalData {
                source: source.clone(),
                query: query.clone(),
            }
        }
        VbaCapabilityKindDto::HostControl { operation } => {
            VbaCapabilityKind::HostControl(host_control_from_dto(operation))
        }
    })
}

fn vfs_operation_to_dto(operation: &teburu_vba::VfsOperation) -> VbaVfsOperationDto {
    match operation {
        teburu_vba::VfsOperation::Read { path } => VbaVfsOperationDto::Read { path: path.clone() },
        teburu_vba::VfsOperation::Write { path, data } => VbaVfsOperationDto::Write {
            path: path.clone(),
            data_base64: encode_b64(data),
        },
        teburu_vba::VfsOperation::Append { path, data } => VbaVfsOperationDto::Append {
            path: path.clone(),
            data_base64: encode_b64(data),
        },
        teburu_vba::VfsOperation::Exists { path } => {
            VbaVfsOperationDto::Exists { path: path.clone() }
        }
        teburu_vba::VfsOperation::List { path } => VbaVfsOperationDto::List { path: path.clone() },
        teburu_vba::VfsOperation::CreateDir { path } => {
            VbaVfsOperationDto::CreateDir { path: path.clone() }
        }
        teburu_vba::VfsOperation::Remove { path } => {
            VbaVfsOperationDto::Remove { path: path.clone() }
        }
        teburu_vba::VfsOperation::SetAttributes { path, attributes } => {
            VbaVfsOperationDto::SetAttributes {
                path: path.clone(),
                attributes: *attributes,
            }
        }
        teburu_vba::VfsOperation::Stat { path } => VbaVfsOperationDto::Stat { path: path.clone() },
        teburu_vba::VfsOperation::ChDir { path } => {
            VbaVfsOperationDto::ChDir { path: path.clone() }
        }
        teburu_vba::VfsOperation::CurrentDir => VbaVfsOperationDto::CurrentDir,
        teburu_vba::VfsOperation::RemoveDir { path } => {
            VbaVfsOperationDto::RemoveDir { path: path.clone() }
        }
    }
}

fn vfs_operation_from_dto(
    dto: &VbaVfsOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::VfsOperation, RuntimeWireError> {
    Ok(match dto {
        VbaVfsOperationDto::Read { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Read { path: path.clone() }
        }
        VbaVfsOperationDto::Write { path, data_base64 } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Write {
                path: path.clone(),
                data: decode_b64("vba vfs.write", data_base64, limits)?,
            }
        }
        VbaVfsOperationDto::Append { path, data_base64 } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Append {
                path: path.clone(),
                data: decode_b64("vba vfs.append", data_base64, limits)?,
            }
        }
        VbaVfsOperationDto::Exists { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Exists { path: path.clone() }
        }
        VbaVfsOperationDto::List { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::List { path: path.clone() }
        }
        VbaVfsOperationDto::CreateDir { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::CreateDir { path: path.clone() }
        }
        VbaVfsOperationDto::Remove { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Remove { path: path.clone() }
        }
        VbaVfsOperationDto::SetAttributes { path, attributes } => {
            validate_vfs_path(path)?;
            if attributes & !39 != 0 {
                return Err(invalid("vba vfs", "Invalid file attributes"));
            }
            teburu_vba::VfsOperation::SetAttributes {
                path: path.clone(),
                attributes: *attributes,
            }
        }
        VbaVfsOperationDto::Stat { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Stat { path: path.clone() }
        }
        VbaVfsOperationDto::ChDir { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::ChDir { path: path.clone() }
        }
        VbaVfsOperationDto::CurrentDir => teburu_vba::VfsOperation::CurrentDir,
        VbaVfsOperationDto::RemoveDir { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::RemoveDir { path: path.clone() }
        }
    })
}
