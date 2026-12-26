//! Stable JavaScript error objects and error mapping for the WASM facade.
//!
//! Every exported fallible call returns `Result<T, JsValue>` where the error is
//! a real JavaScript `Error` instance with:
//!
//! - `name = "TeburuError"`
//! - `code`: stable machine-readable string (documented in `docs/WASM.md`)
//! - `message`: human-readable description from the underlying Rust error
//! - `details`: structured JSON-compatible object with diagnostic metadata
//!
//! No error path uses `unwrap`/`expect` on untrusted input and Excel error
//! values (`#DIV/0!`, `#SPILL!`, ...) are returned as data, never thrown.

use serde_json::{Value as JsonValue, json};
use teburu::FacadeError;
use wasm_bindgen::JsValue;

/// Rust-side structured error before it is converted to a JS `Error`.
#[derive(Debug, Clone)]
pub(crate) struct WasmError {
    /// Stable machine-readable error code.
    pub code: String,
    /// Human-readable error message.
    pub message: String,
    /// Structured JSON details (always an object).
    pub details: JsonValue,
}

impl WasmError {
    /// Creates an error with a stable code and message.
    pub(crate) fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: JsonValue::Object(serde_json::Map::new()),
        }
    }

    /// Adds structured details to the error.
    pub(crate) fn with_details(mut self, details: JsonValue) -> Self {
        self.details = details;
        self
    }

    /// Creates an `invalid_argument` error.
    pub(crate) fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new("teburu.invalid_argument", message)
    }

    /// Creates a `not_found` error.
    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new("teburu.not_found", message)
    }

    /// Creates an `invalid_state` error.
    pub(crate) fn invalid_state(message: impl Into<String>) -> Self {
        Self::new("teburu.invalid_state", message)
    }

    /// Creates a `serialization` error.
    pub(crate) fn serialization(message: impl Into<String>) -> Self {
        Self::new("teburu.serialization", message)
    }

    /// Converts this error into a JS `Error` with `name`, `code`, `message`,
    /// and `details` properties.
    pub(crate) fn to_js(&self) -> JsValue {
        let error = js_sys::Error::new(&self.message);
        error.set_name("TeburuError");
        let object: &JsValue = error.as_ref();
        let _ = js_sys::Reflect::set(
            object,
            &JsValue::from_str("code"),
            &JsValue::from_str(&self.code),
        );
        let details = match crate::util::json_to_js(self.details.clone()) {
            Ok(value) => value,
            Err(_) => JsValue::NULL,
        };
        let _ = js_sys::Reflect::set(object, &JsValue::from_str("details"), &details);
        error.into()
    }
}

impl std::fmt::Display for WasmError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for WasmError {}

/// Maps an OOXML error directly without routing through `FacadeError::Display`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_ooxml(source: teburu::teburu_ooxml::OoxmlError) -> WasmError {
    let message = format!("OOXML error: {source}");
    let variant = ooxml_variant(&source);
    WasmError::new("teburu.ooxml", message)
        .with_details(json!({"kind": "ooxml", "variant": variant}))
}

/// Maps a bundle error directly without routing through `FacadeError::Display`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_bundle(source: teburu::teburu_wire::bundle::BundleError) -> WasmError {
    let message = format!("bundle error: {source}");
    let variant = bundle_variant(&source);
    WasmError::new("teburu.bundle", message)
        .with_details(json!({"kind": "bundle", "variant": variant}))
}

/// Maps a workbook error directly without routing through `FacadeError::Display`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_workbook(source: teburu::teburu_core::workbook::WorkbookError) -> WasmError {
    let message = format!("workbook error: {source}");
    let variant = workbook_variant(&source);
    WasmError::new("teburu.workbook", message)
        .with_details(json!({"kind": "workbook", "variant": variant}))
}

/// Maps a document error directly without routing through `FacadeError::Display`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_document(source: teburu::teburu_core::document::DocumentError) -> WasmError {
    let message = format!("document error: {source}");
    let variant = document_variant(&source);
    WasmError::new("teburu.document", message)
        .with_details(json!({"kind": "document", "variant": variant}))
}

