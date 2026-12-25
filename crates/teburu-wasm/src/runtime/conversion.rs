use super::{
    BTreeMap, CapabilityResult, InputResponseDto, InputValue, JsCast, JsValue, JsonValue, Map,
    MessageEvent, OutputValue, RunOutcome, SessionState, WasmError, capability_request_json,
    capability_result_from_json, diagnostics_json, input_request_json, input_value_from_json,
    js_value_to_string, json, message_event_json, output_value_json, parse_capability_result_pair,
};
use teburu::teburu_runtime::{
    CellLocation, ErrorAnalysis, ErrorCell, ErrorExplanation, ErrorKind, ErrorTarget,
    OutputErrorState,
};
use teburu::teburu_wire::runtime::{
    CellLocationDto, DiagnosticsDocumentDto, ErrorAnalysisDto, ErrorCellDto, ErrorExplanationDto,
    ErrorKindDto, ErrorRootCauseDto, ErrorTargetDto, OutputErrorStateDto,
};

pub(super) fn host_callback(
    host_js: &JsValue,
    key: &str,
) -> Result<Option<js_sys::Function>, WasmError> {
    if !host_js.is_object() {
        return Err(WasmError::invalid_argument(
            "hostProvider must be an object with optional onInput/onCapability callbacks",
        ));
    }
    let value = js_sys::Reflect::get(host_js, &JsValue::from_str(key))
        .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    let function = value.dyn_into::<js_sys::Function>().map_err(|_| {
        WasmError::invalid_argument(format!("hostProvider.{key} must be a function"))
    })?;
    Ok(Some(function))
}

pub(super) fn parse_named_inputs(json: &JsonValue) -> Result<Vec<(String, InputValue)>, WasmError> {
    let mut entries = Vec::new();
    match json {
        JsonValue::Object(map) => {
            for (name, value) in map {
                entries.push((name.clone(), input_value_from_json(value)?));
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let pair = item.as_array().ok_or_else(|| {
                    WasmError::invalid_argument("input entries must be [name, value] pairs")
                })?;
                if pair.len() != 2 {
                    return Err(WasmError::invalid_argument(
                        "input entries must be [name, value] pairs",
                    ));
                }
                let name = pair[0]
                    .as_str()
                    .ok_or_else(|| WasmError::invalid_argument("input name must be a string"))?;
                entries.push((name.to_owned(), input_value_from_json(&pair[1])?));
            }
        }
        _ => {
            return Err(WasmError::invalid_argument(
                "setInputs expects an object mapping input names to values or [name, value] pairs",
            ));
        }
    }
    Ok(entries)
}

pub(super) fn parse_capability_results(
    json: &JsonValue,
) -> Result<Vec<(String, CapabilityResult)>, WasmError> {
    let mut pairs = Vec::new();
    match json {
        JsonValue::Array(items) => {
            for item in items {
                pairs.push(parse_capability_result_pair(item)?);
            }
        }
        JsonValue::Object(map) => {
            for (id, result) in map {
                pairs.push((id.clone(), capability_result_from_json(result)?));
            }
        }
        _ => {
            return Err(WasmError::invalid_argument(
                "provideCapabilityResults expects an array or object of results",
            ));
        }
    }
    Ok(pairs)
}

pub(super) fn outputs_to_json(
    outputs: &BTreeMap<String, OutputValue>,
) -> Result<JsonValue, WasmError> {
    let mut map = Map::new();
    for (name, value) in outputs {
        map.insert(name.clone(), output_value_json(value)?);
    }
    Ok(JsonValue::Object(map))
}

pub(super) fn messages_to_json(messages: &[MessageEvent]) -> Result<JsonValue, WasmError> {
    let mut list = Vec::with_capacity(messages.len());
    for message in messages {
        list.push(message_event_json(message)?);
    }
    Ok(JsonValue::Array(list))
}

pub(super) fn outcome_to_json(outcome: &RunOutcome) -> Result<JsonValue, WasmError> {
    let mut pending_inputs = Vec::new();
    for request in &outcome.pending_inputs {
        pending_inputs.push(input_request_json(request)?);
    }
    let mut pending_capabilities = Vec::new();
    for request in &outcome.pending_capabilities {
        pending_capabilities.push(capability_request_json(request)?);
    }
    let mut messages = Vec::new();
    for message in &outcome.messages {
        messages.push(message_event_json(message)?);
    }
    Ok(json!({
        "state": outcome.state.as_str(),
        "pendingInputs": pending_inputs,
        "pendingCapabilities": pending_capabilities,
        "messages": messages,
        "workflowOutputs": outputs_to_json(&outcome.outputs)?,
        "diagnostics": diagnostics_json(&outcome.diagnostics)?,
        "waiting": outcome.is_waiting(),
        "completed": outcome.is_completed(),
        "failed": outcome.is_failed(),
    }))
}

