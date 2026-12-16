use super::{
    BundleError, CellAddr, Diagnostic, DiagnosticCategory, DiagnosticDto, DiagnosticLocation,
    DiagnosticLocationDto, Limits, LimitsDto, Severity, parse_canonical_addr,
    parse_canonical_range,
};

fn severity_to_wire(severity: Severity) -> &'static str {
    severity.as_str()
}

fn severity_from_wire(text: &str) -> Result<Severity, BundleError> {
    match text {
        "error" => Ok(Severity::Error),
        "warning" => Ok(Severity::Warning),
        "info" => Ok(Severity::Info),
        other => Err(BundleError::invalid_field(
            "diagnostic",
            "severity",
            format!("unknown severity {other:?}"),
        )),
    }
}

fn category_from_wire(text: &str) -> Result<DiagnosticCategory, BundleError> {
    match text {
        "binding" => Ok(DiagnosticCategory::Binding),
        "formula" => Ok(DiagnosticCategory::Formula),
        "graph" => Ok(DiagnosticCategory::Graph),
        "calculation" => Ok(DiagnosticCategory::Calculation),
        "runtime" => Ok(DiagnosticCategory::Runtime),
        "capability" => Ok(DiagnosticCategory::Capability),
        "vba" => Ok(DiagnosticCategory::Vba),
        "limit" => Ok(DiagnosticCategory::Limit),
        "io" => Ok(DiagnosticCategory::Io),
        "format" => Ok(DiagnosticCategory::Format),
        "validation" => Ok(DiagnosticCategory::Validation),
        "configuration" => Ok(DiagnosticCategory::Configuration),
        "other" => Ok(DiagnosticCategory::Other),
        other => Err(BundleError::invalid_field(
            "diagnostic",
            "category",
            format!("unknown category {other:?}"),
        )),
    }
}

fn location_to_dto(location: &DiagnosticLocation) -> Result<DiagnosticLocationDto, BundleError> {
    match location {
        DiagnosticLocation::Part { part, offset } => Ok(DiagnosticLocationDto::Part {
            part: part.clone(),
            offset: *offset,
        }),
        DiagnosticLocation::Sheet { sheet } => Ok(DiagnosticLocationDto::Sheet {
            sheet: sheet.clone(),
        }),
        DiagnosticLocation::Cell { sheet, cell } => Ok(DiagnosticLocationDto::Cell {
            sheet: sheet.clone(),
            cell: cell.to_a1(),
        }),
        DiagnosticLocation::Range { sheet, range } => Ok(DiagnosticLocationDto::Range {
            sheet: sheet.clone(),
            range: range.to_string(),
        }),
        DiagnosticLocation::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => Ok(DiagnosticLocationDto::FormulaSpan {
            sheet: sheet.clone(),
            cell: cell.map(CellAddr::to_a1),
            start: *start,
            end: *end,
        }),
        DiagnosticLocation::Input { name } => {
            Ok(DiagnosticLocationDto::Input { name: name.clone() })
        }
        DiagnosticLocation::Capability { name } => {
            Ok(DiagnosticLocationDto::Capability { name: name.clone() })
        }
        DiagnosticLocation::Vba {
            module,
            procedure,
            line,
        } => Ok(DiagnosticLocationDto::Vba {
            module: module.clone(),
            procedure: procedure.clone(),
            line: *line,
        }),
    }
}

fn location_from_dto(location: &DiagnosticLocationDto) -> Result<DiagnosticLocation, BundleError> {
    match location {
        DiagnosticLocationDto::Part { part, offset } => Ok(DiagnosticLocation::Part {
            part: part.clone(),
            offset: *offset,
        }),
        DiagnosticLocationDto::Sheet { sheet } => Ok(DiagnosticLocation::Sheet {
            sheet: sheet.clone(),
        }),
        DiagnosticLocationDto::Cell { sheet, cell } => Ok(DiagnosticLocation::Cell {
            sheet: sheet.clone(),
            cell: parse_canonical_addr(cell, "diagnostic.location", "cell")?,
        }),
        DiagnosticLocationDto::Range { sheet, range } => Ok(DiagnosticLocation::Range {
            sheet: sheet.clone(),
            range: parse_canonical_range(range, "diagnostic.location", "range")?,
        }),
        DiagnosticLocationDto::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => Ok(DiagnosticLocation::FormulaSpan {
            sheet: sheet.clone(),
            cell: cell
                .as_deref()
                .map(|text| parse_canonical_addr(text, "diagnostic.location", "cell"))
                .transpose()?,
            start: *start,
            end: *end,
        }),
        DiagnosticLocationDto::Input { name } => {
            Ok(DiagnosticLocation::Input { name: name.clone() })
        }
        DiagnosticLocationDto::Capability { name } => {
            Ok(DiagnosticLocation::Capability { name: name.clone() })
        }
        DiagnosticLocationDto::Vba {
            module,
            procedure,
            line,
        } => Ok(DiagnosticLocation::Vba {
            module: module.clone(),
            procedure: procedure.clone(),
            line: *line,
        }),
    }
}