/// Maps a calculation evaluation error directly without routing through `FacadeError::Display`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_eval(source: teburu::teburu_calc::EvalError) -> WasmError {
    let message = format!("evaluation error: {source}");
    WasmError::new("teburu.evaluation", message)
        .with_details(json!({"kind": "evaluation", "causeCode": source.code()}))
}

/// Maps a runtime wire error directly.
#[cfg(feature = "runtime")]
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_runtime_wire(
    source: teburu::teburu_wire::runtime::RuntimeWireError,
) -> WasmError {
    let message = format!("runtime wire error: {source}");
    let variant = runtime_wire_variant(&source);
    WasmError::new("teburu.runtime_wire", message)
        .with_details(json!({"kind": "runtime_wire", "variant": variant}))
}

/// Maps a VBA container/access error directly.
#[cfg(feature = "vba")]
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_vba(source: teburu::teburu_vba::VbaError) -> WasmError {
    let message = format!("VBA error: {source}");
    let variant = vba_variant(&source);
    WasmError::new("teburu.vba", message).with_details(json!({"kind": "vba", "variant": variant}))
}

/// Maps a VBA parse error directly.
#[cfg(feature = "vba")]
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_vba_parse(source: teburu::teburu_vba::ParseError) -> WasmError {
    let message = format!("VBA parse error: {source}");
    WasmError::new("teburu.vba_parse", message)
        .with_details(json!({"kind": "vba_parse", "causeCode": format!("{:?}", source.kind)}))
}

/// Maps a VBA runtime error directly.
#[cfg(feature = "vba")]
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as Result::map_err callback"
)]
pub(crate) fn map_vba_runtime(source: teburu::teburu_vba::RuntimeError) -> WasmError {
    let message = format!("VBA runtime error: {source}");
    let code = source.code();
    let number = source.vba_number();
    WasmError::new("teburu.vba_runtime", message)
        .with_details(json!({"kind": "vba_runtime", "causeCode": code, "vbaNumber": number}))
}

/// Maps a facade error to a stable JS error code and structured details.
///
/// Matches variants before formatting so core WASM builds (`--no-default-features`)
/// do not pull `Display`/`Debug` code for disabled `runtime`/`vba` error types.
pub(crate) fn map_facade(error: FacadeError) -> WasmError {
    match error {
        FacadeError::Ooxml(source) => map_ooxml(source),
        FacadeError::Bundle(source) => map_bundle(source),
        #[cfg(feature = "runtime")]
        FacadeError::RuntimeWire(source) => map_runtime_wire(source),
        #[cfg(feature = "runtime")]
        FacadeError::Runtime(source) => {
            let message = format!("runtime error: {source}");
            map_runtime_error(&source, message)
        }
        FacadeError::Workbook(source) => map_workbook(source),
        FacadeError::Document(source) => map_document(source),
        FacadeError::Evaluation(source) => map_eval(source),
        #[cfg(feature = "vba")]
        FacadeError::Vba(source) => map_vba(source),
        #[cfg(feature = "vba")]
        FacadeError::VbaParse(source) => map_vba_parse(source),
        #[cfg(feature = "vba")]
        FacadeError::VbaRuntime(source) => map_vba_runtime(source),
        _ => WasmError::new("teburu.unknown", "unknown facade error")
            .with_details(json!({"kind": "unknown"})),
    }
}

