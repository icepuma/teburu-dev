use super::{
    BTreeMap, CellAddr, DirectCellInputDto, InputValue, InputValueDto, InputValuesDocumentDto,
    OutputValue, OutputValueDto, RequestId, RuntimeWireError, RuntimeWireLimits,
    SESSION_EXPORT_SCHEMA_ID, SESSION_SNAPSHOT_SCHEMA_ID, SESSION_SUMMARY_SCHEMA_ID, SessionExport,
    SessionExportDto, SessionSnapshotDto, SessionState, SessionStateDto, SessionSummaryDto,
    Severity, SheetId, WorkbookRuntime, capability_request_from_dto, capability_request_to_dto,
    diagnostics_from_dto, diagnostics_to_dto, error_analysis_from_dto, error_analysis_to_dto,
    input_request_from_dto, input_request_to_dto, input_value_from_dto, input_value_to_dto,
    message_event_from_dto, message_event_to_dto, output_value_from_dto, output_value_to_dto,
    parse_canonical_cell,
};

fn state_to_dto(state: SessionState) -> SessionStateDto {
    match state {
        SessionState::Ready => SessionStateDto::Ready,
        SessionState::InputRequired => SessionStateDto::InputRequired,
        SessionState::CapabilityRequired => SessionStateDto::CapabilityRequired,
        SessionState::Completed => SessionStateDto::Completed,
        SessionState::Failed => SessionStateDto::Failed,
    }
}

fn state_from_dto(state: SessionStateDto) -> SessionState {
    match state {
        SessionStateDto::Ready => SessionState::Ready,
        SessionStateDto::InputRequired => SessionState::InputRequired,
        SessionStateDto::CapabilityRequired => SessionState::CapabilityRequired,
        SessionStateDto::Completed => SessionState::Completed,
        SessionStateDto::Failed => SessionState::Failed,
    }
}

fn input_map_to_dto(
    inputs: &BTreeMap<String, InputValue>,
) -> Result<BTreeMap<String, InputValueDto>, RuntimeWireError> {
    inputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), input_value_to_dto(value)?)))
        .collect()
}

fn input_map_from_dto(
    inputs: &BTreeMap<String, InputValueDto>,
    limits: &RuntimeWireLimits,
) -> Result<BTreeMap<String, InputValue>, RuntimeWireError> {
    inputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), input_value_from_dto(value, limits)?)))
        .collect()
}

fn output_map_to_dto(
    outputs: &BTreeMap<String, OutputValue>,
) -> Result<BTreeMap<String, OutputValueDto>, RuntimeWireError> {
    outputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), output_value_to_dto(value)?)))
        .collect()
}

fn output_map_from_dto(
    outputs: &BTreeMap<String, OutputValueDto>,
) -> Result<BTreeMap<String, OutputValue>, RuntimeWireError> {
    outputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), output_value_from_dto(value)?)))
        .collect()
}

/// Converts a session export to its wire DTO.
pub(crate) fn session_export_to_dto(
    export: &SessionExport,
) -> Result<SessionExportDto, RuntimeWireError> {
    Ok(SessionExportDto {
        schema: SESSION_EXPORT_SCHEMA_ID.to_owned(),
        schema_version: super::super::RUNTIME_SCHEMA_VERSION,
        state: state_to_dto(export.state),
        inputs: input_map_to_dto(&export.inputs)?,
        outputs: output_map_to_dto(&export.outputs)?,
        pending_inputs: export
            .pending_inputs
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        pending_capabilities: export
            .pending_capabilities
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        messages: export.messages.iter().map(message_event_to_dto).collect(),
        workflow_outputs: output_map_to_dto(&export.workflow_outputs)?,
        diagnostics: diagnostics_to_dto(&export.diagnostics)?,
        base_revision: export.base_revision.get(),
        working_revision: export.working_revision.get(),
        dirty: export.dirty,
    })
}