/// Converts a core diagnostic into its wire DTO.
pub(crate) fn diagnostic_to_dto(diagnostic: &Diagnostic) -> Result<DiagnosticDto, BundleError> {
    let related = diagnostic
        .related
        .iter()
        .map(location_to_dto)
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok(DiagnosticDto {
        code: diagnostic.code.clone(),
        severity: severity_to_wire(diagnostic.severity).to_owned(),
        category: diagnostic.category.as_str().to_owned(),
        message: diagnostic.message.clone(),
        primary: location_to_dto(&diagnostic.primary)?,
        related,
        notes: diagnostic.notes.clone(),
    })
}

/// Converts a diagnostic DTO into a core diagnostic.
pub(crate) fn diagnostic_from_dto(dto: &DiagnosticDto) -> Result<Diagnostic, BundleError> {
    let severity = severity_from_wire(&dto.severity)?;
    let category = category_from_wire(&dto.category)?;
    let primary = location_from_dto(&dto.primary)?;
    let related = dto
        .related
        .iter()
        .map(location_from_dto)
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok(Diagnostic::new(
        dto.code.clone(),
        severity,
        category,
        dto.message.clone(),
        primary,
    )
    .with_related_locations(related)
    .with_notes(dto.notes.clone()))
}

/// Converts core limits into their DTO.
pub(crate) fn limits_to_dto(limits: &Limits) -> LimitsDto {
    LimitsDto {
        max_archive_bytes: limits.max_archive_bytes,
        max_archive_entries: limits.max_archive_entries,
        max_entry_bytes: limits.max_entry_bytes,
        max_uncompressed_bytes: limits.max_uncompressed_bytes,
        max_xml_depth: limits.max_xml_depth,
        max_cells: limits.max_cells,
        max_formula_depth: limits.max_formula_depth,
        max_formula_ast_nodes: limits.max_formula_ast_nodes,
        max_array_cells: limits.max_array_cells,
        max_eval_steps: limits.max_eval_steps,
        max_vba_steps: limits.max_vba_steps,
        max_inputs: limits.max_inputs,
        max_input_bytes: limits.max_input_bytes,
        max_network_requests: limits.max_network_requests,
        max_network_request_bytes: limits.max_network_request_bytes,
        max_network_response_bytes: limits.max_network_response_bytes,
        max_file_bytes: limits.max_file_bytes,
        max_vfs_total_bytes: limits.max_vfs_total_bytes,
        max_export_bytes: limits.max_export_bytes,
    }
}

/// Converts and validates a limits DTO into core [`Limits`].
pub(crate) fn limits_from_dto(dto: &LimitsDto) -> Result<Limits, BundleError> {
    let limits = Limits {
        max_archive_bytes: dto.max_archive_bytes,
        max_archive_entries: dto.max_archive_entries,
        max_entry_bytes: dto.max_entry_bytes,
        max_uncompressed_bytes: dto.max_uncompressed_bytes,
        max_xml_depth: dto.max_xml_depth,
        max_cells: dto.max_cells,
        max_formula_depth: dto.max_formula_depth,
        max_formula_ast_nodes: dto.max_formula_ast_nodes,
        max_array_cells: dto.max_array_cells,
        max_eval_steps: dto.max_eval_steps,
        max_vba_steps: dto.max_vba_steps,
        max_inputs: dto.max_inputs,
        max_input_bytes: dto.max_input_bytes,
        max_network_requests: dto.max_network_requests,
        max_network_request_bytes: dto.max_network_request_bytes,
        max_network_response_bytes: dto.max_network_response_bytes,
        max_file_bytes: dto.max_file_bytes,
        max_vfs_total_bytes: dto.max_vfs_total_bytes,
        max_export_bytes: dto.max_export_bytes,
    };
    limits
        .validate()
        .map_err(
            |teburu_core::limits::LimitError::Zero { field }| BundleError::InvalidLimit { field },
        )?;
    Ok(limits)
}
