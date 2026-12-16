use super::{
    RuntimeWireError, RuntimeWireLimits, VbaInputRequestDto, VbaInteractionRequestDto,
    VbaJournalOutcomeDto, VbaJournalRecordDto, VbaPendingRequestDto, VbaRequestKindDto,
    VbaRuntimeErrorDto, VbaSessionTaskDto, capability_request_from_dto_with_limits,
    capability_request_to_dto, capability_result_from_dto_with_limits, capability_result_to_dto,
    execution_event_from_dto, execution_event_to_dto, finite, invalid, message_from_dto,
    message_to_dto, u64from, usizefrom, vba_value_from_dto, vba_value_to_dto,
    workbook_event_from_dto, workbook_event_to_dto,
};

/// Converts a snapshot task to wire DTO.
pub fn task_to_dto(
    task: &teburu_vba::SessionTaskSnapshot,
) -> Result<VbaSessionTaskDto, RuntimeWireError> {
    Ok(match task {
        teburu_vba::SessionTaskSnapshot::Procedure { name, args } => VbaSessionTaskDto::Procedure {
            name: name.clone(),
            args: args
                .iter()
                .map(vba_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
        teburu_vba::SessionTaskSnapshot::Event { event, args } => VbaSessionTaskDto::Event {
            event: workbook_event_to_dto(event),
            args: args
                .iter()
                .map(vba_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
    })
}

/// Converts wire task DTO to domain snapshot task.
///
/// # Errors
///
/// Returns a wire error for invalid values/events.
pub fn task_from_dto(
    dto: &VbaSessionTaskDto,
) -> Result<teburu_vba::SessionTaskSnapshot, RuntimeWireError> {
    Ok(match dto {
        VbaSessionTaskDto::Procedure { name, args } => {
            if name.trim().is_empty() {
                return Err(invalid(
                    "vba session task",
                    "procedure name cannot be empty",
                ));
            }
            teburu_vba::SessionTaskSnapshot::Procedure {
                name: name.clone(),
                args: args
                    .iter()
                    .map(vba_value_from_dto)
                    .collect::<Result<Vec<_>, _>>()?,
            }
        }
        VbaSessionTaskDto::Event { event, args } => teburu_vba::SessionTaskSnapshot::Event {
            event: workbook_event_from_dto(event)?,
            args: args
                .iter()
                .map(vba_value_from_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
    })
}

/// Converts a journal interaction request to wire DTO.
pub fn interaction_request_to_dto(
    request: &teburu_vba::InteractionRequestSnapshot,
) -> Result<VbaInteractionRequestDto, RuntimeWireError> {
    Ok(match request {
        teburu_vba::InteractionRequestSnapshot::Prompt(request) => {
            VbaInteractionRequestDto::Prompt {
                request: VbaInputRequestDto {
                    prompt: request.prompt.clone(),
                    title: request.title.clone(),
                    default_value: request.default_value.clone(),
                    kind: request.kind,
                },
            }
        }
        teburu_vba::InteractionRequestSnapshot::Message(message) => {
            VbaInteractionRequestDto::Message {
                message: message_to_dto(message),
            }
        }
        teburu_vba::InteractionRequestSnapshot::Capability(request) => {
            VbaInteractionRequestDto::Capability {
                request: capability_request_to_dto(request)?,
            }
        }
        teburu_vba::InteractionRequestSnapshot::Clock => VbaInteractionRequestDto::Clock,
        teburu_vba::InteractionRequestSnapshot::Timer => VbaInteractionRequestDto::Timer,
        teburu_vba::InteractionRequestSnapshot::RandomSeed => VbaInteractionRequestDto::RandomSeed,
    })
}

/// Converts a wire journal request to domain snapshot request.
pub fn interaction_request_from_dto(
    dto: &VbaInteractionRequestDto,
) -> Result<teburu_vba::InteractionRequestSnapshot, RuntimeWireError> {
    interaction_request_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire journal interaction request with explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid request data or exceeded limits.
pub fn interaction_request_from_dto_with_limits(
    dto: &VbaInteractionRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::InteractionRequestSnapshot, RuntimeWireError> {
    Ok(match dto {
        VbaInteractionRequestDto::Prompt { request } => {
            if request.prompt.is_empty() {
                return Err(invalid("vba interaction request", "prompt cannot be empty"));
            }
            teburu_vba::InteractionRequestSnapshot::Prompt(teburu_vba::VbaInputRequest {
                prompt: request.prompt.clone(),
                title: request.title.clone(),
                default_value: request.default_value.clone(),
                kind: request.kind,
            })
        }
        VbaInteractionRequestDto::Message { message } => {
            teburu_vba::InteractionRequestSnapshot::Message(message_from_dto(message)?)
        }
        VbaInteractionRequestDto::Capability { request } => {
            teburu_vba::InteractionRequestSnapshot::Capability(
                capability_request_from_dto_with_limits(request, limits)?,
            )
        }
        VbaInteractionRequestDto::Clock => teburu_vba::InteractionRequestSnapshot::Clock,
        VbaInteractionRequestDto::Timer => teburu_vba::InteractionRequestSnapshot::Timer,
        VbaInteractionRequestDto::RandomSeed => teburu_vba::InteractionRequestSnapshot::RandomSeed,
    })
}

/// Converts a journal outcome to wire DTO.
pub fn journal_outcome_to_dto(
    outcome: &teburu_vba::JournalOutcomeSnapshot,
) -> Result<VbaJournalOutcomeDto, RuntimeWireError> {
    Ok(match outcome {
        teburu_vba::JournalOutcomeSnapshot::Input(value) => VbaJournalOutcomeDto::Input {
            value: value.clone(),
        },
        teburu_vba::JournalOutcomeSnapshot::Message(button) => {
            VbaJournalOutcomeDto::Message { button: *button }
        }
        teburu_vba::JournalOutcomeSnapshot::Capability(result) => {
            VbaJournalOutcomeDto::Capability {
                result: capability_result_to_dto(result)?,
            }
        }
        teburu_vba::JournalOutcomeSnapshot::Clock(value) => VbaJournalOutcomeDto::Clock {
            value: value.map(|v| finite("vba journal.clock", v)).transpose()?,
        },
        teburu_vba::JournalOutcomeSnapshot::Timer(value) => VbaJournalOutcomeDto::Timer {
            value: value.map(|v| finite("vba journal.timer", v)).transpose()?,
        },
        teburu_vba::JournalOutcomeSnapshot::RandomSeed(value) => {
            VbaJournalOutcomeDto::RandomSeed { value: *value }
        }
        teburu_vba::JournalOutcomeSnapshot::Cancelled => VbaJournalOutcomeDto::Cancelled,
        teburu_vba::JournalOutcomeSnapshot::Denied { code, detail } => {
            VbaJournalOutcomeDto::Denied {
                code: code.clone(),
                detail: detail.clone(),
            }
        }
        teburu_vba::JournalOutcomeSnapshot::Timeout { detail } => VbaJournalOutcomeDto::Timeout {
            detail: detail.clone(),
        },
    })
}

/// Converts a wire journal outcome to domain snapshot outcome.
///
/// # Errors
///
/// Returns a wire error for invalid result payloads or non-finite numbers.
pub fn journal_outcome_from_dto(
    dto: &VbaJournalOutcomeDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::JournalOutcomeSnapshot, RuntimeWireError> {
    Ok(match dto {
        VbaJournalOutcomeDto::Input { value } => {
            teburu_vba::JournalOutcomeSnapshot::Input(value.clone())
        }
        VbaJournalOutcomeDto::Message { button } => {
            teburu_vba::JournalOutcomeSnapshot::Message(*button)
        }
        VbaJournalOutcomeDto::Capability { result } => {
            teburu_vba::JournalOutcomeSnapshot::Capability(capability_result_from_dto_with_limits(
                result, limits,
            )?)
        }
        VbaJournalOutcomeDto::Clock { value } => teburu_vba::JournalOutcomeSnapshot::Clock(
            value.map(|v| finite("vba journal.clock", v)).transpose()?,
        ),
        VbaJournalOutcomeDto::Timer { value } => teburu_vba::JournalOutcomeSnapshot::Timer(
            value.map(|v| finite("vba journal.timer", v)).transpose()?,
        ),
        VbaJournalOutcomeDto::RandomSeed { value } => {
            teburu_vba::JournalOutcomeSnapshot::RandomSeed(*value)
        }
        VbaJournalOutcomeDto::Cancelled => teburu_vba::JournalOutcomeSnapshot::Cancelled,
        VbaJournalOutcomeDto::Denied { code, detail } => {
            teburu_vba::JournalOutcomeSnapshot::Denied {
                code: code.clone(),
                detail: detail.clone(),
            }
        }
        VbaJournalOutcomeDto::Timeout { detail } => teburu_vba::JournalOutcomeSnapshot::Timeout {
            detail: detail.clone(),
        },
    })
}

fn journal_request_matches_outcome(
    request: &VbaInteractionRequestDto,
    outcome: &VbaJournalOutcomeDto,
) -> bool {
    matches!(
        (request, outcome),
        (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Input { .. }
        ) | (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Denied { .. }
        ) | (
            VbaInteractionRequestDto::Prompt { .. }
                | VbaInteractionRequestDto::Message { .. }
                | VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Cancelled
        ) | (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Timeout { .. }
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Message { .. }
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Denied { .. }
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Timeout { .. }
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Capability { .. }
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Denied { .. }
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Timeout { .. }
        ) | (
            VbaInteractionRequestDto::Clock,
            VbaJournalOutcomeDto::Clock { .. }
        ) | (
            VbaInteractionRequestDto::Timer,
            VbaJournalOutcomeDto::Timer { .. }
        ) | (
            VbaInteractionRequestDto::RandomSeed,
            VbaJournalOutcomeDto::RandomSeed { .. }
        )
    )
}

/// Converts a journal record to wire DTO.
pub fn journal_record_to_dto(
    record: &teburu_vba::JournalRecordSnapshot,
) -> Result<VbaJournalRecordDto, RuntimeWireError> {
    Ok(VbaJournalRecordDto {
        request: interaction_request_to_dto(&record.request)?,
        outcome: journal_outcome_to_dto(&record.outcome)?,
        events: record
            .events
            .iter()
            .map(execution_event_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a wire journal record to domain snapshot record.
pub fn journal_record_from_dto(
    dto: &VbaJournalRecordDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::JournalRecordSnapshot, RuntimeWireError> {
    if !journal_request_matches_outcome(&dto.request, &dto.outcome) {
        return Err(invalid(
            "vba journal record",
            "journal outcome kind does not match request kind",
        ));
    }
    Ok(teburu_vba::JournalRecordSnapshot {
        request: interaction_request_from_dto_with_limits(&dto.request, limits)?,
        outcome: journal_outcome_from_dto(&dto.outcome, limits)?,
        events: dto
            .events
            .iter()
            .map(execution_event_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

fn known_vba_error_code(code: &str) -> Option<&'static str> {
    Some(match code {
        "vba.capability.cancelled" => "vba.capability.cancelled",
        "vba.capability.clipboard_denied" => "vba.capability.clipboard_denied",
        "vba.capability.clock_unavailable" => "vba.capability.clock_unavailable",
        "vba.capability.declined" => "vba.capability.declined",
        "vba.capability.denied" => "vba.capability.denied",
        "vba.capability.environment_unavailable" => "vba.capability.environment_unavailable",
        "vba.capability.external_data_unavailable" => "vba.capability.external_data_unavailable",
        "vba.capability.factory_failed" => "vba.capability.factory_failed",
        "vba.capability.file_attributes_unsupported" => {
            "vba.capability.file_attributes_unsupported"
        }
        "vba.capability.file_handle_unavailable" => "vba.capability.file_handle_unavailable",
        "vba.capability.file_unavailable" => "vba.capability.file_unavailable",
        "vba.capability.form_denied" => "vba.capability.form_denied",
        "vba.capability.form_failed" => "vba.capability.form_failed",
        "vba.capability.form_unavailable" => "vba.capability.form_unavailable",
        "vba.capability.host_control_unavailable" => "vba.capability.host_control_unavailable",
        "vba.capability.http_denied" => "vba.capability.http_denied",
        "vba.capability.input_unavailable" => "vba.capability.input_unavailable",
        "vba.capability.message_unavailable" => "vba.capability.message_unavailable",
        "vba.capability.picker_denied" => "vba.capability.picker_denied",
        "vba.capability.picker_failed" => "vba.capability.picker_failed",
        "vba.capability.reply_mismatch" => "vba.capability.reply_mismatch",
        "vba.capability.timeout" => "vba.capability.timeout",
        "vba.capability.unavailable" => "vba.capability.unavailable",
        "vba.capability.vfs_denied" => "vba.capability.vfs_denied",
        "vba.capability.vfs_unavailable" => "vba.capability.vfs_unavailable",
        "vba.events.depth_limit" => "vba.events.depth_limit",
        "vba.events.handler_limit" => "vba.events.handler_limit",
        "vba.runtime.unsupported_format" => "vba.runtime.unsupported_format",
        "vba.runtime.unsupported_feature" => "vba.runtime.unsupported_feature",
        "vba.runtime.unsupported_host_object" => "vba.runtime.unsupported_host_object",
        "vba.runtime.unsupported_object_member" => "vba.runtime.unsupported_object_member",
        "vba.runtime.failed" => "vba.runtime.failed",
        "vba.runtime.invalid_limits" => "vba.runtime.invalid_limits",
        "vba.object.advanced_filter_unsupported" => "vba.object.advanced_filter_unsupported",
        "vba.object.edit_blocked" => "vba.object.edit_blocked",
        "vba.object.export_unsupported" => "vba.object.export_unsupported",
        "vba.object.evaluation_failed" => "vba.object.evaluation_failed",
        "vba.object.format_condition_type_unsupported" => {
            "vba.object.format_condition_type_unsupported"
        }
        "vba.object.fso_member_unsupported" => "vba.object.fso_member_unsupported",
        "vba.object.invalid_argument" => "vba.object.invalid_argument",
        "vba.object.invalid_reference" => "vba.object.invalid_reference",
        "vba.object.print_unsupported" => "vba.object.print_unsupported",
        "vba.object.r1c1_unsupported" => "vba.object.r1c1_unsupported",
        "vba.object.range_too_large" => "vba.object.range_too_large",
        "vba.object.search_unsupported" => "vba.object.search_unsupported",
        "vba.object.special_cells_unsupported" => "vba.object.special_cells_unsupported",
        "vba.object.unknown_sheet" => "vba.object.unknown_sheet",
        "vba.object.unrepresentable" => "vba.object.unrepresentable",
        "vba.object.unsupported_member" => "vba.object.unsupported_member",
        "vba.object.unsupported_operation" => "vba.object.unsupported_operation",
        "vba.object.worksheet_function_unavailable" => "vba.object.worksheet_function_unavailable",
        "vba.forms.binary_designer_unsupported" => "vba.forms.binary_designer_unsupported",
        "vba.forms.invalid_choice" => "vba.forms.invalid_choice",
        "vba.forms.invalid_field_value" => "vba.forms.invalid_field_value",
        "vba.forms.required_field_missing" => "vba.forms.required_field_missing",
        "vba.forms.response_too_large" => "vba.forms.response_too_large",
        "vba.forms.unknown_field" => "vba.forms.unknown_field",
        "vba.forms.unknown_form" => "vba.forms.unknown_form",
        "vba.network.timeout" => "vba.network.timeout",
        "vba.network.transport_failed" => "vba.network.transport_failed",
        "vba.network.consent_required" => "vba.network.consent_required",
        "vba.network.host_not_allowed" => "vba.network.host_not_allowed",
        "vba.network.invalid_header" => "vba.network.invalid_header",
        "vba.network.invalid_url" => "vba.network.invalid_url",
        "vba.network.method_not_allowed" => "vba.network.method_not_allowed",
        "vba.network.port_not_allowed" => "vba.network.port_not_allowed",
        "vba.network.private_address_blocked" => "vba.network.private_address_blocked",
        "vba.network.rate_limited" => "vba.network.rate_limited",
        "vba.network.request_too_large" => "vba.network.request_too_large",
        "vba.network.response_too_large" => "vba.network.response_too_large",
        "vba.network.scheme_not_allowed" => "vba.network.scheme_not_allowed",
        "vba.network.too_many_headers" => "vba.network.too_many_headers",
        "vba.network.too_many_redirects" => "vba.network.too_many_redirects",
        "vba.network.url_too_long" => "vba.network.url_too_long",
        "vba.vfs.failed" => "vba.vfs.failed",
        "vba.sandbox.com_blocked" => "vba.sandbox.com_blocked",
        "vba.sandbox.createobject_blocked" => "vba.sandbox.createobject_blocked",
        "vba.sandbox.credentials_blocked" => "vba.sandbox.credentials_blocked",
        "vba.sandbox.declare_blocked" => "vba.sandbox.declare_blocked",
        "vba.sandbox.getobject_blocked" => "vba.sandbox.getobject_blocked",
        "vba.sandbox.os_platform_blocked" => "vba.sandbox.os_platform_blocked",
        "vba.sandbox.quit_blocked" => "vba.sandbox.quit_blocked",
        "vba.sandbox.registry_blocked" => "vba.sandbox.registry_blocked",
        "vba.sandbox.shell_blocked" => "vba.sandbox.shell_blocked",
        "vba.sandbox.ui_automation_blocked" => "vba.sandbox.ui_automation_blocked",
        "vba.protocol.capability_mismatch" => "vba.protocol.capability_mismatch",
        "vba.protocol.input_type_mismatch" => "vba.protocol.input_type_mismatch",
        "vba.protocol.invalid_button" => "vba.protocol.invalid_button",
        "vba.protocol.invalid_custom_result" => "vba.protocol.invalid_custom_result",
        "vba.protocol.invalid_form_response" => "vba.protocol.invalid_form_response",
        "vba.protocol.invalid_state" => "vba.protocol.invalid_state",
        "vba.protocol.missing_response" => "vba.protocol.missing_response",
        "vba.protocol.no_task" => "vba.protocol.no_task",
        "vba.protocol.not_attached" => "vba.protocol.not_attached",
        "vba.protocol.unsupported_http_method" => "vba.protocol.unsupported_http_method",
        _ => return None,
    })
}

/// Converts a VBA runtime error to wire DTO.
pub fn runtime_error_to_dto(
    error: &teburu_vba::RuntimeError,
) -> Result<VbaRuntimeErrorDto, RuntimeWireError> {
    Ok(match error {
        teburu_vba::RuntimeError::Vba {
            number,
            description,
            source,
        } => VbaRuntimeErrorDto::Vba {
            number: *number,
            description: description.clone(),
            source: source.clone(),
        },
        teburu_vba::RuntimeError::Denied {
            code,
            construct,
            detail,
        } => VbaRuntimeErrorDto::Denied {
            code: (*code).to_string(),
            construct: construct.clone(),
            detail: detail.clone(),
        },
        teburu_vba::RuntimeError::Unsupported {
            code,
            feature,
            detail,
        } => VbaRuntimeErrorDto::Unsupported {
            code: (*code).to_string(),
            feature: feature.clone(),
            detail: detail.clone(),
        },
        teburu_vba::RuntimeError::UndefinedName { name } => {
            VbaRuntimeErrorDto::UndefinedName { name: name.clone() }
        }
        teburu_vba::RuntimeError::FuelExhausted { limit } => {
            VbaRuntimeErrorDto::FuelExhausted { limit: *limit }
        }
        teburu_vba::RuntimeError::CallDepthExceeded { limit } => {
            VbaRuntimeErrorDto::CallDepthExceeded {
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::ArrayLimitExceeded { cells, limit } => {
            VbaRuntimeErrorDto::ArrayLimitExceeded {
                cells: u64from(*cells)?,
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::StringLimitExceeded { bytes, limit } => {
            VbaRuntimeErrorDto::StringLimitExceeded {
                bytes: u64from(*bytes)?,
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::ObjectLimitExceeded { limit } => {
            VbaRuntimeErrorDto::ObjectLimitExceeded {
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::Suspended(request) => VbaRuntimeErrorDto::Suspended {
            request: VbaPendingRequestDto {
                id: request.id.clone(),
                kind: match request.kind {
                    teburu_vba::RequestKind::Input => VbaRequestKindDto::Input,
                    teburu_vba::RequestKind::Message => VbaRequestKindDto::Message,
                    teburu_vba::RequestKind::Capability => VbaRequestKindDto::Capability,
                },
                prompt: request.prompt.clone(),
                details: request.details.clone(),
            },
        },
    })
}

/// Converts a wire runtime error DTO to the domain type.
///
/// Unknown future non-catchable diagnostic codes fail closed.
///
/// # Errors
///
/// Returns a wire error for unknown/unsupported static code literals or
/// non-representable integer widths.
pub fn runtime_error_from_dto(
    dto: &VbaRuntimeErrorDto,
) -> Result<teburu_vba::RuntimeError, RuntimeWireError> {
    Ok(match dto {
        VbaRuntimeErrorDto::Vba {
            number,
            description,
            source,
        } => teburu_vba::RuntimeError::Vba {
            number: *number,
            description: description.clone(),
            source: source.clone(),
        },
        VbaRuntimeErrorDto::Denied {
            code,
            construct,
            detail,
        } => teburu_vba::RuntimeError::Denied {
            code: known_vba_error_code(code).ok_or_else(|| {
                invalid(
                    "vba runtime error.denied.code",
                    format!("unknown/unsupported VBA diagnostic code {code:?}"),
                )
            })?,
            construct: construct.clone(),
            detail: detail.clone(),
        },
        VbaRuntimeErrorDto::Unsupported {
            code,
            feature,
            detail,
        } => teburu_vba::RuntimeError::Unsupported {
            code: known_vba_error_code(code).ok_or_else(|| {
                invalid(
                    "vba runtime error.unsupported.code",
                    format!("unknown/unsupported VBA diagnostic code {code:?}"),
                )
            })?,
            feature: feature.clone(),
            detail: detail.clone(),
        },
        VbaRuntimeErrorDto::UndefinedName { name } => {
            teburu_vba::RuntimeError::UndefinedName { name: name.clone() }
        }
        VbaRuntimeErrorDto::FuelExhausted { limit } => {
            teburu_vba::RuntimeError::FuelExhausted { limit: *limit }
        }
        VbaRuntimeErrorDto::CallDepthExceeded { limit } => {
            teburu_vba::RuntimeError::CallDepthExceeded {
                limit: usizefrom("vba runtime error.call_depth", *limit)?,
            }
        }
        VbaRuntimeErrorDto::ArrayLimitExceeded { cells, limit } => {
            teburu_vba::RuntimeError::ArrayLimitExceeded {
                cells: usizefrom("vba runtime error.array.cells", *cells)?,
                limit: usizefrom("vba runtime error.array.limit", *limit)?,
            }
        }
        VbaRuntimeErrorDto::StringLimitExceeded { bytes, limit } => {
            teburu_vba::RuntimeError::StringLimitExceeded {
                bytes: usizefrom("vba runtime error.string.bytes", *bytes)?,
                limit: usizefrom("vba runtime error.string.limit", *limit)?,
            }
        }
        VbaRuntimeErrorDto::ObjectLimitExceeded { limit } => {
            teburu_vba::RuntimeError::ObjectLimitExceeded {
                limit: usizefrom("vba runtime error.object.limit", *limit)?,
            }
        }
        VbaRuntimeErrorDto::Suspended { request } => {
            if request.id.is_empty() {
                return Err(invalid(
                    "vba runtime error.suspended",
                    "request id cannot be empty",
                ));
            }
            teburu_vba::RuntimeError::Suspended(teburu_vba::PendingRequest::new(
                request.id.clone(),
                match request.kind {
                    VbaRequestKindDto::Input => teburu_vba::RequestKind::Input,
                    VbaRequestKindDto::Message => teburu_vba::RequestKind::Message,
                    VbaRequestKindDto::Capability => teburu_vba::RequestKind::Capability,
                },
                request.prompt.clone(),
                request.details.clone(),
            ))
        }
    })
}
