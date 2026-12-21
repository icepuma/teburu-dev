use super::{
    CellLocation, CellLocationDto, ErrorAnalysis, ErrorAnalysisDto, ErrorCell, ErrorCellDto,
    ErrorExplanation, ErrorExplanationDto, ErrorKind, ErrorKindDto, ErrorRootCause,
    ErrorRootCauseDto, ErrorTarget, ErrorTargetDto, ExcelError, OutputErrorState,
    OutputErrorStateDto, RuntimeWireError, RuntimeWireLimits, SheetId, VALIDATION_SCHEMA_ID,
    ValidationMode, ValidationModeDto, ValidationPolicy, ValidationPolicyDto, ValidationReport,
    ValidationReportDto, ValidationSummary, ValidationSummaryDto, capability_request_from_dto,
    capability_request_to_dto, diagnostics_from_dto, diagnostics_to_dto, input_request_from_dto,
    input_request_to_dto, parse_canonical_cell,
};

fn error_kind_to_dto(kind: ErrorKind) -> ErrorKindDto {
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

fn error_kind_from_dto(kind: ErrorKindDto) -> ErrorKind {
    match kind {
        ErrorKindDto::Null => ErrorKind::Null,
        ErrorKindDto::Div0 => ErrorKind::DivisionByZero,
        ErrorKindDto::Value => ErrorKind::Value,
        ErrorKindDto::Ref => ErrorKind::Reference,
        ErrorKindDto::Name => ErrorKind::Name,
        ErrorKindDto::Num => ErrorKind::Number,
        ErrorKindDto::Na => ErrorKind::NotAvailable,
        ErrorKindDto::Spill => ErrorKind::Spill,
        ErrorKindDto::Calc => ErrorKind::Calculation,
        ErrorKindDto::Connect => ErrorKind::Connect,
        ErrorKindDto::Blocked => ErrorKind::Blocked,
        ErrorKindDto::Field => ErrorKind::Field,
        ErrorKindDto::Unknown => ErrorKind::Unknown,
        ErrorKindDto::Busy => ErrorKind::Busy,
        ErrorKindDto::GettingData => ErrorKind::GettingData,
        ErrorKindDto::Python => ErrorKind::Python,
        ErrorKindDto::Cycle => ErrorKind::Cycle,
    }
}

fn cell_location_to_dto(location: &CellLocation) -> CellLocationDto {
    CellLocationDto {
        sheet_id: location.sheet_id.to_string().to_owned(),
        sheet_name: location.sheet_name.clone(),
        cell: location.cell.to_a1(),
    }
}

fn cell_location_from_dto(dto: &CellLocationDto) -> Result<CellLocation, RuntimeWireError> {
    let sheet_id = SheetId::parse(&dto.sheet_id)
        .map_err(|error| RuntimeWireError::invalid("cell location.sheet_id", error.to_string()))?;
    Ok(CellLocation::new(
        sheet_id,
        dto.sheet_name.clone(),
        parse_canonical_cell("cell location.cell", &dto.cell)?,
    ))
}

fn cell_locations_to_dto(locations: &[CellLocation]) -> Vec<CellLocationDto> {
    locations.iter().map(cell_location_to_dto).collect()
}

fn cell_locations_from_dto(
    locations: &[CellLocationDto],
) -> Result<Vec<CellLocation>, RuntimeWireError> {
    locations.iter().map(cell_location_from_dto).collect()
}

fn excel_error_from_dto(context: &'static str, text: &str) -> Result<ExcelError, RuntimeWireError> {
    ExcelError::parse(text).map_err(|error| RuntimeWireError::invalid(context, error.to_string()))
}

/// Converts an error cell to its wire DTO.
pub(crate) fn error_cell_to_dto(cell: &ErrorCell) -> ErrorCellDto {
    ErrorCellDto {
        location: cell_location_to_dto(&cell.location),
        error: cell.error.as_str().to_owned(),
        kind: error_kind_to_dto(cell.kind),
        is_root_cause: cell.is_root_cause,
        in_cycle: cell.in_cycle,
        formula: cell.formula.clone(),
        propagated_from: cell.propagated_from.as_ref().map(cell_location_to_dto),
        root_causes: cell_locations_to_dto(&cell.root_causes),
        affected_outputs: cell.affected_outputs.clone(),
        affected_cells: cell_locations_to_dto(&cell.affected_cells),
    }
}

/// Converts an error cell DTO to the domain type.
pub(crate) fn error_cell_from_dto(dto: &ErrorCellDto) -> Result<ErrorCell, RuntimeWireError> {
    Ok(ErrorCell {
        location: cell_location_from_dto(&dto.location)?,
        error: excel_error_from_dto("error cell.error", &dto.error)?,
        kind: error_kind_from_dto(dto.kind),
        is_root_cause: dto.is_root_cause,
        in_cycle: dto.in_cycle,
        formula: dto.formula.clone(),
        propagated_from: dto
            .propagated_from
            .as_ref()
            .map(cell_location_from_dto)
            .transpose()?,
        root_causes: cell_locations_from_dto(&dto.root_causes)?,
        affected_outputs: dto.affected_outputs.clone(),
        affected_cells: cell_locations_from_dto(&dto.affected_cells)?,
    })
}

/// Converts an output error state to its wire DTO.
pub(crate) fn output_error_state_to_dto(state: &OutputErrorState) -> OutputErrorStateDto {
    OutputErrorStateDto {
        output: state.output.clone(),
        fresh: state.fresh,
        excel_error: state.excel_error.map(|error| error.as_str().to_owned()),
        error_cells: cell_locations_to_dto(&state.error_cells),
        root_causes: cell_locations_to_dto(&state.root_causes),
        conversion_error: state.conversion_error.clone(),
    }
}

/// Converts an output error state DTO to the domain type.
pub(crate) fn output_error_state_from_dto(
    dto: &OutputErrorStateDto,
) -> Result<OutputErrorState, RuntimeWireError> {
    Ok(OutputErrorState {
        output: dto.output.clone(),
        fresh: dto.fresh,
        excel_error: dto
            .excel_error
            .as_deref()
            .map(|text| excel_error_from_dto("output error state.excel_error", text))
            .transpose()?,
        error_cells: cell_locations_from_dto(&dto.error_cells)?,
        root_causes: cell_locations_from_dto(&dto.root_causes)?,
        conversion_error: dto.conversion_error.clone(),
    })
}

/// Converts post-calc error analysis to its wire DTO.
pub(crate) fn error_analysis_to_dto(
    analysis: &ErrorAnalysis,
) -> Result<ErrorAnalysisDto, RuntimeWireError> {
    Ok(ErrorAnalysisDto {
        error_cells: analysis.error_cells.iter().map(error_cell_to_dto).collect(),
        output_errors: analysis
            .output_errors
            .iter()
            .map(output_error_state_to_dto)
            .collect(),
        output_states: analysis
            .output_states
            .iter()
            .map(output_error_state_to_dto)
            .collect(),
        cycle_cells: cell_locations_to_dto(&analysis.cycle_cells),
        diagnostics: diagnostics_to_dto(&analysis.diagnostics)?,
    })
}

/// Converts an error analysis DTO to the domain type.
pub(crate) fn error_analysis_from_dto(
    dto: &ErrorAnalysisDto,
) -> Result<ErrorAnalysis, RuntimeWireError> {
    Ok(ErrorAnalysis {
        error_cells: dto
            .error_cells
            .iter()
            .map(error_cell_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        output_errors: dto
            .output_errors
            .iter()
            .map(output_error_state_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        output_states: dto
            .output_states
            .iter()
            .map(output_error_state_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        cycle_cells: cell_locations_from_dto(&dto.cycle_cells)?,
        diagnostics: diagnostics_from_dto(&dto.diagnostics)?,
    })
}

/// Converts an error explanation to its wire DTO.
pub(crate) fn error_explanation_to_dto(
    explanation: &ErrorExplanation,
) -> Result<ErrorExplanationDto, RuntimeWireError> {
    let target = match &explanation.target {
        ErrorTarget::Cell(location) => ErrorTargetDto::Cell {
            location: cell_location_to_dto(location),
        },
        ErrorTarget::Output(name) => ErrorTargetDto::Output { name: name.clone() },
    };
    Ok(ErrorExplanationDto {
        target,
        error: explanation.error.map(|error| error.as_str().to_owned()),
        kind: explanation.kind.map(error_kind_to_dto),
        is_root_cause: explanation.is_root_cause,
        in_cycle: explanation.in_cycle,
        root_causes: explanation
            .root_causes
            .iter()
            .map(|root| ErrorRootCauseDto {
                location: cell_location_to_dto(&root.location),
                error: root.error.as_str().to_owned(),
                kind: error_kind_to_dto(root.kind),
                formula: root.formula.clone(),
                in_cycle: root.in_cycle,
            })
            .collect(),
        precedent_path: cell_locations_to_dto(&explanation.precedent_path),
        affected_outputs: explanation.affected_outputs.clone(),
        affected_cells: cell_locations_to_dto(&explanation.affected_cells),
        notes: explanation.notes.clone(),
    })
}

/// Converts an error explanation DTO to the domain type.
pub(crate) fn error_explanation_from_dto(
    dto: &ErrorExplanationDto,
) -> Result<ErrorExplanation, RuntimeWireError> {
    let target = match &dto.target {
        ErrorTargetDto::Cell { location } => ErrorTarget::Cell(cell_location_from_dto(location)?),
        ErrorTargetDto::Output { name } => ErrorTarget::Output(name.clone()),
    };
    Ok(ErrorExplanation {
        target,
        error: dto
            .error
            .as_deref()
            .map(|text| excel_error_from_dto("error explanation.error", text))
            .transpose()?,
        kind: dto.kind.map(error_kind_from_dto),
        is_root_cause: dto.is_root_cause,
        in_cycle: dto.in_cycle,
        root_causes: dto
            .root_causes
            .iter()
            .map(|root| {
                Ok(ErrorRootCause {
                    location: cell_location_from_dto(&root.location)?,
                    error: excel_error_from_dto("error explanation.root_cause.error", &root.error)?,
                    kind: error_kind_from_dto(root.kind),
                    formula: root.formula.clone(),
                    in_cycle: root.in_cycle,
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?,
        precedent_path: cell_locations_from_dto(&dto.precedent_path)?,
        affected_outputs: dto.affected_outputs.clone(),
        affected_cells: cell_locations_from_dto(&dto.affected_cells)?,
        notes: dto.notes.clone(),
    })
}

fn validation_mode_to_dto(mode: ValidationMode) -> ValidationModeDto {
    match mode {
        ValidationMode::StaticOnly => ValidationModeDto::StaticOnly,
        ValidationMode::Full => ValidationModeDto::Full,
    }
}

fn validation_mode_from_dto(mode: ValidationModeDto) -> ValidationMode {
    match mode {
        ValidationModeDto::StaticOnly => ValidationMode::StaticOnly,
        ValidationModeDto::Full => ValidationMode::Full,
    }
}

fn validation_policy_to_dto(policy: ValidationPolicy) -> ValidationPolicyDto {
    match policy {
        ValidationPolicy::Strict => ValidationPolicyDto::Strict,
        ValidationPolicy::Lenient => ValidationPolicyDto::Lenient,
    }
}

fn validation_policy_from_dto(policy: ValidationPolicyDto) -> ValidationPolicy {
    match policy {
        ValidationPolicyDto::Strict => ValidationPolicy::Strict,
        ValidationPolicyDto::Lenient => ValidationPolicy::Lenient,
    }
}

fn summary_to_dto(summary: ValidationSummary) -> ValidationSummaryDto {
    ValidationSummaryDto {
        errors: summary.errors as u64,
        warnings: summary.warnings as u64,
        infos: summary.infos as u64,
        error_cells: summary.error_cells as u64,
        root_cause_cells: summary.root_cause_cells as u64,
        output_errors: summary.output_errors as u64,
    }
}

fn summary_from_dto(dto: &ValidationSummaryDto) -> ValidationSummary {
    ValidationSummary {
        errors: usize::try_from(dto.errors).unwrap_or(usize::MAX),
        warnings: usize::try_from(dto.warnings).unwrap_or(usize::MAX),
        infos: usize::try_from(dto.infos).unwrap_or(usize::MAX),
        error_cells: usize::try_from(dto.error_cells).unwrap_or(usize::MAX),
        root_cause_cells: usize::try_from(dto.root_cause_cells).unwrap_or(usize::MAX),
        output_errors: usize::try_from(dto.output_errors).unwrap_or(usize::MAX),
    }
}

/// Converts a validation report to its wire DTO.
pub(crate) fn validation_report_to_dto(
    report: &ValidationReport,
) -> Result<ValidationReportDto, RuntimeWireError> {
    Ok(ValidationReportDto {
        schema: VALIDATION_SCHEMA_ID.to_owned(),
        schema_version: super::super::RUNTIME_SCHEMA_VERSION,
        mode: validation_mode_to_dto(report.mode),
        policy: validation_policy_to_dto(report.policy),
        ok: report.ok,
        outputs_allowed: report.outputs_allowed,
        exit_code: report.exit_code,
        diagnostics: diagnostics_to_dto(&report.diagnostics)?,
        summary: summary_to_dto(report.summary),
        error_analysis: report
            .error_analysis
            .as_ref()
            .map(error_analysis_to_dto)
            .transpose()?,
        pending_inputs: report
            .pending_inputs
            .iter()
            .map(input_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending_capabilities: report
            .pending_capabilities
            .iter()
            .map(capability_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a validation report DTO to the domain type, rejecting
/// inconsistent derived fields (ok/outputs_allowed/exit_code/summary).
pub(crate) fn validation_report_from_dto(
    dto: &ValidationReportDto,
    limits: &RuntimeWireLimits,
) -> Result<ValidationReport, RuntimeWireError> {
    let diagnostics = diagnostics_from_dto(&dto.diagnostics)?;
    let analysis = dto
        .error_analysis
        .as_ref()
        .map(error_analysis_from_dto)
        .transpose()?;
    let pending_inputs = dto
        .pending_inputs
        .iter()
        .map(|request| input_request_from_dto(request, limits))
        .collect::<Result<Vec<_>, _>>()?;
    let pending_capabilities = dto
        .pending_capabilities
        .iter()
        .map(|request| capability_request_from_dto(request, limits))
        .collect::<Result<Vec<_>, _>>()?;
    let report = ValidationReport::build(
        validation_mode_from_dto(dto.mode),
        validation_policy_from_dto(dto.policy),
        diagnostics,
        analysis,
        pending_inputs,
        pending_capabilities,
    );
    if report.ok != dto.ok
        || report.outputs_allowed != dto.outputs_allowed
        || report.exit_code != dto.exit_code
        || report.summary != summary_from_dto(&dto.summary)
    {
        return Err(RuntimeWireError::invalid(
            "validation report",
            "declared ok/outputs_allowed/exit_code/summary do not match diagnostics and error analysis",
        ));
    }
    Ok(report)
}