/// Maps a runtime domain error to a stable code and details.
#[cfg(feature = "runtime")]
pub(crate) fn map_runtime_error(
    error: &teburu::teburu_runtime::RuntimeError,
    message: String,
) -> WasmError {
    use teburu::teburu_runtime::RuntimeError as R;
    let (code, variant) = match error {
        R::Limit(_) => ("teburu.runtime.limit", "limit"),
        R::LimitExceeded { .. } => ("teburu.limit_exceeded", "limit_exceeded"),
        R::Document(_) => ("teburu.document", "document"),
        R::InvalidManifest { .. } => ("teburu.runtime.invalid_manifest", "invalid_manifest"),
        R::InvalidWorkflowSpec { .. } => (
            "teburu.runtime.invalid_workflow_spec",
            "invalid_workflow_spec",
        ),
        R::UnknownInput { .. } => ("teburu.runtime.unknown_input", "unknown_input"),
        R::DuplicateInput { .. } => ("teburu.runtime.duplicate_input", "duplicate_input"),
        R::InputConversion { .. } => ("teburu.runtime.input_conversion", "input_conversion"),
        R::FormulaProtected { .. } => ("teburu.runtime.formula_protected", "formula_protected"),
        R::UnknownOutput { .. } => ("teburu.runtime.unknown_output", "unknown_output"),
        R::OutputConversion { .. } => ("teburu.runtime.output_conversion", "output_conversion"),
        R::OutputStale { .. } => ("teburu.runtime.output_stale", "output_stale"),
        R::EvaluationStale => ("teburu.runtime.evaluation_stale", "evaluation_stale"),
        R::Eval(_) => ("teburu.evaluation", "eval"),
        R::UnknownWorkflow { .. } => ("teburu.runtime.unknown_workflow", "unknown_workflow"),
        R::DuplicateWorkflow { .. } => ("teburu.runtime.duplicate_workflow", "duplicate_workflow"),
        R::RunActive { .. } => ("teburu.runtime.run_active", "run_active"),
        R::NoActiveRun => ("teburu.runtime.no_active_run", "no_active_run"),
        R::InvalidState { .. } => ("teburu.runtime.invalid_state", "invalid_state"),
        R::UnknownRequest { .. } => ("teburu.runtime.unknown_request", "unknown_request"),
        R::RequestKindMismatch { .. } => (
            "teburu.runtime.request_kind_mismatch",
            "request_kind_mismatch",
        ),
        R::RequestAlreadyResolved { .. } => (
            "teburu.runtime.request_already_resolved",
            "request_already_resolved",
        ),
        R::DuplicateResponse { .. } => ("teburu.runtime.duplicate_response", "duplicate_response"),
        R::InvalidResponse { .. } => ("teburu.runtime.invalid_response", "invalid_response"),
        R::InvalidCapabilityResponse { .. } => (
            "teburu.runtime.invalid_capability_response",
            "invalid_capability_response",
        ),
        R::InvalidWorkflowRequest { .. } => (
            "teburu.runtime.invalid_workflow_request",
            "invalid_workflow_request",
        ),
        R::MessageLimitExceeded { .. } => (
            "teburu.runtime.message_limit_exceeded",
            "message_limit_exceeded",
        ),
        R::WorkflowIterationLimitExceeded { .. } => {
            ("teburu.limit_exceeded", "workflow_iteration_limit_exceeded")
        }
        R::InvalidCellInput { .. } => ("teburu.runtime.invalid_cell_input", "invalid_cell_input"),
        _ => ("teburu.runtime.unknown", "unknown"),
    };
    let details = match error {
        R::InvalidManifest { diagnostics } => {
            let encoded = serde_json::to_value(crate::util::diagnostics_to_dtos(diagnostics))
                .unwrap_or_else(|_| json!([]));
            json!({"kind": "runtime", "variant": variant, "diagnostics": encoded})
        }
        R::LimitExceeded {
            limit,
            actual,
            maximum,
        } => json!({
            "kind": "runtime",
            "variant": variant,
            "limit": limit,
            "actual": actual,
            "maximum": maximum,
        }),
        R::Eval(source) => {
            json!({"kind": "runtime", "variant": variant, "causeCode": source.code()})
        }
        _ => json!({"kind": "runtime", "variant": variant, "debug": format!("{error:?}")}),
    };
    WasmError::new(code, message).with_details(details)
}

