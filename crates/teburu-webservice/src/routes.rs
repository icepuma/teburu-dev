use super::{
    AppError, InputValuesDocumentDto, RecalcRequest, Request, Response, RunRequest, State,
    ValidateRequest, ValidationMode, ValidationOptions, ValidationPolicy, Value, json, parse_json,
    parse_optional_json,
};

pub(super) fn parse_json_value(text: &str) -> Result<Value, AppError> {
    serde_json::from_str(text)
        .map_err(|error| AppError::internal(format!("invalid internal JSON: {error}")))
}

pub(super) fn session_summary(state: &State, id: &str) -> Result<Response, AppError> {
    let runtime = state
        .sessions
        .get(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    Ok(Response::json_text(200, runtime.summary_json()?))
}

pub(super) fn session_snapshot(state: &State, id: &str) -> Result<Response, AppError> {
    let runtime = state
        .sessions
        .get(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    Ok(Response::json_text(200, runtime.snapshot_json()?))
}

pub(super) fn delete_session(state: &mut State, id: &str) -> Result<Response, AppError> {
    if state.sessions.remove(id).is_none() {
        return Err(AppError::not_found(format!("unknown session {id:?}")));
    }
    Response::json(
        200,
        &json!({
            "schema": "teburu.webservice.session-deleted.v1",
            "schema_version": 1,
            "session_id": id,
            "deleted": true,
        }),
    )
}

pub(super) fn validate_session(
    request: &Request,
    state: &mut State,
    id: &str,
) -> Result<Response, AppError> {
    let payload: ValidateRequest = parse_optional_json(&request.body, "validate request")?;
    let mut options = ValidationOptions::default();
    if let Some(mode) = payload.mode.as_deref() {
        options = match mode {
            "full" => options.with_mode(ValidationMode::Full),
            "static_only" | "static" => options.with_mode(ValidationMode::StaticOnly),
            other => {
                return Err(AppError::bad_request(format!(
                    "unsupported validation mode {other:?}; expected \"full\" or \"static_only\""
                )));
            }
        };
    }
    if let Some(policy) = payload.policy.as_deref() {
        options = match policy {
            "strict" => options.with_policy(ValidationPolicy::Strict),
            "lenient" => options.with_policy(ValidationPolicy::Lenient),
            other => {
                return Err(AppError::bad_request(format!(
                    "unsupported validation policy {other:?}; expected \"strict\" or \"lenient\""
                )));
            }
        };
    }
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    let report = runtime.validate_with_json(options)?;
    Ok(Response::json_text(200, report))
}

pub(super) fn set_inputs(
    request: &Request,
    state: &mut State,
    id: &str,
) -> Result<Response, AppError> {
    let document = InputValuesDocumentDto::from_json_bytes(&request.body)?;
    let named = document.named_inputs()?;
    let cells = document.cell_inputs()?;
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    if !named.is_empty() {
        runtime.set_inputs(named)?;
    }
    if !cells.is_empty() {
        runtime.set_cell_inputs(cells)?;
    }
    Ok(Response::json_text(200, runtime.snapshot_json()?))
}

pub(super) fn recalc_session(
    request: &Request,
    state: &mut State,
    id: &str,
) -> Result<Response, AppError> {
    let payload: RecalcRequest = parse_optional_json(&request.body, "recalc request")?;
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    if payload.apply_defaults {
        runtime.apply_input_defaults()?;
    }
    let summary = runtime.recalculate()?;
    let snapshot = parse_json_value(&runtime.snapshot_json()?)?;
    Response::json(
        200,
        &json!({
            "schema": "teburu.webservice.recalc.v1",
            "schema_version": 1,
            "recalc": {
                "evaluated": summary.evaluated,
                "evaluated_this_pass": summary.evaluated_this_pass,
                "dirty_cells": summary.dirty_cells,
                "changed": summary.changed,
                "spill_count": summary.spill_count,
                "error_cells": summary.error_cells,
                "generation": summary.generation,
                "epoch": summary.epoch,
                "full": summary.full,
                "fresh": summary.fresh,
                "working_revision": summary.working_revision.get(),
            },
            "session": snapshot,
        }),
    )
}

pub(super) fn run_workflow(
    request: &Request,
    state: &mut State,
    id: &str,
) -> Result<Response, AppError> {
    let payload: RunRequest = parse_json(&request.body, "run request")?;
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    runtime.run_workflow(&payload.workflow)?;
    Ok(Response::json_text(200, runtime.snapshot_json()?))
}