/// Converts a session export DTO to the domain type.
pub(crate) fn session_export_from_dto(
    dto: &SessionExportDto,
    limits: &RuntimeWireLimits,
) -> Result<SessionExport, RuntimeWireError> {
    Ok(SessionExport {
        state: state_from_dto(dto.state),
        inputs: input_map_from_dto(&dto.inputs, limits)?,
        outputs: output_map_from_dto(&dto.outputs)?,
        pending_inputs: dto
            .pending_inputs
            .iter()
            .map(|id| req_id(id, "session export pending input id"))
            .collect::<Result<Vec<_>, _>>()?,
        pending_capabilities: dto
            .pending_capabilities
            .iter()
            .map(|id| req_id(id, "session export pending capability id"))
            .collect::<Result<Vec<_>, _>>()?,
        messages: dto.messages.iter().map(message_event_from_dto).collect(),
        workflow_outputs: output_map_from_dto(&dto.workflow_outputs)?,
        diagnostics: diagnostics_from_dto(&dto.diagnostics)?,
        base_revision: teburu_core::ids::Revision::new(dto.base_revision),
        working_revision: teburu_core::ids::Revision::new(dto.working_revision),
        dirty: dto.dirty,
    })
}

fn req_id(text: &str, context: &'static str) -> Result<RequestId, RuntimeWireError> {
    if text.trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            context,
            "request id cannot be empty",
        ));
    }
    Ok(RequestId::new(text))
}

