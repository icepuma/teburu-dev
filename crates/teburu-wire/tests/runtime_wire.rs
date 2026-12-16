//! Integration tests for versioned runtime wire schemas and canonical codecs.

#[path = "runtime_wire/manifest.rs"]
mod manifest;
#[path = "runtime_wire/protocol.rs"]
mod protocol;
#[path = "runtime_wire/reports.rs"]
mod reports;
#[path = "runtime_wire/sessions.rs"]
mod sessions;

use std::collections::BTreeMap;

use teburu_core::{
    CellAddr, CellValue, CivilDate, CivilTime, Diagnostic, DiagnosticCategory, DiagnosticLocation,
    ExcelError, Formula, Limits, Package, Revision, Sheet, SheetId, SheetKind, SheetName, Workbook,
    WorkbookDocument, WorkbookId,
};
use teburu_runtime::binding::{
    BINDING_MANIFEST_VERSION, BindingConstraints, BindingManifest, BindingShape, BindingTarget,
    BindingType, InputBinding, OutputBinding, OverwritePolicy, TableRegionKind,
};
use teburu_runtime::request::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardOperation,
    FormFieldSpec, FormSpec, HttpMethod, HttpRequestSpec, HttpResponse, InputRequest,
    InputResponse, InputSpec, MessageButton, MessageEvent, MessageIcon, RequestId, VfsOperation,
    VfsResult,
};
use teburu_runtime::runtime::{CellInput, SessionExport, SessionState, WorkbookRuntime};
use teburu_runtime::validation::{
    CellLocation, ErrorAnalysis, ErrorCell, ErrorExplanation, ErrorKind, ErrorRootCause,
    ErrorTarget, OutputErrorState, ValidationMode, ValidationPolicy, ValidationReport,
};
use teburu_runtime::value::{BlobValue, InputValue, Matrix, OutputValue};
use teburu_wire::json::{JsonValue, parse_str};
use teburu_wire::runtime::{
    BindingManifestDto, DIAGNOSTICS_SCHEMA_ID, ERROR_ANALYSIS_SCHEMA_ID,
    ERROR_EXPLANATION_SCHEMA_ID, INPUT_VALUE_SCHEMA_ID, INPUTS_SCHEMA_ID, InputValueDto,
    MANIFEST_SCHEMA_ID, MANIFEST_SCHEMA_VERSION, OUTPUT_VALUE_SCHEMA_ID, PROTOCOL_SCHEMA_ID,
    RuntimeWireError, RuntimeWireLimits, SESSION_EXPORT_SCHEMA_ID, SESSION_SNAPSHOT_SCHEMA_ID,
    SESSION_SUMMARY_SCHEMA_ID, SessionExportDto, SessionSnapshotDto, SessionSummaryDto,
    VALIDATION_SCHEMA_ID, ValidationReportDto, decode_capability_request_json,
    decode_capability_request_json_bytes, decode_capability_result_json,
    decode_capability_result_json_bytes, decode_diagnostics_json, decode_diagnostics_json_bytes,
    decode_error_analysis_json, decode_error_analysis_json_bytes, decode_error_explanation_json,
    decode_error_explanation_json_bytes, decode_form_spec_json, decode_input_request_json,
    decode_input_request_json_bytes, decode_input_response_json, decode_input_spec_json,
    decode_input_spec_json_bytes, decode_input_value_json, decode_manifest_json,
    decode_manifest_json_bytes, decode_message_event_json, decode_output_value_json,
    decode_session_export_json, decode_session_export_json_bytes, decode_session_snapshot_json,
    decode_session_summary_json, decode_session_summary_json_bytes, decode_validation_report_json,
    decode_validation_report_json_bytes, encode_capability_request_json,
    encode_capability_result_json, encode_diagnostics_json, encode_error_analysis_json,
    encode_error_explanation_json, encode_form_spec_json, encode_input_request_json,
    encode_input_response_json, encode_input_spec_json, encode_input_value_json,
    encode_manifest_json, encode_manifest_json_bytes, encode_message_event_json,
    encode_output_value_json, encode_session_export_json, encode_session_snapshot_json,
    encode_session_snapshot_json_bytes, encode_session_summary_json, encode_validation_report_json,
    manifest_schema_version, migrate_manifest_to_current,
};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid cell address")
}

fn date(year: i32, month: u8, day: u8) -> CivilDate {
    CivilDate::new(year, month, day).expect("valid date")
}

fn time(hour: u8, minute: u8, second: u8) -> CivilTime {
    CivilTime::from_hms(hour, minute, second).expect("valid time")
}

