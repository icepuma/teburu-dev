use super::{
    RangeRef, RuntimeWireError, VbaExecutionEvent, VbaExecutionEventDto, VbaNetworkEffectDto,
    VbaSessionStateDto, VbaWorkbookEventDto, file_effect_from_dto, file_effect_to_dto,
    form_spec_from_dto, form_spec_to_dto, invalid, u64from, usizefrom,
};

/// Converts a VBA execution event to wire DTO.
pub fn execution_event_to_dto(
    event: &VbaExecutionEvent,
) -> Result<VbaExecutionEventDto, RuntimeWireError> {
    Ok(match event {
        VbaExecutionEvent::Message {
            prompt,
            buttons,
            kind,
            title,
            response,
        } => VbaExecutionEventDto::Message {
            prompt: prompt.clone(),
            buttons: *buttons,
            message_kind: *kind,
            title: title.clone(),
            response: *response,
        },
        VbaExecutionEvent::Prompt {
            prompt,
            title,
            default_value,
        } => VbaExecutionEventDto::Prompt {
            prompt: prompt.clone(),
            title: title.clone(),
            default_value: default_value.clone(),
        },
        VbaExecutionEvent::FormShown { form, spec } => VbaExecutionEventDto::FormShown {
            form: form.clone(),
            spec: form_spec_to_dto(spec)?,
        },
        VbaExecutionEvent::FormResult { form, cancelled } => VbaExecutionEventDto::FormResult {
            form: form.clone(),
            cancelled: *cancelled,
        },
        VbaExecutionEvent::File(effect) => VbaExecutionEventDto::File {
            effect: file_effect_to_dto(effect),
        },
        VbaExecutionEvent::Network(effect) => VbaExecutionEventDto::Network {
            effect: VbaNetworkEffectDto {
                method: effect.method.clone(),
                url: effect.url.clone(),
                final_url: effect.final_url.clone(),
                status: effect.status,
                request_bytes: effect.request_bytes,
                response_bytes: effect.response_bytes,
                redirects: effect.redirects,
            },
        },
        VbaExecutionEvent::EnvironmentLookup { name, found } => {
            VbaExecutionEventDto::EnvironmentLookup {
                name: name.clone(),
                found: *found,
            }
        }
        VbaExecutionEvent::Clipboard { operation, bytes } => VbaExecutionEventDto::Clipboard {
            operation: (*operation).to_string(),
            bytes: u64from(*bytes)?,
        },
        VbaExecutionEvent::FilePicker { selected } => VbaExecutionEventDto::FilePicker {
            selected: selected.clone(),
        },
        VbaExecutionEvent::HostObjectCreated { prog_id } => {
            VbaExecutionEventDto::HostObjectCreated {
                prog_id: prog_id.clone(),
            }
        }
        VbaExecutionEvent::HostControl {
            operation,
            milliseconds,
        } => VbaExecutionEventDto::HostControl {
            operation: (*operation).to_string(),
            milliseconds: *milliseconds,
        },
        VbaExecutionEvent::PolicyDenied { code, detail } => VbaExecutionEventDto::PolicyDenied {
            code: code.clone(),
            detail: detail.clone(),
        },
    })
}

/// Converts a wire execution event to the domain type.
///
/// # Errors
///
/// Returns a wire error for malformed form specs or unknown static operation
/// names from a newer schema.
pub fn execution_event_from_dto(
    dto: &VbaExecutionEventDto,
) -> Result<VbaExecutionEvent, RuntimeWireError> {
    Ok(match dto {
        VbaExecutionEventDto::Message {
            prompt,
            buttons,
            message_kind,
            title,
            response,
        } => VbaExecutionEvent::Message {
            prompt: prompt.clone(),
            buttons: *buttons,
            kind: *message_kind,
            title: title.clone(),
            response: *response,
        },
        VbaExecutionEventDto::Prompt {
            prompt,
            title,
            default_value,
        } => VbaExecutionEvent::Prompt {
            prompt: prompt.clone(),
            title: title.clone(),
            default_value: default_value.clone(),
        },
        VbaExecutionEventDto::FormShown { form, spec } => VbaExecutionEvent::FormShown {
            form: form.clone(),
            spec: Box::new(form_spec_from_dto(spec)?),
        },
        VbaExecutionEventDto::FormResult { form, cancelled } => VbaExecutionEvent::FormResult {
            form: form.clone(),
            cancelled: *cancelled,
        },
        VbaExecutionEventDto::File { effect } => {
            VbaExecutionEvent::File(file_effect_from_dto(effect))
        }
        VbaExecutionEventDto::Network { effect } => {
            VbaExecutionEvent::Network(teburu_vba::NetworkEffect {
                method: effect.method.clone(),
                url: effect.url.clone(),
                final_url: effect.final_url.clone(),
                status: effect.status,
                request_bytes: effect.request_bytes,
                response_bytes: effect.response_bytes,
                redirects: effect.redirects,
            })
        }
        VbaExecutionEventDto::EnvironmentLookup { name, found } => {
            VbaExecutionEvent::EnvironmentLookup {
                name: name.clone(),
                found: *found,
            }
        }
        VbaExecutionEventDto::Clipboard { operation, bytes } => {
            let op = match operation.as_str() {
                "read_text" => "read_text",
                "write_text" => "write_text",
                "read_bytes" => "read_bytes",
                "write_bytes" => "write_bytes",
                other => {
                    return Err(invalid(
                        "vba execution event.clipboard",
                        format!("unknown clipboard operation {other:?}"),
                    ));
                }
            };
            VbaExecutionEvent::Clipboard {
                operation: op,
                bytes: usizefrom("vba execution event.clipboard.bytes", *bytes)?,
            }
        }
        VbaExecutionEventDto::FilePicker { selected } => VbaExecutionEvent::FilePicker {
            selected: selected.clone(),
        },
        VbaExecutionEventDto::HostObjectCreated { prog_id } => {
            VbaExecutionEvent::HostObjectCreated {
                prog_id: prog_id.clone(),
            }
        }
        VbaExecutionEventDto::HostControl {
            operation,
            milliseconds,
        } => {
            let op = match operation.as_str() {
                "doevents" => "doevents",
                "beep" => "beep",
                "wait" => "wait",
                other => {
                    return Err(invalid(
                        "vba execution event.host_control",
                        format!("unknown host-control operation {other:?}"),
                    ));
                }
            };
            VbaExecutionEvent::HostControl {
                operation: op,
                milliseconds: *milliseconds,
            }
        }
        VbaExecutionEventDto::PolicyDenied { code, detail } => VbaExecutionEvent::PolicyDenied {
            code: code.clone(),
            detail: detail.clone(),
        },
    })
}

