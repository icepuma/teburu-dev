use super::{
    BindingManifest, BindingManifestDto, Diagnostic, DiagnosticsDocumentDto,
    ERROR_ANALYSIS_SCHEMA_ID, ErrorAnalysis, ErrorAnalysisDto, MessageEvent, MessageEventDto,
    OutputValue, OutputValueDto, RuntimeWireError, RuntimeWireLimits, SessionExport,
    SessionExportDto, SessionSnapshotDto, SessionSummaryDto, ValidationReport, ValidationReportDto,
    WorkbookRuntime, convert, decode_envelope_str, encode_envelope,
};

/// Encodes a binding manifest as canonical versioned JSON.
///
/// # Errors
///
/// Returns [`RuntimeWireError::Validation`] with diagnostics when the manifest
/// structure is invalid (reserved/duplicate/invalid names, constraints,
/// defaults, or version), or an encoding error.
pub fn encode_manifest_json(manifest: &BindingManifest) -> Result<String, RuntimeWireError> {
    BindingManifestDto::from_manifest(manifest)?.to_canonical_json_string()
}

/// Encodes a binding manifest as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_manifest_json`].
pub fn encode_manifest_json_bytes(manifest: &BindingManifest) -> Result<Vec<u8>, RuntimeWireError> {
    encode_manifest_json(manifest).map(String::into_bytes)
}

/// Decodes a binding manifest from versioned JSON using default limits.
///
/// Rejects malformed JSON, unknown fields, newer or unsupported
/// `schema_version`, invalid manifest `version`, reserved/duplicate names,
/// invalid targets/types/constraints/defaults, and migration failures.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] for any decode or validation failure.
pub fn decode_manifest_json(input: &str) -> Result<BindingManifest, RuntimeWireError> {
    decode_manifest_json_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes a binding manifest from versioned JSON with explicit limits.
///
/// # Errors
///
/// See [`decode_manifest_json`].
pub fn decode_manifest_json_with_limits(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, RuntimeWireError> {
    BindingManifestDto::from_json_str_with_limits(input, limits)?.to_manifest_with_limits(limits)
}

/// Decodes a binding manifest from versioned JSON bytes using default limits.
///
/// # Errors
///
/// See [`decode_manifest_json`].
pub fn decode_manifest_json_bytes(input: &[u8]) -> Result<BindingManifest, RuntimeWireError> {
    decode_manifest_json_bytes_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes a binding manifest from versioned JSON bytes with explicit limits.
///
/// # Errors
///
/// See [`decode_manifest_json`].
pub fn decode_manifest_json_bytes_with_limits(
    input: &[u8],
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, RuntimeWireError> {
    BindingManifestDto::from_json_bytes_with_limits(input, limits)?.to_manifest_with_limits(limits)
}

pub(super) fn message_event_to_dto_result(
    value: &MessageEvent,
) -> Result<MessageEventDto, RuntimeWireError> {
    Ok(convert::message_event_to_dto(value))
}

pub(super) fn message_event_from_dto_with_limits(
    dto: &MessageEventDto,
    _limits: &RuntimeWireLimits,
) -> Result<MessageEvent, RuntimeWireError> {
    Ok(convert::message_event_from_dto(dto))
}

pub(super) fn output_value_from_dto_with_limits(
    dto: &OutputValueDto,
    _limits: &RuntimeWireLimits,
) -> Result<OutputValue, RuntimeWireError> {
    convert::output_value_from_dto(dto)
}

/// Encodes a session export as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_session_export_json(export: &SessionExport) -> Result<String, RuntimeWireError> {
    SessionExportDto::from_export(export)?.to_canonical_json_string()
}

/// Encodes a session export as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_session_export_json`].
pub fn encode_session_export_json_bytes(
    export: &SessionExport,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_session_export_json(export).map(String::into_bytes)
}

/// Decodes a session export from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_session_export_json(input: &str) -> Result<SessionExport, RuntimeWireError> {
    SessionExportDto::from_json_str(input)?.to_export()
}

/// Decodes a session export from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_session_export_json`].
pub fn decode_session_export_json_bytes(input: &[u8]) -> Result<SessionExport, RuntimeWireError> {
    SessionExportDto::from_json_bytes(input)?.to_export()
}

/// Captures and encodes a reproducible session snapshot as canonical JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure or fresh output
/// conversion failure.
pub fn encode_session_snapshot_json(runtime: &WorkbookRuntime) -> Result<String, RuntimeWireError> {
    SessionSnapshotDto::capture(runtime)?.to_canonical_json_string()
}

/// Captures and encodes a reproducible session snapshot as canonical JSON bytes.
///
/// # Errors
///
/// See [`encode_session_snapshot_json`].
pub fn encode_session_snapshot_json_bytes(
    runtime: &WorkbookRuntime,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_session_snapshot_json(runtime).map(String::into_bytes)
}

/// Decodes a session snapshot DTO from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_session_snapshot_json(input: &str) -> Result<SessionSnapshotDto, RuntimeWireError> {
    SessionSnapshotDto::from_json_str(input)
}

/// Decodes a session snapshot DTO from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_session_snapshot_json`].
pub fn decode_session_snapshot_json_bytes(
    input: &[u8],
) -> Result<SessionSnapshotDto, RuntimeWireError> {
    SessionSnapshotDto::from_json_bytes(input)
}

/// Captures and encodes a compact session summary as canonical JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_session_summary_json(runtime: &WorkbookRuntime) -> Result<String, RuntimeWireError> {
    SessionSummaryDto::capture(runtime)?.to_canonical_json_string()
}