/// Captures a reproducible session snapshot DTO from a runtime.
pub(crate) fn session_snapshot_capture(
    runtime: &WorkbookRuntime,
) -> Result<SessionSnapshotDto, RuntimeWireError> {
    let outputs = if runtime.is_dirty() {
        None
    } else {
        let outputs = runtime.read_outputs().map_err(|error| {
            RuntimeWireError::invalid("session snapshot outputs", error.to_string())
        })?;
        Some(output_map_to_dto(&outputs)?)
    };
    let direct_inputs = runtime
        .direct_inputs()
        .iter()
        .map(|((sheet_id, cell), value)| {
            Ok(DirectCellInputDto {
                sheet_id: sheet_id.to_string().to_owned(),
                cell: cell.to_a1(),
                value: input_value_to_dto(value)?,
            })
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let error_analysis = runtime
        .error_analysis()
        .map(error_analysis_to_dto)
        .transpose()?;
    Ok(SessionSnapshotDto {
        schema: SESSION_SNAPSHOT_SCHEMA_ID.to_owned(),
        schema_version: super::super::RUNTIME_SCHEMA_VERSION,
        state: state_to_dto(runtime.session_state()),
        base_revision: runtime.base_revision().get(),
        working_revision: runtime.revision().get(),
        recalc_generation: runtime.recalc_generation(),
        dirty: runtime.is_dirty(),
        inputs: input_map_to_dto(runtime.current_inputs())?,
        direct_inputs,
        outputs,
        pending_inputs: runtime
            .pending_inputs()
            .iter()
            .map(input_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending_capabilities: runtime
            .pending_capabilities()
            .iter()
            .map(capability_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        messages: runtime
            .messages()
            .iter()
            .map(message_event_to_dto)
            .collect(),
        workflow_outputs: output_map_to_dto(runtime.workflow_outputs())?,
        diagnostics: diagnostics_to_dto(runtime.session_diagnostics())?,
        error_analysis,
    })
}

/// Validates a decoded session snapshot DTO (field shapes and conversions).
pub(crate) fn session_snapshot_validate(
    dto: &SessionSnapshotDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = input_map_from_dto(&dto.inputs, limits)?;
    for direct in &dto.direct_inputs {
        let _ = SheetId::parse(&direct.sheet_id).map_err(|error| {
            RuntimeWireError::invalid("session snapshot direct input sheet_id", error.to_string())
        })?;
        let _ = parse_canonical_cell("session snapshot direct input cell", &direct.cell)?;
        let _ = input_value_from_dto(&direct.value, limits)?;
    }
    if let Some(outputs) = &dto.outputs {
        let _ = output_map_from_dto(outputs)?;
    }
    for request in &dto.pending_inputs {
        let _ = input_request_from_dto(request, limits)?;
    }
    for request in &dto.pending_capabilities {
        let _ = capability_request_from_dto(request, limits)?;
    }
    for message in &dto.messages {
        let _ = message_event_from_dto(message);
    }
    let _ = output_map_from_dto(&dto.workflow_outputs)?;
    let _ = diagnostics_from_dto(&dto.diagnostics)?;
    if let Some(analysis) = &dto.error_analysis {
        let _ = error_analysis_from_dto(analysis)?;
    }
    Ok(())
}

/// Captures a compact session summary DTO from a runtime.
pub(crate) fn session_summary_capture(
    runtime: &WorkbookRuntime,
) -> Result<SessionSummaryDto, RuntimeWireError> {
    let diagnostics = runtime.session_diagnostics();
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    let warnings = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Warning)
        .count();
    let outputs = if runtime.is_dirty() {
        0
    } else {
        runtime
            .manifest()
            .outputs
            .iter()
            .filter(|output| runtime.read_output(&output.name).is_ok())
            .count()
    };
    Ok(SessionSummaryDto {
        schema: SESSION_SUMMARY_SCHEMA_ID.to_owned(),
        schema_version: super::super::RUNTIME_SCHEMA_VERSION,
        state: state_to_dto(runtime.session_state()),
        base_revision: runtime.base_revision().get(),
        working_revision: runtime.revision().get(),
        recalc_generation: runtime.recalc_generation(),
        dirty: runtime.is_dirty(),
        input_count: runtime.current_inputs().len() as u64,
        output_count: outputs as u64,
        pending_input_count: runtime.pending_inputs().len() as u64,
        pending_capability_count: runtime.pending_capabilities().len() as u64,
        message_count: runtime.messages().len() as u64,
        workflow_output_count: runtime.workflow_outputs().len() as u64,
        diagnostic_count: diagnostics.len() as u64,
        error_count: errors as u64,
        warning_count: warnings as u64,
    })
}

/// Validates a decoded session summary DTO.
pub(crate) fn session_summary_validate(dto: &SessionSummaryDto) -> Result<(), RuntimeWireError> {
    if dto.state.is_waiting() && dto.pending_input_count == 0 && dto.pending_capability_count == 0 {
        return Err(RuntimeWireError::invalid(
            "session summary",
            "waiting state requires at least one pending request",
        ));
    }
    if dto.error_count > dto.diagnostic_count {
        return Err(RuntimeWireError::invalid(
            "session summary",
            "error_count cannot exceed diagnostic_count",
        ));
    }
    if dto.warning_count > dto.diagnostic_count {
        return Err(RuntimeWireError::invalid(
            "session summary",
            "warning_count cannot exceed diagnostic_count",
        ));
    }
    Ok(())
}

/// Validates an input-values document DTO and converts its values.
pub(crate) fn input_values_validate(
    dto: &InputValuesDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = input_map_from_dto(&dto.inputs, limits)?;
    for cell in &dto.cells {
        let _ = parse_canonical_cell("input values.cell", &cell.cell)?;
        if cell.sheet.trim().is_empty() {
            return Err(RuntimeWireError::invalid(
                "input values.cell",
                "sheet name cannot be empty",
            ));
        }
        let _ = input_value_from_dto(&cell.value, limits)?;
    }
    Ok(())
}

/// Converts an input-values document's named inputs to domain values.
pub(crate) fn input_values_document_to_named(
    dto: &InputValuesDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<BTreeMap<String, InputValue>, RuntimeWireError> {
    input_map_from_dto(&dto.inputs, limits)
}

/// Converts an input-values document's direct cell inputs to
/// `(sheet, cell, value)` triples.
pub(crate) fn input_values_document_to_cells(
    dto: &InputValuesDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<Vec<(String, CellAddr, InputValue)>, RuntimeWireError> {
    dto.cells
        .iter()
        .map(|cell| {
            Ok((
                cell.sheet.clone(),
                parse_canonical_cell("input values.cell", &cell.cell)?,
                input_value_from_dto(&cell.value, limits)?,
            ))
        })
        .collect()
}