/// Converts a VBA session state to wire enum.
#[must_use]
pub const fn session_state_to_dto(state: teburu_vba::SessionState) -> VbaSessionStateDto {
    match state {
        teburu_vba::SessionState::Ready => VbaSessionStateDto::Ready,
        teburu_vba::SessionState::InputRequired => VbaSessionStateDto::InputRequired,
        teburu_vba::SessionState::Completed => VbaSessionStateDto::Completed,
        teburu_vba::SessionState::Failed => VbaSessionStateDto::Failed,
        teburu_vba::SessionState::Cancelled => VbaSessionStateDto::Cancelled,
    }
}

/// Converts a wire session state to domain enum.
#[must_use]
pub const fn session_state_from_dto(state: VbaSessionStateDto) -> teburu_vba::SessionState {
    match state {
        VbaSessionStateDto::Ready => teburu_vba::SessionState::Ready,
        VbaSessionStateDto::InputRequired => teburu_vba::SessionState::InputRequired,
        VbaSessionStateDto::Completed => teburu_vba::SessionState::Completed,
        VbaSessionStateDto::Failed => teburu_vba::SessionState::Failed,
        VbaSessionStateDto::Cancelled => teburu_vba::SessionState::Cancelled,
    }
}

/// Converts a workbook event to wire DTO.
#[must_use]
pub fn workbook_event_to_dto(event: &teburu_vba::WorkbookEvent) -> VbaWorkbookEventDto {
    match event {
        teburu_vba::WorkbookEvent::WorkbookOpen => VbaWorkbookEventDto::WorkbookOpen,
        teburu_vba::WorkbookEvent::WorkbookBeforeClose => VbaWorkbookEventDto::WorkbookBeforeClose,
        teburu_vba::WorkbookEvent::WorkbookBeforeSave { save_as_ui } => {
            VbaWorkbookEventDto::WorkbookBeforeSave {
                save_as_ui: *save_as_ui,
            }
        }
        teburu_vba::WorkbookEvent::SheetChange { sheet, range } => {
            VbaWorkbookEventDto::SheetChange {
                sheet: sheet.clone(),
                range: range.to_string(),
            }
        }
        teburu_vba::WorkbookEvent::SheetCalculate { sheet } => {
            VbaWorkbookEventDto::SheetCalculate {
                sheet: sheet.clone(),
            }
        }
        teburu_vba::WorkbookEvent::Application { name } => {
            VbaWorkbookEventDto::Application { name: name.clone() }
        }
        teburu_vba::WorkbookEvent::Custom { name } => {
            VbaWorkbookEventDto::Custom { name: name.clone() }
        }
    }
}

/// Converts a wire workbook event to the domain type.
///
/// # Errors
///
/// Returns a wire error for a non-canonical/invalid range reference.
pub fn workbook_event_from_dto(
    dto: &VbaWorkbookEventDto,
) -> Result<teburu_vba::WorkbookEvent, RuntimeWireError> {
    Ok(match dto {
        VbaWorkbookEventDto::WorkbookOpen => teburu_vba::WorkbookEvent::WorkbookOpen,
        VbaWorkbookEventDto::WorkbookBeforeClose => teburu_vba::WorkbookEvent::WorkbookBeforeClose,
        VbaWorkbookEventDto::WorkbookBeforeSave { save_as_ui } => {
            teburu_vba::WorkbookEvent::WorkbookBeforeSave {
                save_as_ui: *save_as_ui,
            }
        }
        VbaWorkbookEventDto::SheetChange { sheet, range } => {
            let parsed = RangeRef::parse_a1(range).map_err(|error| {
                invalid(
                    "vba workbook event.sheet_change.range",
                    format!("invalid range {range:?}: {error}"),
                )
            })?;
            if parsed.to_string() != *range {
                return Err(invalid(
                    "vba workbook event.sheet_change.range",
                    format!(
                        "range {range:?} is not canonical (expected {:?})",
                        parsed.to_string()
                    ),
                ));
            }
            teburu_vba::WorkbookEvent::SheetChange {
                sheet: sheet.clone(),
                range: parsed,
            }
        }
        VbaWorkbookEventDto::SheetCalculate { sheet } => {
            teburu_vba::WorkbookEvent::SheetCalculate {
                sheet: sheet.clone(),
            }
        }
        VbaWorkbookEventDto::Application { name } => {
            teburu_vba::WorkbookEvent::Application { name: name.clone() }
        }
        VbaWorkbookEventDto::Custom { name } => {
            teburu_vba::WorkbookEvent::Custom { name: name.clone() }
        }
    })
}