/// Captures and encodes a compact session summary as canonical JSON bytes.
///
/// # Errors
///
/// See [`encode_session_summary_json`].
pub fn encode_session_summary_json_bytes(
    runtime: &WorkbookRuntime,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_session_summary_json(runtime).map(String::into_bytes)
}

/// Decodes a session summary DTO from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_session_summary_json(input: &str) -> Result<SessionSummaryDto, RuntimeWireError> {
    SessionSummaryDto::from_json_str(input)
}

/// Decodes a session summary DTO from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_session_summary_json`].
pub fn decode_session_summary_json_bytes(
    input: &[u8],
) -> Result<SessionSummaryDto, RuntimeWireError> {
    SessionSummaryDto::from_json_bytes(input)
}

/// Encodes a validation report as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_validation_report_json(
    report: &ValidationReport,
) -> Result<String, RuntimeWireError> {
    ValidationReportDto::from_report(report)?.to_canonical_json_string()
}

/// Encodes a validation report as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_validation_report_json`].
pub fn encode_validation_report_json_bytes(
    report: &ValidationReport,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_validation_report_json(report).map(String::into_bytes)
}

/// Decodes a validation report from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/inconsistent fields.
pub fn decode_validation_report_json(input: &str) -> Result<ValidationReport, RuntimeWireError> {
    ValidationReportDto::from_json_str(input)?.to_report()
}

/// Decodes a validation report from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_validation_report_json`].
pub fn decode_validation_report_json_bytes(
    input: &[u8],
) -> Result<ValidationReport, RuntimeWireError> {
    ValidationReportDto::from_json_bytes(input)?.to_report()
}

/// Encodes diagnostics as a canonical versioned JSON list document.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_diagnostics_json(diagnostics: &[Diagnostic]) -> Result<String, RuntimeWireError> {
    DiagnosticsDocumentDto::from_diagnostics(diagnostics)?.to_canonical_json_string()
}

/// Encodes diagnostics as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_diagnostics_json`].
pub fn encode_diagnostics_json_bytes(
    diagnostics: &[Diagnostic],
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_diagnostics_json(diagnostics).map(String::into_bytes)
}

/// Decodes a versioned diagnostics list from JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/diagnostic fields.
pub fn decode_diagnostics_json(input: &str) -> Result<Vec<Diagnostic>, RuntimeWireError> {
    DiagnosticsDocumentDto::from_json_str(input)?.to_diagnostics()
}

/// Decodes a versioned diagnostics list from JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_diagnostics_json`].
pub fn decode_diagnostics_json_bytes(input: &[u8]) -> Result<Vec<Diagnostic>, RuntimeWireError> {
    DiagnosticsDocumentDto::from_json_bytes(input)?.to_diagnostics()
}

/// Encodes post-calc error analysis as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_error_analysis_json(analysis: &ErrorAnalysis) -> Result<String, RuntimeWireError> {
    let dto = convert::error_analysis_to_dto(analysis)?;
    encode_envelope(ERROR_ANALYSIS_SCHEMA_ID, &dto, "encode error analysis")
}

/// Encodes post-calc error analysis as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_error_analysis_json`].
pub fn encode_error_analysis_json_bytes(
    analysis: &ErrorAnalysis,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_error_analysis_json(analysis).map(String::into_bytes)
}

/// Decodes post-calc error analysis from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_error_analysis_json(input: &str) -> Result<ErrorAnalysis, RuntimeWireError> {
    let dto: ErrorAnalysisDto = decode_envelope_str(
        input,
        ERROR_ANALYSIS_SCHEMA_ID,
        &RuntimeWireLimits::DEFAULT,
        "decode error analysis",
    )?;
    convert::error_analysis_from_dto(&dto)
}