fn sample_manifest() -> BindingManifest {
    let constraints = BindingConstraints::new()
        .with_min(0.0)
        .with_max(100.0)
        .with_min_length(1)
        .with_max_length(32)
        .with_allowed_values(["low", "high"]);
    let default = InputValue::Text("low".to_owned());
    BindingManifest::new()
        .with_input(
            InputBinding::new(
                "quantity",
                BindingTarget::cell("Sheet1", "A1").expect("target"),
                BindingType::Number,
            )
            .with_constraints(BindingConstraints::new().with_min(1.0))
            .with_default(InputValue::Number(2.0))
            .with_description("order quantity"),
        )
        .with_input(
            InputBinding::new(
                "mode",
                BindingTarget::range("Sheet1", "B1:B2").expect("target"),
                BindingType::matrix(BindingType::Text),
            )
            .with_shape(BindingShape::matrix_of(2, 1))
            .with_constraints(constraints)
            .with_default(
                InputValue::matrix_from_rows(vec![vec![default.clone()], vec![default]])
                    .expect("matrix"),
            )
            .with_overwrite_policy(OverwritePolicy::AllowFormulaOverwrite)
            .with_description("matrix input"),
        )
        .with_input(InputBinding::new(
            "rate",
            BindingTarget::defined_name_on("Sheet1", "LocalRate"),
            BindingType::Number,
        ))
        .with_input(
            InputBinding::new(
                "table_data",
                BindingTarget::table_region("Table1", TableRegionKind::Data),
                BindingType::matrix(BindingType::Integer),
            )
            .with_shape(BindingShape::matrix()),
        )
        .with_output(
            OutputBinding::new(
                "total",
                BindingTarget::cell("Sheet1", "C1").expect("target"),
                BindingType::Number,
            )
            .with_description("computed total"),
        )
        .with_output(
            OutputBinding::new(
                "grid",
                BindingTarget::range("Sheet1", "D1:E2").expect("target"),
                BindingType::matrix(BindingType::Any),
            )
            .with_shape(BindingShape::matrix_of(2, 2)),
        )
}

fn quote_runtime() -> WorkbookRuntime {
    let workbook_id = WorkbookId::derive(&[b"wire-runtime-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id,
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    );
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::number(2.0).expect("finite"));
    sheet
        .data_mut()
        .set_value(addr("A2"), CellValue::number(9.5).expect("finite"));
    sheet.data_mut().insert(
        addr("A3"),
        teburu_core::Cell::from_formula(Formula::normal("=A1*A2")),
    );
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet).expect("add sheet");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ));
    WorkbookRuntime::new(document, manifest, Default::default()).expect("runtime")
}

// Helper trait for tests to read an output from the snapshot DTO.
trait SnapshotOutputExt {
    fn output_cell_value(&self, name: &str) -> Option<OutputValue>;
}

impl SnapshotOutputExt for SessionSnapshotDto {
    fn output_cell_value(&self, name: &str) -> Option<OutputValue> {
        self.outputs
            .as_ref()
            .and_then(|outputs| outputs.get(name))
            .and_then(|dto| dto.to_output_value().ok())
    }
}

fn sample_error_analysis() -> ErrorAnalysis {
    let sheet_id =
        SheetId::derive_for_workbook(&WorkbookId::derive(&[b"wire-error-test"]), "Sheet1");
    let root_location = CellLocation::new(sheet_id.clone(), "Sheet1".to_owned(), addr("A1"));
    let propagated_location = CellLocation::new(sheet_id, "Sheet1".to_owned(), addr("A2"));
    let root = ErrorCell {
        location: root_location.clone(),
        error: ExcelError::Div0,
        kind: ErrorKind::DivisionByZero,
        is_root_cause: true,
        in_cycle: false,
        formula: Some("=1/0".to_owned()),
        propagated_from: None,
        root_causes: vec![root_location.clone()],
        affected_outputs: vec!["total".to_owned()],
        affected_cells: vec![propagated_location.clone()],
    };
    let propagated = ErrorCell {
        location: propagated_location.clone(),
        error: ExcelError::Div0,
        kind: ErrorKind::DivisionByZero,
        is_root_cause: false,
        in_cycle: false,
        formula: Some("=A1+1".to_owned()),
        propagated_from: Some(root_location.clone()),
        root_causes: vec![root_location.clone()],
        affected_outputs: vec!["total".to_owned()],
        affected_cells: Vec::new(),
    };
    let output_state = OutputErrorState {
        output: "total".to_owned(),
        fresh: true,
        excel_error: Some(ExcelError::Div0),
        error_cells: vec![propagated_location],
        root_causes: vec![root_location],
        conversion_error: None,
    };
    ErrorAnalysis {
        error_cells: vec![root, propagated],
        output_errors: vec![output_state.clone()],
        output_states: vec![
            output_state,
            OutputErrorState {
                output: "healthy".to_owned(),
                fresh: true,
                excel_error: None,
                error_cells: Vec::new(),
                root_causes: Vec::new(),
                conversion_error: None,
            },
        ],
        cycle_cells: Vec::new(),
        diagnostics: vec![Diagnostic::error(
            "TB-ERR-001",
            DiagnosticCategory::Runtime,
            "division by zero",
            DiagnosticLocation::sheet_cell("Sheet1", addr("A1")),
        )],
    }
}

fn sample_error_explanation() -> ErrorExplanation {
    let sheet_id =
        SheetId::derive_for_workbook(&WorkbookId::derive(&[b"wire-error-test"]), "Sheet1");
    let root_location = CellLocation::new(sheet_id, "Sheet1".to_owned(), addr("A1"));
    ErrorExplanation {
        target: ErrorTarget::Output("total".to_owned()),
        error: Some(ExcelError::Div0),
        kind: Some(ErrorKind::DivisionByZero),
        is_root_cause: false,
        in_cycle: false,
        root_causes: vec![ErrorRootCause {
            location: root_location.clone(),
            error: ExcelError::Div0,
            kind: ErrorKind::DivisionByZero,
            formula: Some("=1/0".to_owned()),
            in_cycle: false,
        }],
        precedent_path: vec![
            CellLocation::new(
                SheetId::derive_for_workbook(&WorkbookId::derive(&[b"wire-error-test"]), "Sheet1"),
                "Sheet1".to_owned(),
                addr("A2"),
            ),
            root_location,
        ],
        affected_outputs: vec!["total".to_owned()],
        affected_cells: Vec::new(),
        notes: vec!["division by zero".to_owned()],
    }
}
