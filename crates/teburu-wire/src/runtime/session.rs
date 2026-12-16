use super::{
    BTreeMap, CellInput, CellInputDto, DIAGNOSTICS_SCHEMA_ID, Diagnostic, DiagnosticDto,
    DiagnosticsDocumentDto, INPUTS_SCHEMA_ID, InputValue, InputValuesDocumentDto,
    RUNTIME_SCHEMA_VERSION, RuntimeWireError, RuntimeWireLimits, SessionExport, SessionExportDto,
    SessionSnapshotDto, SessionSummaryDto, ValidationReport, ValidationReportDto, WorkbookRuntime,
    check_dto_header, convert, diagnostic_from_dto, diagnostic_to_dto,
};

impl SessionExportDto {
    /// Converts a domain session export to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on non-finite/encoding failures.
    pub fn from_export(export: &SessionExport) -> Result<Self, RuntimeWireError> {
        convert::session_export_to_dto(export)
    }

    /// Converts this session export DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid values.
    pub fn to_export(&self) -> Result<SessionExport, RuntimeWireError> {
        convert::session_export_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl SessionSnapshotDto {
    /// Captures a reproducible session snapshot from a runtime.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when encoding values fails or fresh output
    /// conversion fails.
    pub fn capture(runtime: &WorkbookRuntime) -> Result<Self, RuntimeWireError> {
        convert::session_snapshot_capture(runtime)
    }
}

impl SessionSummaryDto {
    /// Captures a compact session summary from a runtime.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on encoding failure.
    pub fn capture(runtime: &WorkbookRuntime) -> Result<Self, RuntimeWireError> {
        convert::session_summary_capture(runtime)
    }
}

impl InputValuesDocumentDto {
    /// Creates an input-values document from named inputs and direct cell
    /// inputs.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when a value cannot be encoded.
    pub fn from_inputs(
        inputs: &BTreeMap<String, InputValue>,
        cells: &[CellInput],
    ) -> Result<Self, RuntimeWireError> {
        let inputs = inputs
            .iter()
            .map(|(name, value)| Ok((name.clone(), convert::input_value_to_dto(value)?)))
            .collect::<Result<BTreeMap<_, _>, RuntimeWireError>>()?;
        let cells = cells
            .iter()
            .map(|cell| {
                Ok(CellInputDto {
                    sheet: cell.sheet.clone(),
                    cell: cell.cell.to_a1(),
                    value: convert::input_value_to_dto(&cell.value)?,
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?;
        Ok(Self {
            schema: INPUTS_SCHEMA_ID.to_owned(),
            schema_version: RUNTIME_SCHEMA_VERSION,
            inputs,
            cells,
        })
    }

    /// Returns named inputs converted to domain values with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid values.
    pub fn named_inputs(&self) -> Result<BTreeMap<String, InputValue>, RuntimeWireError> {
        convert::input_values_document_to_named(self, &RuntimeWireLimits::DEFAULT)
    }

    /// Returns direct cell inputs converted to runtime `CellInput` values with
    /// default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid cells or values.
    pub fn cell_inputs(&self) -> Result<Vec<CellInput>, RuntimeWireError> {
        let cells = convert::input_values_document_to_cells(self, &RuntimeWireLimits::DEFAULT)?;
        Ok(cells
            .into_iter()
            .map(|(sheet, cell, value)| CellInput::new(sheet, cell, value))
            .collect())
    }
}

impl InputValuesDocumentDto {
    pub(super) fn validate_with_limits(
        &self,
        limits: &RuntimeWireLimits,
    ) -> Result<(), RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            INPUTS_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        convert::input_values_validate(self, limits)
    }
}

impl ValidationReportDto {
    /// Converts a validation report to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on encoding failures.
    pub fn from_report(report: &ValidationReport) -> Result<Self, RuntimeWireError> {
        convert::validation_report_to_dto(report)
    }

    /// Converts this validation report DTO to the domain type with default
    /// limits, rejecting inconsistent derived fields.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid diagnostics/analysis or
    /// inconsistent summary/ok/outputs_allowed/exit_code fields.
    pub fn to_report(&self) -> Result<ValidationReport, RuntimeWireError> {
        convert::validation_report_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl DiagnosticsDocumentDto {
    /// Creates a diagnostics document.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when a diagnostic cannot be encoded.
    pub fn from_diagnostics(diagnostics: &[Diagnostic]) -> Result<Self, RuntimeWireError> {
        let diagnostics = diagnostics
            .iter()
            .map(|diagnostic| {
                diagnostic_to_dto(diagnostic).map_err(|error| {
                    RuntimeWireError::invalid(
                        "diagnostic",
                        format!("failed to encode diagnostic: {error}"),
                    )
                })
            })
            .collect::<Result<Vec<DiagnosticDto>, RuntimeWireError>>()?;
        Ok(Self {
            schema: DIAGNOSTICS_SCHEMA_ID.to_owned(),
            schema_version: RUNTIME_SCHEMA_VERSION,
            diagnostics,
        })
    }

    /// Converts this diagnostics document to domain diagnostics.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid diagnostic fields.
    pub fn to_diagnostics(&self) -> Result<Vec<Diagnostic>, RuntimeWireError> {
        self.diagnostics
            .iter()
            .map(|dto| {
                diagnostic_from_dto(dto).map_err(|error| {
                    RuntimeWireError::invalid("diagnostic", format!("invalid diagnostic: {error}"))
                })
            })
            .collect()
    }
}