fn ooxml_variant(error: &teburu::teburu_ooxml::OoxmlError) -> &'static str {
    use teburu::teburu_ooxml::OoxmlError as E;
    match error {
        E::NotZip => "not_zip",
        E::OleOrEncryptedContainer => "ole_or_encrypted",
        E::InvalidArchive { .. } => "invalid_archive",
        E::EmptyArchive => "empty_archive",
        E::ArchiveTooLarge { .. } => "archive_too_large",
        E::TooManyEntries { .. } => "too_many_entries",
        E::PartTooLarge { .. } => "part_too_large",
        E::TotalUncompressedTooLarge { .. } => "total_uncompressed_too_large",
        E::AllocationFailed { .. } => "allocation_failed",
        E::InvalidLimits { .. } => "invalid_limits",
        E::EncryptedEntry { .. } => "encrypted_entry",
        E::UnsupportedCompression { .. } => "unsupported_compression",
        E::CrcMismatch { .. } => "crc_mismatch",
        E::SizeMismatch { .. } => "size_mismatch",
        E::InvalidPartName { .. } => "invalid_part_name",
        E::DuplicateZipEntry => "duplicate_zip_entry",
        E::DuplicatePart { .. } => "duplicate_part",
        E::CaseConflict { .. } => "case_conflict",
        E::MissingContentTypes => "missing_content_types",
        E::MissingRootRelationships => "missing_root_relationships",
        E::MissingWorkbookPart => "missing_workbook_part",
        E::MissingWorkbookContentType { .. } => "missing_workbook_content_type",
        E::UnsupportedWorkbookContentType { .. } => "unsupported_workbook_content_type",
        E::BinaryWorkbookUnsupported => "binary_workbook_unsupported",
        E::Xml { .. } => "xml",
        _ => "other",
    }
}

fn bundle_variant(error: &teburu::teburu_wire::bundle::BundleError) -> &'static str {
    use teburu::teburu_wire::bundle::BundleError as E;
    match error {
        E::Json { .. } => "json",
        E::Ndjson { .. } => "ndjson",
        E::Base64 { .. } => "base64",
        E::Io { .. } => "io",
        E::Zip { .. } => "zip",
        E::UnsupportedSchemaVersion { .. } => "unsupported_schema_version",
        E::UnsupportedSchema { .. } => "unsupported_schema",
        E::MalformedManifest { .. } => "malformed_manifest",
        E::InvalidField { .. } => "invalid_field",
        E::InvalidPartName { .. } => "invalid_part_name",
        E::DuplicatePackageEntry { .. } => "duplicate_package_entry",
        E::PackageEntryOrderMismatch { .. } => "package_entry_order_mismatch",
        E::DuplicateNodeId { .. } => "duplicate_node_id",
        E::DuplicateEdgeId { .. } => "duplicate_edge_id",
        E::DuplicateBlob { .. } => "duplicate_blob",
        E::MissingBlob { .. } => "missing_blob",
        E::UnreferencedBlob { .. } => "unreferenced_blob",
        E::BlobHashMismatch { .. } => "blob_hash_mismatch",
        E::BlobSizeMismatch { .. } => "blob_size_mismatch",
        E::BlobMetadataMismatch { .. } => "blob_metadata_mismatch",
        E::InvalidHash { .. } => "invalid_hash",
        E::CountMismatch { .. } => "count_mismatch",
        E::HashMismatch { .. } => "hash_mismatch",
        E::GraphOnlyReadOnly => "graph_only_read_only",
        _ => "other",
    }
}

#[cfg(feature = "runtime")]
fn runtime_wire_variant(error: &teburu::teburu_wire::runtime::RuntimeWireError) -> &'static str {
    use teburu::teburu_wire::runtime::RuntimeWireError as E;
    match error {
        E::Json { .. } => "json",
        E::Base64 { .. } => "base64",
        E::UnsupportedSchema { .. } => "unsupported_schema",
        E::UnsupportedSchemaVersion { .. } => "unsupported_schema_version",
        E::MalformedDocument { .. } => "malformed_document",
        E::InvalidValue { .. } => "invalid_value",
        E::Validation { .. } => "validation",
        E::LimitExceeded { .. } => "limit_exceeded",
        E::NonFiniteNumber { .. } => "non_finite_number",
    }
}