fn error_kind_dto(kind: ErrorKind) -> ErrorKindDto {
    match kind {
        ErrorKind::Null => ErrorKindDto::Null,
        ErrorKind::DivisionByZero => ErrorKindDto::Div0,
        ErrorKind::Value => ErrorKindDto::Value,
        ErrorKind::Reference => ErrorKindDto::Ref,
        ErrorKind::Name => ErrorKindDto::Name,
        ErrorKind::Number => ErrorKindDto::Num,
        ErrorKind::NotAvailable => ErrorKindDto::Na,
        ErrorKind::Spill => ErrorKindDto::Spill,
        ErrorKind::Calculation => ErrorKindDto::Calc,
        ErrorKind::Connect => ErrorKindDto::Connect,
        ErrorKind::Blocked => ErrorKindDto::Blocked,
        ErrorKind::Field => ErrorKindDto::Field,
        ErrorKind::Unknown => ErrorKindDto::Unknown,
        ErrorKind::Busy => ErrorKindDto::Busy,
        ErrorKind::GettingData => ErrorKindDto::GettingData,
        ErrorKind::Python => ErrorKindDto::Python,
        ErrorKind::Cycle => ErrorKindDto::Cycle,
    }
}

fn cell_location_dto(location: &CellLocation) -> CellLocationDto {
    CellLocationDto {
        sheet_id: location.sheet_id.to_string(),
        sheet_name: location.sheet_name.clone(),
        cell: location.cell.to_a1(),
    }
}

fn error_cell_dto(cell: &ErrorCell) -> ErrorCellDto {
    ErrorCellDto {
        location: cell_location_dto(&cell.location),
        error: cell.error.as_str().to_owned(),
        kind: error_kind_dto(cell.kind),
        is_root_cause: cell.is_root_cause,
        in_cycle: cell.in_cycle,
        formula: cell.formula.clone(),
        propagated_from: cell.propagated_from.as_ref().map(cell_location_dto),
        root_causes: cell.root_causes.iter().map(cell_location_dto).collect(),
        affected_outputs: cell.affected_outputs.clone(),
        affected_cells: cell.affected_cells.iter().map(cell_location_dto).collect(),
    }
}

fn output_error_state_dto(state: &OutputErrorState) -> OutputErrorStateDto {
    OutputErrorStateDto {
        output: state.output.clone(),
        fresh: state.fresh,
        excel_error: state.excel_error.map(|error| error.as_str().to_owned()),
        error_cells: state.error_cells.iter().map(cell_location_dto).collect(),
        root_causes: state.root_causes.iter().map(cell_location_dto).collect(),
        conversion_error: state.conversion_error.clone(),
    }
}

/// Converts post-calc error analysis directly to its wire DTO without a
/// JSON string encode/re-parse round-trip.
pub(super) fn error_analysis_dto(analysis: &ErrorAnalysis) -> Result<ErrorAnalysisDto, WasmError> {
    let diagnostics = DiagnosticsDocumentDto::from_diagnostics(&analysis.diagnostics)
        .map_err(|error| WasmError::serialization(format!("encode diagnostics: {error}")))?
        .diagnostics;
    Ok(ErrorAnalysisDto {
        error_cells: analysis.error_cells.iter().map(error_cell_dto).collect(),
        output_errors: analysis
            .output_errors
            .iter()
            .map(output_error_state_dto)
            .collect(),
        output_states: analysis
            .output_states
            .iter()
            .map(output_error_state_dto)
            .collect(),
        cycle_cells: analysis.cycle_cells.iter().map(cell_location_dto).collect(),
        diagnostics,
    })
}

