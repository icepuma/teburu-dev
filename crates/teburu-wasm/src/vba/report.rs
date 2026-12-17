use super::{
    ExecutionEvent, ExecutionReport, JsonValue, PendingInteraction, PendingInteractionKind,
    SessionOutcome, VbaRuntimeError, WasmError, json, vba_capability_request_json,
    vba_form_spec_json, vba_state_name, vba_value_to_json,
};

pub(super) fn pending_interaction_json(pending: &PendingInteraction) -> JsonValue {
    let request = match &pending.kind {
        PendingInteractionKind::Input(input) => json!({
            "type": "input",
            "prompt": input.prompt,
            "title": input.title,
            "defaultValue": input.default_value,
            "kind": input.kind,
        }),
        PendingInteractionKind::Message(message) => json!({
            "type": "message",
            "prompt": message.prompt,
            "title": message.title,
            "buttons": message.buttons,
            "kind": message.kind,
        }),
        PendingInteractionKind::Capability(request) => vba_capability_request_json(request),
    };
    json!({
        "id": pending.id,
        "kind": pending.kind_name(),
        "summary": {
            "id": pending.summary.id,
            "kind": match pending.summary.kind {
                teburu::teburu_vba::RequestKind::Input => "input",
                teburu::teburu_vba::RequestKind::Message => "message",
                teburu::teburu_vba::RequestKind::Capability => "capability",
            },
            "prompt": pending.summary.prompt,
            "details": pending.summary.details,
        },
        "request": request,
    })
}

fn vba_runtime_error_json(error: &VbaRuntimeError) -> JsonValue {
    json!({
        "code": error.code(),
        "message": error.to_string(),
        "vbaNumber": error.vba_number(),
        "catchable": error.is_catchable(),
    })
}

pub(super) fn execution_report_json(report: &ExecutionReport) -> JsonValue {
    json!({
        "state": vba_state_name(report.state),
        "result": report.result.as_ref().map(vba_value_to_json),
        "error": report.error.as_ref().map(vba_runtime_error_json),
        "steps": report.steps,
        "resumes": report.resumes,
        "pending": report.pending.as_ref().map(pending_interaction_json),
        "events": report.events.iter().map(execution_event_json).collect::<Vec<_>>(),
        "messages": report.events.iter().filter(|event| matches!(event, ExecutionEvent::Message { .. } | ExecutionEvent::Prompt { .. } | ExecutionEvent::FormShown { .. } | ExecutionEvent::FormResult { .. })).map(execution_event_json).collect::<Vec<_>>(),
        "fileEffects": report.file_effects().into_iter().map(|effect| json!({
            "kind": file_effect_kind(effect.kind),
            "path": effect.path,
            "source": effect.source,
            "bytes": effect.bytes,
        })).collect::<Vec<_>>(),
        "networkEffects": report.network_effects().into_iter().map(|effect| json!({
            "method": effect.method,
            "url": effect.url,
            "finalUrl": effect.final_url,
            "status": effect.status,
            "requestBytes": effect.request_bytes,
            "responseBytes": effect.response_bytes,
            "redirects": effect.redirects,
        })).collect::<Vec<_>>(),
        "diagnosticCode": report.diagnostic_code(),
    })
}

pub(super) fn outcome_json(outcome: &SessionOutcome) -> Result<JsonValue, WasmError> {
    let mut value = execution_report_json(outcome.report());
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "completed".to_owned(),
            JsonValue::Bool(outcome.is_completed()),
        );
        object.insert(
            "waiting".to_owned(),
            JsonValue::Bool(matches!(outcome, SessionOutcome::InputRequired { .. })),
        );
        object.insert(
            "failed".to_owned(),
            JsonValue::Bool(matches!(outcome, SessionOutcome::Failed(_))),
        );
    }
    Ok(value)
}

pub(super) fn file_effect_kind(kind: teburu::teburu_vba::FileEffectKind) -> &'static str {
    match kind {
        teburu::teburu_vba::FileEffectKind::Write => "write",
        teburu::teburu_vba::FileEffectKind::CreateDir => "create_dir",
        teburu::teburu_vba::FileEffectKind::Remove => "remove",
        teburu::teburu_vba::FileEffectKind::Copy => "copy",
        teburu::teburu_vba::FileEffectKind::SetAttributes => "set_attributes",
        teburu::teburu_vba::FileEffectKind::Rename => "rename",
    }
}

pub(super) fn execution_event_json(event: &ExecutionEvent) -> JsonValue {
    match event {
        ExecutionEvent::Message {
            prompt,
            buttons,
            kind,
            title,
            response,
        } => json!({
            "type": "message",
            "prompt": prompt,
            "buttons": buttons,
            "kind": kind,
            "title": title,
            "response": response,
        }),
        ExecutionEvent::Prompt {
            prompt,
            title,
            default_value,
        } => json!({
            "type": "prompt",
            "prompt": prompt,
            "title": title,
            "defaultValue": default_value,
        }),
        ExecutionEvent::FormShown { form, spec } => json!({
            "type": "form_shown",
            "form": form,
            "spec": vba_form_spec_json(spec),
        }),
        ExecutionEvent::FormResult { form, cancelled } => json!({
            "type": "form_result",
            "form": form,
            "cancelled": cancelled,
        }),
        ExecutionEvent::File(effect) => json!({
            "type": "file",
            "effect": {
                "kind": file_effect_kind(effect.kind),
                "path": effect.path,
                "source": effect.source,
                "bytes": effect.bytes,
            },
        }),
        ExecutionEvent::Network(effect) => json!({
            "type": "network",
            "effect": {
                "method": effect.method,
                "url": effect.url,
                "finalUrl": effect.final_url,
                "status": effect.status,
                "requestBytes": effect.request_bytes,
                "responseBytes": effect.response_bytes,
                "redirects": effect.redirects,
            },
        }),
        ExecutionEvent::EnvironmentLookup { name, found } => json!({
            "type": "environment_lookup",
            "name": name,
            "found": found,
        }),
        ExecutionEvent::Clipboard { operation, bytes } => json!({
            "type": "clipboard",
            "operation": operation,
            "bytes": bytes,
        }),
        ExecutionEvent::FilePicker { selected } => json!({
            "type": "file_picker",
            "selected": selected,
        }),
        ExecutionEvent::HostObjectCreated { prog_id } => json!({
            "type": "host_object_created",
            "progId": prog_id,
        }),
        ExecutionEvent::HostControl {
            operation,
            milliseconds,
        } => json!({
            "type": "host_control",
            "operation": operation,
            "milliseconds": milliseconds,
        }),
        ExecutionEvent::PolicyDenied { code, detail } => json!({
            "type": "policy_denied",
            "code": code,
            "detail": detail,
        }),
    }
}