fn workbook_variant(error: &teburu::teburu_core::workbook::WorkbookError) -> &'static str {
    use teburu::teburu_core::workbook::WorkbookError as E;
    match error {
        E::NoSheets => "no_sheets",
        E::NoVisibleSheet => "no_visible_sheet",
        E::DuplicateSheetId { .. } => "duplicate_sheet_id",
        E::DuplicateSheetName { .. } => "duplicate_sheet_name",
        E::InvalidSheetIndex { .. } => "invalid_sheet_index",
        E::MissingSheet { .. } => "missing_sheet",
        E::InvalidDefinedName { .. } => "invalid_defined_name",
        E::DuplicateDefinedName { .. } => "duplicate_defined_name",
        E::InvalidTable { .. } => "invalid_table",
        E::DuplicateTableName { .. } => "duplicate_table_name",
        E::DuplicateTableId { .. } => "duplicate_table_id",
        E::InvalidTableColumn { .. } => "invalid_table_column",
        E::InvalidExternalLink { .. } => "invalid_external_link",
        E::DuplicateExternalLinkIndex { .. } => "duplicate_external_link_index",
        E::InvalidCalcSettings { .. } => "invalid_calc_settings",
        E::SheetData { .. } => "sheet_data",
    }
}

fn document_variant(error: &teburu::teburu_core::document::DocumentError) -> &'static str {
    use teburu::teburu_core::document::DocumentError as E;
    match error {
        E::UnknownSheet { .. } => "unknown_sheet",
        E::InvalidCellAddress { .. } => "invalid_cell_address",
        E::InvalidFormula { .. } => "invalid_formula",
        E::UnsupportedEdit { .. } => "unsupported_edit",
        E::RevisionOverflow => "revision_overflow",
        E::ResourceLimitExceeded { .. } => "resource_limit_exceeded",
        E::Workbook(_) => "workbook",
        E::Limit(_) => "limit",
        E::UnsupportedStructuralChange { .. } => "structural_change_unsupported",
        E::FormulaTooLong { .. } => "formula_too_long",
        E::WorkbookProtected { .. } => "workbook_protected",
        E::SpillOwnedCell { .. } => "spill_owned_cell",
        E::SharedFormulaConflict { .. } => "shared_formula_conflict",
    }
}

#[cfg(feature = "vba")]
fn vba_variant(error: &teburu::teburu_vba::VbaError) -> &'static str {
    use teburu::teburu_vba::VbaError as E;
    match error {
        E::InvalidLimits { .. } => "invalid_limits",
        E::ProjectTooLarge { .. } => "project_too_large",
        E::TooManyEntries { .. } => "too_many_entries",
        E::NotCfb => "not_cfb",
        E::InvalidCfb { .. } => "invalid_cfb",
        E::StreamTooLarge { .. } => "stream_too_large",
        E::TotalSizeExceeded { .. } => "total_size_exceeded",
        E::StreamRead { .. } => "stream_read",
        E::AllocationFailed { .. } => "allocation_failed",
        E::MissingStream { .. } => "missing_stream",
        E::MissingProjectStream => "missing_project_stream",
        E::MissingDirStream => "missing_dir_stream",
        E::Compression { .. } => "compression",
        E::UnsupportedCodepage { .. } => "unsupported_codepage",
        E::DirParse { .. } => "dir_parse",
        E::ProjectParse { .. } => "project_parse",
        E::ModuleStreamNotFound { .. } => "module_stream_not_found",
        E::ModuleOffsetOutOfRange { .. } => "module_offset_out_of_range",
        E::ProtectedProject { .. } => "protected_project",
        _ => "unknown",
    }
}