/// Converts an error explanation directly to its wire DTO without a JSON
/// string encode/re-parse round-trip.
pub(super) fn error_explanation_dto(explanation: &ErrorExplanation) -> ErrorExplanationDto {
    let target = match &explanation.target {
        ErrorTarget::Cell(location) => ErrorTargetDto::Cell {
            location: cell_location_dto(location),
        },
        ErrorTarget::Output(name) => ErrorTargetDto::Output { name: name.clone() },
    };
    ErrorExplanationDto {
        target,
        error: explanation.error.map(|error| error.as_str().to_owned()),
        kind: explanation.kind.map(error_kind_dto),
        is_root_cause: explanation.is_root_cause,
        in_cycle: explanation.in_cycle,
        root_causes: explanation
            .root_causes
            .iter()
            .map(|root| ErrorRootCauseDto {
                location: cell_location_dto(&root.location),
                error: root.error.as_str().to_owned(),
                kind: error_kind_dto(root.kind),
                formula: root.formula.clone(),
                in_cycle: root.in_cycle,
            })
            .collect(),
        precedent_path: explanation
            .precedent_path
            .iter()
            .map(cell_location_dto)
            .collect(),
        affected_outputs: explanation.affected_outputs.clone(),
        affected_cells: explanation
            .affected_cells
            .iter()
            .map(cell_location_dto)
            .collect(),
        notes: explanation.notes.clone(),
    }
}

/// Empty helper to keep `InputValueDto`/`OutputValue` imports meaningful.
pub(crate) fn _input_response_name(response: &InputResponseDto) -> &str {
    &response.id
}

/// Empty helper to keep session state enum referenced in docs/tests.
pub(crate) const fn _session_state_name(state: SessionState) -> &'static str {
    state.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use teburu::teburu_core::address::CellAddr;
    use teburu::teburu_core::ids::SheetId;
    use teburu::teburu_core::value::ExcelError;
    use teburu::teburu_runtime::ErrorRootCause;

    #[test]
    fn direct_error_dtos_match_wire_json_payloads() {
        let loc = CellLocation::new(
            SheetId::derive_str(&["wb1", "Sheet1"]),
            "Sheet1".to_owned(),
            CellAddr::parse_a1("C1").expect("C1"),
        );
        let analysis = ErrorAnalysis {
            error_cells: vec![ErrorCell {
                location: loc.clone(),
                error: ExcelError::Div0,
                kind: ErrorKind::DivisionByZero,
                is_root_cause: true,
                in_cycle: false,
                formula: Some("=1/0".to_owned()),
                propagated_from: None,
                root_causes: vec![loc.clone()],
                affected_outputs: vec!["broken".to_owned()],
                affected_cells: Vec::new(),
            }],
            output_errors: vec![OutputErrorState {
                output: "broken".to_owned(),
                fresh: true,
                excel_error: Some(ExcelError::Div0),
                error_cells: vec![loc.clone()],
                root_causes: vec![loc.clone()],
                conversion_error: None,
            }],
            output_states: vec![OutputErrorState {
                output: "broken".to_owned(),
                fresh: true,
                excel_error: Some(ExcelError::Div0),
                error_cells: vec![loc.clone()],
                root_causes: vec![loc.clone()],
                conversion_error: None,
            }],
            cycle_cells: Vec::new(),
            diagnostics: Vec::new(),
        };
        let encoded_analysis = teburu::teburu_wire::runtime::encode_error_analysis_json(&analysis)
            .expect("wire encode analysis");
        let wire_analysis_value: JsonValue =
            serde_json::from_str(&encoded_analysis).expect("parse wire analysis");
        let direct_analysis_value =
            serde_json::to_value(error_analysis_dto(&analysis).expect("direct dto"))
                .expect("serialize direct analysis");
        assert_eq!(direct_analysis_value, wire_analysis_value["payload"]);

        let explanation = ErrorExplanation {
            target: ErrorTarget::Output("broken".to_owned()),
            error: Some(ExcelError::Div0),
            kind: Some(ErrorKind::DivisionByZero),
            is_root_cause: false,
            in_cycle: false,
            root_causes: vec![ErrorRootCause {
                location: loc.clone(),
                error: ExcelError::Div0,
                kind: ErrorKind::DivisionByZero,
                formula: Some("=1/0".to_owned()),
                in_cycle: false,
            }],
            precedent_path: vec![loc],
            affected_outputs: vec!["broken".to_owned()],
            affected_cells: Vec::new(),
            notes: vec!["note".to_owned()],
        };
        let encoded_explanation =
            teburu::teburu_wire::runtime::encode_error_explanation_json(&explanation)
                .expect("wire encode explanation");
        let wire_explanation_value: JsonValue =
            serde_json::from_str(&encoded_explanation).expect("parse wire explanation");
        let direct_explanation_value = serde_json::to_value(error_explanation_dto(&explanation))
            .expect("serialize direct explanation");
        assert_eq!(direct_explanation_value, wire_explanation_value["payload"]);
    }
}
