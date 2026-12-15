//! Integration tests for versioned runtime wire schemas and canonical codecs.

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

#[test]
fn manifest_roundtrip_all_binding_targets_types_constraints_defaults() {
    let manifest = sample_manifest();
    let json = encode_manifest_json(&manifest).expect("encode manifest");
    assert!(!json.contains('\n'));
    assert!(json.starts_with('{'));
    assert!(json.contains(&format!("\"schema\":\"{MANIFEST_SCHEMA_ID}\"")));
    assert!(json.contains("\"schema_version\":1"));
    assert!(json.contains("\"version\":1"));
    let decoded = decode_manifest_json(&json).expect("decode manifest");
    assert_eq!(decoded, manifest);
    assert_eq!(encode_manifest_json(&decoded).expect("re-encode"), json);
    assert_eq!(
        decode_manifest_json_bytes(&json.clone().into_bytes()).expect("bytes decode"),
        manifest
    );
    assert_eq!(
        encode_manifest_json_bytes(&manifest).expect("bytes encode"),
        json.as_bytes()
    );
}

#[test]
fn manifest_dto_fields_cover_all_options() {
    let manifest = sample_manifest();
    let dto = BindingManifestDto::from_manifest(&manifest).expect("dto");
    assert_eq!(dto.schema, MANIFEST_SCHEMA_ID);
    assert_eq!(dto.schema_version, MANIFEST_SCHEMA_VERSION);
    assert_eq!(dto.version, BINDING_MANIFEST_VERSION);
    assert_eq!(dto.inputs.len(), 4);
    assert_eq!(dto.outputs.len(), 2);
    assert_eq!(dto.inputs[0].description, "order quantity");
    assert!(matches!(
        dto.inputs[1].overwrite,
        teburu_wire::runtime::OverwritePolicyDto::AllowFormulaOverwrite
    ));
    assert!(dto.inputs[1].default.is_some());
    assert_eq!(dto.to_manifest().expect("domain"), manifest);
}

#[test]
fn manifest_canonical_encoding_is_key_order_independent() {
    let manifest = sample_manifest();
    let canonical = encode_manifest_json(&manifest).expect("canonical");
    let reordered = r#"{
      "outputs": [],
      "inputs": [],
      "version": 1,
      "schema_version": 1,
      "schema": "teburu.runtime.manifest.v1"
    }"#;
    let decoded = decode_manifest_json(reordered).expect("decode empty");
    assert!(decoded.inputs.is_empty());
    let reencoded = encode_manifest_json(&decoded).expect("encode empty");
    assert_eq!(
        reencoded,
        format!(
            "{{\"inputs\":[],\"outputs\":[],\"schema\":\"{MANIFEST_SCHEMA_ID}\",\"schema_version\":1,\"version\":1}}"
        )
    );
    assert_ne!(canonical, reencoded);
}

#[test]
fn manifest_unknown_fields_rejected_at_top_level_and_nested() {
    let manifest = sample_manifest();
    let json = encode_manifest_json(&manifest).expect("encode");
    let mut value = parse_str(&json, &Default::default()).expect("parse");
    value
        .as_object_mut()
        .expect("object")
        .insert("extra".to_owned(), JsonValue::Bool(true));
    let error = decode_manifest_json(&serde_json::to_string(&value).expect("json"))
        .expect_err("unknown top-level field");
    assert!(matches!(error, RuntimeWireError::Json { .. }), "{error:?}");

    let nested = json.replacen(
        "\"description\":\"order quantity\"",
        "\"description\":\"order quantity\",\"bogus\":1",
        1,
    );
    assert_ne!(nested, json);
    let error = decode_manifest_json(&nested).expect_err("unknown nested field");
    assert!(matches!(error, RuntimeWireError::Json { .. }), "{error:?}");
}

#[test]
fn manifest_newer_versions_and_wrong_schema_rejected() {
    let json = encode_manifest_json(&sample_manifest()).expect("encode");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    let error = decode_manifest_json(&newer).expect_err("newer schema");
    assert!(matches!(
        error,
        RuntimeWireError::UnsupportedSchemaVersion {
            found: 2,
            supported: 1,
            ..
        }
    ));
    let zero = json.replacen("\"schema_version\":1", "\"schema_version\":0", 1);
    assert!(matches!(
        decode_manifest_json(&zero).expect_err("zero schema"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 0, .. }
    ));
    let wrong_schema = json.replacen(MANIFEST_SCHEMA_ID, "teburu.runtime.manifest.v9", 1);
    assert!(matches!(
        decode_manifest_json(&wrong_schema).expect_err("wrong schema"),
        RuntimeWireError::UnsupportedSchema { .. }
    ));
    let newer_manifest = json.replacen("\"version\":1", "\"version\":2", 1);
    assert!(matches!(
        decode_manifest_json(&newer_manifest).expect_err("newer manifest version"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
}

#[test]
fn manifest_reserved_and_duplicate_names_rejected() {
    let workbook = quote_runtime();
    let _ = workbook;
    let reserved = BindingManifest::new().with_input(InputBinding::new(
        "teburu.internal",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::Number,
    ));
    let error = encode_manifest_json(&reserved).expect_err("reserved name");
    let RuntimeWireError::Validation { diagnostics, .. } = error else {
        panic!("expected validation error, got {error:?}");
    };
    assert!(diagnostics.iter().any(|d| d.code == "TB-BIND-002"));

    let duplicate = BindingManifest::new()
        .with_input(InputBinding::new(
            "Quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ));
    let error = encode_manifest_json(&duplicate).expect_err("duplicate name");
    let RuntimeWireError::Validation { diagnostics, .. } = error else {
        panic!("expected validation error, got {error:?}");
    };
    assert!(diagnostics.iter().any(|d| d.code == "TB-BIND-001"));
}

#[test]
fn manifest_invalid_defaults_constraints_and_canonical_addresses_rejected() {
    let bad_default = BindingManifest::new().with_input(
        InputBinding::new(
            "count",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Integer,
        )
        .with_default(InputValue::Text("not-integer".to_owned())),
    );
    assert!(matches!(
        encode_manifest_json(&bad_default).expect_err("bad default"),
        RuntimeWireError::Validation { .. }
    ));

    let bad_constraints = BindingManifest::new().with_input(
        InputBinding::new(
            "count",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        )
        .with_constraints(BindingConstraints::new().with_min(10.0).with_max(1.0)),
    );
    assert!(encode_manifest_json(&bad_constraints).is_err());

    let json = r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"q","target":{"kind":"cell","sheet":"Sheet1","cell":"a1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#;
    let error = decode_manifest_json(json).expect_err("non-canonical cell");
    assert!(matches!(error, RuntimeWireError::InvalidValue { .. }));
}

#[test]
fn manifest_migration_framework_reports_schema_and_version() {
    let value = parse_str(
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[],"outputs":[]}"#,
        &Default::default(),
    )
    .expect("parse");
    assert_eq!(
        manifest_schema_version(&value).expect("version"),
        MANIFEST_SCHEMA_VERSION
    );
    let migrated = migrate_manifest_to_current(value).expect("migrate current");
    assert_eq!(
        migrated
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(MANIFEST_SCHEMA_ID)
    );
    assert!(teburu_wire::runtime::MANIFEST_MIGRATIONS.is_empty());
    assert_eq!(
        teburu_wire::runtime::manifest_schema_id(),
        MANIFEST_SCHEMA_ID
    );
}

#[test]
fn protocol_input_specs_roundtrip_all_kinds() {
    let form = FormSpec::new("Customer details")
        .with_description("enter fields")
        .with_labels("Send", "Cancel")
        .with_field(
            FormFieldSpec::new("name", "Name", BindingType::Text)
                .with_constraints(BindingConstraints::new().with_min_length(1))
                .with_default(InputValue::Text("Ada".to_owned()))
                .with_description("full name"),
        )
        .with_field(
            FormFieldSpec::new("priority", "Priority", BindingType::Text)
                .with_options(["low", "normal", "high"])
                .optional()
                .with_default(InputValue::Text("normal".to_owned())),
        )
        .with_field(FormFieldSpec::new("notes", "Notes", BindingType::Text).multiline());

    let specs = vec![
        InputSpec::value("count", BindingType::Integer)
            .with_constraints(BindingConstraints::new().with_min(1.0).with_max(99.0))
            .with_default(InputValue::Integer(5))
            .with_description("how many"),
        InputSpec::prompt("name", "Enter your name"),
        InputSpec::prompt_titled("title_prompt", "Title", "Message"),
        InputSpec::message_button(
            "choice",
            "Proceed?",
            vec![
                MessageButton::new("yes", "Yes"),
                MessageButton::new("no", "No"),
            ],
        )
        .with_icon(MessageIcon::Question)
        .with_default_button("yes"),
        InputSpec::form("details", form),
        InputSpec::form_field(
            "single",
            FormFieldSpec::new("age", "Age", BindingType::Integer).optional(),
        ),
        InputSpec::file_blob("upload", ["text/plain", "application/pdf"]).with_max_bytes(1024),
        InputSpec::value("grid", BindingType::matrix(BindingType::Number))
            .with_shape(BindingShape::matrix_of(2, 2)),
    ];
    for spec in specs {
        let json = encode_input_spec_json(&spec).expect("encode spec");
        let value = parse_str(&json, &Default::default()).expect("parse");
        let object = value.as_object().expect("object");
        assert_eq!(
            object.get("schema").and_then(JsonValue::as_str),
            Some(PROTOCOL_SCHEMA_ID)
        );
        assert!(object.contains_key("payload"));
        let decoded = decode_input_spec_json(&json).expect("decode spec");
        assert_eq!(decoded, spec);
        assert_eq!(encode_input_spec_json(&decoded).expect("re-encode"), json);
        assert_eq!(
            decode_input_spec_json_bytes(&json.clone().into_bytes()).expect("bytes"),
            spec
        );
    }
}

#[test]
fn protocol_input_values_roundtrip_all_variants() {
    let mut form = BTreeMap::new();
    form.insert("name".to_owned(), InputValue::Text("Ada".to_owned()));
    form.insert("count".to_owned(), InputValue::Integer(3));
    let matrix = Matrix::new(
        2,
        2,
        vec![
            InputValue::Number(1.5),
            InputValue::Bool(true),
            InputValue::Empty,
            InputValue::Error(ExcelError::Div0),
        ],
    )
    .expect("matrix");
    let values = vec![
        InputValue::Empty,
        InputValue::Number(-0.0),
        InputValue::Number(1.25),
        InputValue::Integer(-42),
        InputValue::Bool(true),
        InputValue::Text("héllo".to_owned()),
        InputValue::Date(date(2026, 12, 15)),
        InputValue::DateTime(date(2026, 12, 15), time(13, 45, 30)),
        InputValue::Error(ExcelError::Spill),
        InputValue::Matrix(matrix),
        InputValue::Form(form),
        InputValue::Blob(
            BlobValue::new("data.bin", vec![0, 1, 2, 255])
                .with_media_type("application/octet-stream"),
        ),
    ];
    for value in values {
        let json = encode_input_value_json(&value).expect("encode input value");
        let parsed = parse_str(&json, &Default::default()).expect("parse");
        assert_eq!(
            parsed
                .as_object()
                .and_then(|object| object.get("schema"))
                .and_then(JsonValue::as_str),
            Some(INPUT_VALUE_SCHEMA_ID)
        );
        if matches!(value, InputValue::Number(number) if number == 0.0) {
            assert!(
                json.contains("\"value\":0.0"),
                "float zero must be exact: {json}"
            );
        }
        let decoded = decode_input_value_json(&json).expect("decode input value");
        if let InputValue::Number(number) = value {
            assert!(
                matches!(decoded, InputValue::Number(other) if other == number || number == 0.0 && other == 0.0)
            );
        } else {
            assert_eq!(decoded, value);
        }
        assert_eq!(encode_input_value_json(&decoded).expect("re-encode"), json);
    }
}

#[test]
fn protocol_output_values_roundtrip_all_variants() {
    let values = vec![
        OutputValue::Empty,
        OutputValue::Number(0.0),
        OutputValue::Integer(7),
        OutputValue::Bool(false),
        OutputValue::Text("text".to_owned()),
        OutputValue::Date(date(2024, 2, 29)),
        OutputValue::DateTime(date(2024, 2, 29), time(0, 0, 1)),
        OutputValue::Error(ExcelError::Ref),
        OutputValue::Matrix(
            Matrix::new(
                1,
                2,
                vec![OutputValue::Number(2.0), OutputValue::Error(ExcelError::Na)],
            )
            .expect("matrix"),
        ),
    ];
    for value in values {
        let json = encode_output_value_json(&value).expect("encode output");
        let parsed = parse_str(&json, &Default::default()).expect("parse");
        assert_eq!(
            parsed
                .as_object()
                .and_then(|object| object.get("schema"))
                .and_then(JsonValue::as_str),
            Some(OUTPUT_VALUE_SCHEMA_ID)
        );
        let decoded = decode_output_value_json(&json).expect("decode output");
        assert_eq!(decoded, value);
        assert_eq!(encode_output_value_json(&decoded).expect("re-encode"), json);
    }
}

#[test]
fn protocol_input_requests_and_responses_roundtrip() {
    let request = InputRequest::new(
        "ask_name",
        InputSpec::prompt_titled("full_name", "Welcome", "Enter your name")
            .with_constraints(BindingConstraints::new().with_min_length(1)),
    )
    .with_origin("workflow:greeting");
    let json = encode_input_request_json(&request).expect("encode request");
    let decoded = decode_input_request_json(&json).expect("decode request");
    assert_eq!(decoded, request);
    assert_eq!(
        encode_input_request_json(&decoded).expect("re-encode"),
        json
    );
    assert_eq!(
        decode_input_request_json_bytes(json.as_bytes()).expect("bytes"),
        request
    );

    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), InputValue::Text("Ada".to_owned()));
    let response = InputResponse::new("ask_name", InputValue::Form(fields));
    let json = encode_input_response_json(&response).expect("encode response");
    let decoded = decode_input_response_json(&json).expect("decode response");
    assert_eq!(decoded, response);
    assert_eq!(
        encode_input_response_json(&decoded).expect("re-encode"),
        json
    );
}

#[test]
fn protocol_capability_requests_roundtrip_all_kinds() {
    let policy = CapabilityPolicy::new()
        .with_allowlist(["example.com", "/workspace"])
        .with_require_consent(false)
        .with_max_bytes(1024)
        .with_timeout_ms(5000)
        .with_allow_redirects(true);
    let requests = vec![
        CapabilityRequest::new(
            "vfs_read",
            CapabilityKind::Vfs(VfsOperation::Read {
                path: "/workspace/input.txt".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_write",
            CapabilityKind::Vfs(VfsOperation::Write {
                path: "/workspace/out.bin".to_owned(),
                data: vec![1, 2, 3],
            }),
        ),
        CapabilityRequest::new(
            "vfs_exists",
            CapabilityKind::Vfs(VfsOperation::Exists {
                path: "/workspace/a".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_list",
            CapabilityKind::Vfs(VfsOperation::List {
                path: "/workspace".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_dir",
            CapabilityKind::Vfs(VfsOperation::CreateDir {
                path: "/workspace/new".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_remove",
            CapabilityKind::Vfs(VfsOperation::Remove {
                path: "/workspace/a".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "http",
            CapabilityKind::Http(
                HttpRequestSpec::new(HttpMethod::Post, "https://example.com/api")
                    .with_header("X-Test", "1")
                    .with_body(b"body".to_vec())
                    .with_timeout_ms(1000)
                    .with_follow_redirects(true),
            ),
        ),
        CapabilityRequest::new(
            "env",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_owned(),
            },
        ),
        CapabilityRequest::new(
            "clip_read_text",
            CapabilityKind::Clipboard(ClipboardOperation::ReadText),
        ),
        CapabilityRequest::new(
            "clip_write_text",
            CapabilityKind::Clipboard(ClipboardOperation::WriteText {
                text: "hello".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "clip_read_bytes",
            CapabilityKind::Clipboard(ClipboardOperation::ReadBytes),
        ),
        CapabilityRequest::new(
            "clip_write_bytes",
            CapabilityKind::Clipboard(ClipboardOperation::WriteBytes {
                data: vec![9, 8, 7],
            }),
        ),
        CapabilityRequest::new(
            "host_obj",
            CapabilityKind::HostObject {
                class: "Scripting.Dictionary".to_owned(),
                arguments: vec![InputValue::Text("key".to_owned()), InputValue::Integer(1)],
            },
        ),
        CapabilityRequest::new(
            "external",
            CapabilityKind::ExternalData {
                source: "linked-data".to_owned(),
                query: Some("SELECT 1".to_owned()),
            },
        ),
        CapabilityRequest::new(
            "custom",
            CapabilityKind::Custom {
                name: "demo".to_owned(),
                parameters: BTreeMap::from([("k".to_owned(), "v".to_owned())]),
            },
        ),
    ];
    for mut request in requests {
        request.policy = policy.clone();
        request.description = "capability description".to_owned();
        request.origin = Some("workflow:demo".to_owned());
        let json = encode_capability_request_json(&request).expect("encode cap request");
        let decoded = decode_capability_request_json(&json).expect("decode cap request");
        assert_eq!(decoded, request);
        assert_eq!(
            encode_capability_request_json(&decoded).expect("re-encode"),
            json
        );
        assert_eq!(
            decode_capability_request_json_bytes(json.as_bytes()).expect("bytes"),
            request
        );
    }
}

#[test]
fn protocol_capability_results_roundtrip_all_kinds() {
    let results = vec![
        CapabilityResult::Vfs(VfsResult::Data(vec![1, 2, 3])),
        CapabilityResult::Vfs(VfsResult::Exists(true)),
        CapabilityResult::Vfs(VfsResult::Listing(vec!["a".to_owned(), "b".to_owned()])),
        CapabilityResult::Vfs(VfsResult::Written { bytes: 3 }),
        CapabilityResult::Vfs(VfsResult::Created),
        CapabilityResult::Vfs(VfsResult::Removed),
        CapabilityResult::Vfs(VfsResult::Ok),
        CapabilityResult::Http(
            HttpResponse::new(200, b"ok".to_vec())
                .with_header("Content-Type", "text/plain")
                .with_final_url("https://example.com/final"),
        ),
        CapabilityResult::EnvironmentLookup {
            value: Some("production".to_owned()),
        },
        CapabilityResult::EnvironmentLookup { value: None },
        CapabilityResult::Clipboard {
            text: Some("clip".to_owned()),
            bytes: Some(vec![1, 2]),
        },
        CapabilityResult::HostObject {
            handle: "obj:dict".to_owned(),
            properties: BTreeMap::from([("k".to_owned(), "v".to_owned())]),
        },
        CapabilityResult::ExternalData {
            payload: b"payload".to_vec(),
        },
        CapabilityResult::Custom {
            value: InputValue::Form(BTreeMap::from([("k".to_owned(), InputValue::Integer(1))])),
        },
        CapabilityResult::Denied {
            reason: "policy".to_owned(),
        },
        CapabilityResult::Failed {
            message: "failure".to_owned(),
        },
        CapabilityResult::Timeout {
            message: "timeout".to_owned(),
        },
    ];
    for result in results {
        let json = encode_capability_result_json(&result).expect("encode cap result");
        let decoded = decode_capability_result_json(&json).expect("decode cap result");
        assert_eq!(decoded, result);
        assert_eq!(
            encode_capability_result_json(&decoded).expect("re-encode"),
            json
        );
        assert_eq!(
            decode_capability_result_json_bytes(json.as_bytes()).expect("bytes"),
            result
        );
    }
}

#[test]
fn protocol_message_events_forms_and_validation_rejections() {
    let message = MessageEvent::warning("careful")
        .with_title("Title")
        .with_buttons([
            MessageButton::new("ok", "OK"),
            MessageButton::new("cancel", "Cancel"),
        ])
        .with_icon(MessageIcon::Warning)
        .with_render_hint("toast");
    let json = encode_message_event_json(&message).expect("encode message");
    let decoded = decode_message_event_json(&json).expect("decode message");
    assert_eq!(decoded, message);
    assert_eq!(
        encode_message_event_json(&decoded).expect("re-encode"),
        json
    );

    let form = FormSpec::new("Details")
        .with_field(FormFieldSpec::new("name", "Name", BindingType::Text))
        .with_labels("OK", "Cancel");
    let json = encode_form_spec_json(&form).expect("encode form");
    assert_eq!(decode_form_spec_json(&json).expect("decode form"), form);

    let mut value = parse_str(&json, &Default::default()).expect("parse");
    value
        .as_object_mut()
        .expect("object")
        .insert("extra".to_owned(), JsonValue::Null);
    let error = decode_form_spec_json(&serde_json::to_string(&value).expect("json"))
        .expect_err("unknown field");
    assert!(matches!(error, RuntimeWireError::Json { .. }));

    let unknown_kind = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"kind":"telepathy"}}"#;
    assert!(decode_input_spec_json(unknown_kind).is_err());

    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_form_spec_json(&newer).expect_err("newer protocol"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));

    let wrong_schema = json.replacen(PROTOCOL_SCHEMA_ID, "teburu.runtime.protocol.v2", 1);
    assert!(matches!(
        decode_form_spec_json(&wrong_schema).expect_err("wrong schema"),
        RuntimeWireError::UnsupportedSchema { .. }
    ));
}

#[test]
fn protocol_invalid_values_blobs_and_definitions_rejected() {
    let bad_blob = r#"{"schema":"teburu.runtime.input-value.v1","schema_version":1,"payload":{"kind":"blob","name":"x","media_type":null,"data_base64":"not-base64!"}}"#;
    assert!(matches!(
        decode_input_value_json(bad_blob).expect_err("bad base64"),
        RuntimeWireError::Base64 { .. }
    ));

    assert!(matches!(
        encode_input_value_json(&InputValue::Number(f64::NAN)).expect_err("nan"),
        RuntimeWireError::NonFiniteNumber { .. }
    ));
    assert!(matches!(
        encode_output_value_json(&OutputValue::Number(f64::INFINITY)).expect_err("inf"),
        RuntimeWireError::NonFiniteNumber { .. }
    ));

    let bad_errors = r##"{"schema":"teburu.runtime.input-value.v1","schema_version":1,"payload":{"kind":"error","value":"#NOTREAL!"}}"##;
    assert!(matches!(
        decode_input_value_json(bad_errors).expect_err("bad error"),
        RuntimeWireError::InvalidValue { .. }
    ));

    let bad_spec = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"name":"x","kind":{"kind":"typed_value"},"value_type":{"kind":"matrix","element":{"kind":"number"}},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"required":true,"description":""}}"#;
    assert!(matches!(
        decode_input_spec_json(bad_spec).expect_err("matrix scalar"),
        RuntimeWireError::InvalidValue { .. }
    ));

    let invalid_matrix = r#"{"schema":"teburu.runtime.input-value.v1","schema_version":1,"payload":{"kind":"matrix","rows":2,"cols":2,"values":[{"kind":"empty"}]}}"#;
    assert!(decode_input_value_json(invalid_matrix).is_err());
}

#[test]
fn session_export_roundtrips_with_pending_protocol_metadata() {
    let mut inputs = BTreeMap::new();
    inputs.insert("quantity".to_owned(), InputValue::Number(42.0));
    inputs.insert(
        "grid".to_owned(),
        InputValue::matrix_from_rows(vec![vec![InputValue::Integer(1), InputValue::Integer(2)]])
            .expect("matrix"),
    );
    let mut outputs = BTreeMap::new();
    outputs.insert("total".to_owned(), OutputValue::Number(84.0));
    let mut workflow_outputs = BTreeMap::new();
    workflow_outputs.insert("greeting".to_owned(), OutputValue::Text("hi".to_owned()));
    let export = SessionExport {
        state: SessionState::InputRequired,
        inputs,
        outputs,
        pending_inputs: vec![RequestId::new("ask_name")],
        pending_capabilities: vec![RequestId::new("fetch")],
        messages: vec![MessageEvent::info("waiting").with_title("Prompt")],
        workflow_outputs,
        diagnostics: vec![Diagnostic::warning(
            "TB-REQ-003",
            DiagnosticCategory::Runtime,
            "input required",
            DiagnosticLocation::input("full_name"),
        )],
        base_revision: Revision::new(7),
        working_revision: Revision::new(8),
        dirty: false,
    };
    let json = encode_session_export_json(&export).expect("encode session export");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(SESSION_EXPORT_SCHEMA_ID)
    );
    let decoded = decode_session_export_json(&json).expect("decode session export");
    assert_eq!(decoded, export);
    assert_eq!(
        encode_session_export_json(&decoded).expect("re-encode"),
        json
    );
    let dto = SessionExportDto::from_json_str(&json).expect("dto");
    assert_eq!(dto.to_export().expect("domain"), export);
    assert_eq!(
        decode_session_export_json_bytes(json.as_bytes()).expect("bytes"),
        export
    );
}

#[test]
fn session_snapshot_capture_decode_and_summary_roundtrip() {
    let mut runtime = quote_runtime();
    runtime
        .set_input("quantity", InputValue::Number(5.0))
        .expect("input");
    runtime
        .set_cell_input("Sheet1", addr("A2"), InputValue::Number(3.0))
        .expect("cell input");
    runtime.recalculate().expect("recalc");

    let json = encode_session_snapshot_json(&runtime).expect("snapshot json");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(SESSION_SNAPSHOT_SCHEMA_ID)
    );
    let dto = decode_session_snapshot_json(&json).expect("decode snapshot");
    assert_eq!(dto.state, teburu_wire::runtime::SessionStateDto::Ready);
    assert_eq!(dto.base_revision, runtime.base_revision().get());
    assert_eq!(dto.working_revision, runtime.revision().get());
    assert!(dto.outputs.is_some());
    assert_eq!(dto.inputs.len(), 1);
    assert_eq!(dto.direct_inputs.len(), 1);
    assert_eq!(
        dto.output_cell_value("total"),
        Some(OutputValue::Number(15.0))
    );
    assert_eq!(
        encode_session_snapshot_json_bytes(&runtime).expect("bytes"),
        json.as_bytes()
    );
    let reencoded = dto.to_canonical_json_string().expect("reencode snapshot");
    assert_eq!(reencoded, json);

    let summary = SessionSummaryDto::capture(&runtime).expect("summary");
    assert_eq!(summary.input_count, 1);
    assert_eq!(summary.output_count, 1);
    assert_eq!(summary.pending_input_count, 0);
    let summary_json = encode_session_summary_json(&runtime).expect("summary json");
    let parsed = parse_str(&summary_json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(SESSION_SUMMARY_SCHEMA_ID)
    );
    assert_eq!(
        decode_session_summary_json(&summary_json).expect("decode summary"),
        summary
    );
    assert_eq!(
        decode_session_summary_json_bytes(summary_json.as_bytes()).expect("bytes"),
        summary
    );
    assert_eq!(
        summary
            .to_canonical_json_string()
            .expect("summary reencode"),
        summary_json
    );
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

#[test]
fn input_values_document_roundtrip_and_validation() {
    let mut named = BTreeMap::new();
    named.insert("quantity".to_owned(), InputValue::Number(5.0));
    named.insert(
        "flags".to_owned(),
        InputValue::matrix_from_rows(vec![vec![InputValue::Bool(true), InputValue::Bool(false)]])
            .expect("matrix"),
    );
    let cells = vec![
        CellInput::new("Sheet1", addr("C1"), InputValue::Text("direct".to_owned())),
        CellInput::new("Sheet1", addr("C2"), InputValue::Integer(9)),
    ];
    let dto = teburu_wire::runtime::InputValuesDocumentDto::from_inputs(&named, &cells)
        .expect("document");
    assert_eq!(dto.schema, INPUTS_SCHEMA_ID);
    let json = dto.to_canonical_json_string().expect("json");
    let decoded = teburu_wire::runtime::InputValuesDocumentDto::from_json_str(&json)
        .expect("decode document");
    assert_eq!(decoded, dto);
    assert_eq!(decoded.named_inputs().expect("named"), named);
    assert_eq!(decoded.cell_inputs().expect("cells"), cells);

    let bad = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{},"cells":[{"sheet":"Sheet1","cell":"c1","value":{"kind":"empty"}}]}"#;
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(bad).is_err());

    let unknown = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{},"cells":[],"extra":1}"#;
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(unknown).is_err());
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

#[test]
fn validation_report_roundtrips_with_analysis_requests_and_summary() {
    let analysis = sample_error_analysis();
    let diagnostics = analysis.diagnostics.clone();
    let report = ValidationReport::build(
        ValidationMode::Full,
        ValidationPolicy::Lenient,
        diagnostics,
        Some(analysis),
        vec![InputRequest::new("ask", InputSpec::prompt("name", "Name"))],
        vec![CapabilityRequest::new(
            "fetch",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_owned(),
            },
        )],
    );
    let json = encode_validation_report_json(&report).expect("encode report");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(VALIDATION_SCHEMA_ID)
    );
    let decoded = decode_validation_report_json(&json).expect("decode report");
    assert_eq!(decoded, report);
    assert_eq!(
        encode_validation_report_json(&decoded).expect("re-encode"),
        json
    );
    let dto = ValidationReportDto::from_json_str(&json).expect("dto");
    assert_eq!(dto.to_report().expect("domain"), report);
    assert_eq!(
        decode_validation_report_json_bytes(json.as_bytes()).expect("bytes"),
        report
    );

    assert_eq!(dto.summary.errors, 1);
    assert_eq!(dto.summary.error_cells, 2);
    assert_eq!(dto.summary.root_cause_cells, 1);
}

#[test]
fn validation_report_tampered_derived_fields_and_newer_version_rejected() {
    let report = ValidationReport::build(
        ValidationMode::StaticOnly,
        ValidationPolicy::Strict,
        Vec::new(),
        None,
        Vec::new(),
        Vec::new(),
    );
    let json = encode_validation_report_json(&report).expect("encode");
    let tampered = json.replacen("\"ok\":true", "\"ok\":false", 1);
    assert_ne!(tampered, json);
    assert!(matches!(
        decode_validation_report_json(&tampered).expect_err("tampered"),
        RuntimeWireError::InvalidValue { .. }
    ));
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_validation_report_json(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let unknown = json.replacen("\"ok\":true", "\"ok\":true,\"surprise\":1", 1);
    assert!(decode_validation_report_json(&unknown).is_err());
}

#[test]
fn error_analysis_explanation_and_diagnostics_roundtrip() {
    let analysis = sample_error_analysis();
    let json = encode_error_analysis_json(&analysis).expect("encode analysis");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(ERROR_ANALYSIS_SCHEMA_ID)
    );
    let decoded = decode_error_analysis_json(&json).expect("decode analysis");
    assert_eq!(decoded, analysis);
    assert_eq!(
        encode_error_analysis_json(&decoded).expect("re-encode"),
        json
    );
    assert_eq!(
        decode_error_analysis_json_bytes(json.as_bytes()).expect("bytes"),
        analysis
    );

    let explanation = sample_error_explanation();
    let json = encode_error_explanation_json(&explanation).expect("encode explanation");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(ERROR_EXPLANATION_SCHEMA_ID)
    );
    let decoded = decode_error_explanation_json(&json).expect("decode explanation");
    assert_eq!(decoded, explanation);
    assert_eq!(
        encode_error_explanation_json(&decoded).expect("re-encode"),
        json
    );
    assert_eq!(
        decode_error_explanation_json_bytes(json.as_bytes()).expect("bytes"),
        explanation
    );

    let diagnostics = analysis.diagnostics.clone();
    let json = encode_diagnostics_json(&diagnostics).expect("encode diagnostics");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(DIAGNOSTICS_SCHEMA_ID)
    );
    assert_eq!(
        decode_diagnostics_json(&json).expect("decode diagnostics"),
        diagnostics
    );
    assert_eq!(
        decode_diagnostics_json_bytes(json.as_bytes()).expect("bytes"),
        diagnostics
    );
}

#[test]
fn codecs_fail_closed_on_garbage_truncated_and_limited_input() {
    let garbage = [
        "",
        "{",
        "[]",
        "null",
        "{\"schema\":1}",
        "{\"schema\":\"teburu.runtime.manifest.v1\"}",
        "{\"schema\":\"teburu.runtime.manifest.v1\",\"schema_version\":-1}",
        "{\"schema\":\"teburu.runtime.validation.v1\",\"schema_version\":1}",
    ];
    for input in garbage {
        assert!(decode_manifest_json(input).is_err(), "{input:?}");
        assert!(decode_input_spec_json(input).is_err(), "{input:?}");
        assert!(decode_validation_report_json(input).is_err(), "{input:?}");
        assert!(decode_session_export_json(input).is_err(), "{input:?}");
        assert!(decode_error_explanation_json(input).is_err(), "{input:?}");
    }
    let json = encode_manifest_json(&sample_manifest()).expect("encode");
    let tiny = RuntimeWireLimits {
        json: teburu_wire::JsonLimits {
            max_input_bytes: 10,
            max_depth: 128,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    let error =
        BindingManifestDto::from_json_str_with_limits(&json, &tiny).expect_err("limit exceeded");
    assert!(matches!(error, RuntimeWireError::Json { .. }));
    assert!(decode_manifest_json(&json[..json.len() / 2]).is_err());
}

#[test]
fn manifest_all_table_regions_and_target_kinds_roundtrip() {
    let mut manifest = BindingManifest::new();
    for (name, target) in [
        (
            "cell_input",
            BindingTarget::cell("Sheet1", "A1").expect("cell"),
        ),
        (
            "range_input",
            BindingTarget::range("Sheet1", "A1:B2").expect("range"),
        ),
        ("name_input", BindingTarget::defined_name("GlobalName")),
        (
            "sheet_name_input",
            BindingTarget::defined_name_on("Sheet1", "LocalName"),
        ),
        (
            "all_input",
            BindingTarget::table_region("Table1", TableRegionKind::All),
        ),
        (
            "headers_input",
            BindingTarget::table_region("Table1", TableRegionKind::Headers),
        ),
        (
            "totals_input",
            BindingTarget::table_region("Table1", TableRegionKind::Totals),
        ),
    ] {
        manifest.add_input(InputBinding::new(name, target, BindingType::Any));
    }
    let json = encode_manifest_json(&manifest).expect("encode");
    let decoded = decode_manifest_json(&json).expect("decode");
    assert_eq!(decoded, manifest);
    assert_eq!(encode_manifest_json(&decoded).expect("reencode"), json);
}

#[test]
fn manifest_invalid_type_shape_combinations_and_constraint_bounds_rejected() {
    let nested = BindingManifest::new().with_input(InputBinding::new(
        "bad",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::matrix(BindingType::matrix(BindingType::Number)),
    ));
    assert!(matches!(
        encode_manifest_json(&nested).expect_err("nested matrix"),
        RuntimeWireError::Validation { .. }
    ));
    let scalar_shape = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::range("Sheet1", "A1:B2").expect("target"),
            BindingType::matrix(BindingType::Number),
        )
        .with_shape(BindingShape::Scalar),
    );
    assert!(encode_manifest_json(&scalar_shape).is_err());
    let zero_dims = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::range("Sheet1", "A1:B2").expect("target"),
            BindingType::matrix(BindingType::Number),
        )
        .with_shape(BindingShape::matrix_of(0, 2)),
    );
    assert!(encode_manifest_json(&zero_dims).is_err());
    let bad_lengths = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Text,
        )
        .with_constraints(
            BindingConstraints::new()
                .with_min_length(10)
                .with_max_length(2),
        ),
    );
    assert!(encode_manifest_json(&bad_lengths).is_err());
    let empty_allowed = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Text,
        )
        .with_constraints(BindingConstraints::new().with_allowed_values([""])),
    );
    assert!(encode_manifest_json(&empty_allowed).is_err());
}

#[test]
fn protocol_invalid_capability_policies_urls_and_unknown_variants_rejected() {
    let bad_http = CapabilityRequest::new(
        "fetch",
        CapabilityKind::Http(HttpRequestSpec::get("ftp://example.com/file")),
    );
    assert!(matches!(
        encode_capability_request_json(&bad_http).expect_err("ftp url"),
        RuntimeWireError::InvalidValue { .. }
    ));
    let zero_timeout = CapabilityRequest::new(
        "fetch",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com").with_timeout_ms(0)),
    );
    assert!(encode_capability_request_json(&zero_timeout).is_err());
    let mut empty_allow = CapabilityRequest::new(
        "vfs",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/a".to_owned(),
        }),
    );
    empty_allow.policy.allowlist = vec!["  ".to_owned()];
    assert!(encode_capability_request_json(&empty_allow).is_err());
    let mut zero_max = CapabilityRequest::new(
        "vfs",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/a".to_owned(),
        }),
    );
    zero_max.policy.max_bytes = Some(0);
    assert!(encode_capability_request_json(&zero_max).is_err());

    let unknown_cap_kind = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"id":"x","kind":{"kind":"teleport"},"policy":{"allowlist":[],"require_consent":true,"max_bytes":null,"timeout_ms":null,"allow_redirects":false},"description":"","origin":null}}"#;
    assert!(decode_capability_request_json(unknown_cap_kind).is_err());

    let valid = encode_capability_request_json(&CapabilityRequest::new(
        "env",
        CapabilityKind::EnvironmentLookup {
            name: "MODE".to_owned(),
        },
    ))
    .expect("encode valid");
    let unknown_field = valid.replacen("\"origin\":null", "\"origin\":null,\"extra\":1", 1);
    assert!(decode_capability_request_json(&unknown_field).is_err());
    let newer = valid.replacen("\"schema_version\":1", "\"schema_version\":3", 1);
    assert!(matches!(
        decode_capability_request_json(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 3, .. }
    ));
}

#[test]
fn protocol_message_event_severities_and_invalid_form_definitions() {
    for (event, severity) in [
        (MessageEvent::info("i"), "info"),
        (MessageEvent::warning("w"), "warning"),
        (MessageEvent::error("e"), "error"),
    ] {
        let json = encode_message_event_json(&event).expect("encode message");
        assert!(json.contains(&format!("\"severity\":\"{severity}\"")));
        assert_eq!(decode_message_event_json(&json).expect("decode"), event);
    }
    let bad_message = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"title":null,"text":"x","buttons":[],"icon":"none","severity":"fatal","render_hint":null}}"#;
    assert!(decode_message_event_json(bad_message).is_err());

    let bad_form = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"title":"F","description":"","fields":[{"name":"a","label":"A","value_type":{"kind":"matrix","element":{"kind":"number"}},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"required":true,"default":null,"options":[],"multiline":false,"description":""}],"submit_label":"Submit","cancel_label":"Cancel"}}"#;
    assert!(decode_form_spec_json(bad_form).is_err());
}

#[test]
fn session_export_and_snapshot_reject_unknown_fields_newer_versions_and_invalid_values() {
    let mut runtime = quote_runtime();
    runtime.recalculate().expect("recalc");
    let json = encode_session_snapshot_json(&runtime).expect("snapshot");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_session_snapshot_json(&newer).expect_err("newer snapshot"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let unknown = json.replacen('{', "{\"extra\":1,", 1);
    assert!(decode_session_snapshot_json(&unknown).is_err());
    let bad_cell = r#"{"schema":"teburu.runtime.session-snapshot.v1","schema_version":1,"state":"ready","base_revision":0,"working_revision":0,"recalc_generation":0,"dirty":true,"inputs":{},"direct_inputs":[{"sheet_id":"bad","cell":"a1","value":{"kind":"empty"}}],"outputs":null,"pending_inputs":[],"pending_capabilities":[],"messages":[],"workflow_outputs":{},"diagnostics":[],"error_analysis":null}"#;
    assert!(decode_session_snapshot_json(bad_cell).is_err());

    let export = SessionExport {
        state: SessionState::Ready,
        inputs: BTreeMap::new(),
        outputs: BTreeMap::new(),
        pending_inputs: Vec::new(),
        pending_capabilities: Vec::new(),
        messages: Vec::new(),
        workflow_outputs: BTreeMap::new(),
        diagnostics: Vec::new(),
        base_revision: Revision::new(0),
        working_revision: Revision::new(0),
        dirty: false,
    };
    let export_json = encode_session_export_json(&export).expect("export");
    let with_output = export_json.replacen(
        "\"outputs\":{}",
        "\"outputs\":{\"bad\":{\"kind\":\"error\",\"value\":\"#NOPE\"}}",
        1,
    );
    assert!(decode_session_export_json(&with_output).is_err());
    let newer = export_json.replacen("\"schema_version\":1", "\"schema_version\":9", 1);
    assert!(decode_session_export_json(&newer).is_err());
}

#[test]
fn session_summary_validation_rejects_inconsistent_counts_and_waiting_states() {
    let mut summary = SessionSummaryDto {
        schema: SESSION_SUMMARY_SCHEMA_ID.to_owned(),
        schema_version: 1,
        state: teburu_wire::runtime::SessionStateDto::Ready,
        base_revision: 1,
        working_revision: 2,
        recalc_generation: 3,
        dirty: false,
        input_count: 0,
        output_count: 0,
        pending_input_count: 0,
        pending_capability_count: 0,
        message_count: 0,
        workflow_output_count: 0,
        diagnostic_count: 0,
        error_count: 0,
        warning_count: 0,
    };
    summary.to_canonical_json_string().expect("valid summary");
    summary.state = teburu_wire::runtime::SessionStateDto::InputRequired;
    assert!(summary.validate().is_err());
    summary.pending_input_count = 1;
    summary.to_canonical_json_string().expect("valid waiting");
    summary.error_count = 2;
    summary.diagnostic_count = 1;
    assert!(summary.validate().is_err());
    summary.warning_count = 2;
    assert!(summary.validate().is_err());
    summary.schema_version = 2;
    assert!(matches!(
        summary.to_canonical_json_string().expect_err("version"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
}

#[test]
fn validation_report_static_mode_and_inconsistent_summary_rejected() {
    let report = ValidationReport::build(
        ValidationMode::StaticOnly,
        ValidationPolicy::Strict,
        vec![Diagnostic::warning(
            "TB-LINT-001",
            DiagnosticCategory::Validation,
            "empty reference",
            DiagnosticLocation::sheet_cell("Sheet1", addr("A1")),
        )],
        None,
        Vec::new(),
        Vec::new(),
    );
    let json = encode_validation_report_json(&report).expect("report");
    let decoded = decode_validation_report_json(&json).expect("decode");
    assert_eq!(decoded, report);
    assert_eq!(decoded.summary.warnings, 1);
    let bad_summary = json.replacen("\"warnings\":1", "\"warnings\":0", 1);
    assert!(matches!(
        decode_validation_report_json(&bad_summary).expect_err("summary mismatch"),
        RuntimeWireError::InvalidValue { .. }
    ));
}

#[test]
fn error_explanation_and_diagnostics_reject_bad_error_literals_and_unknown_fields() {
    let explanation = sample_error_explanation();
    let json = encode_error_explanation_json(&explanation).expect("encode");
    let bad_error = json.replacen("#DIV/0!", "#NOPE!", 1);
    assert!(decode_error_explanation_json(&bad_error).is_err());
    let unknown = json.replacen("\"notes\":", "\"extra\":true,\"notes\":", 1);
    assert!(decode_error_explanation_json(&unknown).is_err());

    let diagnostics = sample_error_analysis().diagnostics;
    let json = encode_diagnostics_json(&diagnostics).expect("encode diagnostics");
    let unknown = json.replacen("\"diagnostics\":", "\"extra\":1,\"diagnostics\":", 1);
    assert!(decode_diagnostics_json(&unknown).is_err());
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_diagnostics_json(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let bad_category = json.replacen("\"category\":\"runtime\"", "\"category\":\"madeup\"", 1);
    assert!(decode_diagnostics_json(&bad_category).is_err());
}

#[test]
fn runtime_wire_limits_enforce_base64_and_json_depth() {
    let blob = InputValue::Blob(BlobValue::new("x.bin", vec![1, 2, 3, 4, 5, 6]));
    let json = encode_input_value_json(&blob).expect("blob json");
    let limits = RuntimeWireLimits {
        base64: teburu_wire::Base64Limits {
            max_encoded_bytes: 4,
            max_decoded_bytes: 2,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    let value = parse_str(&json, &limits.json).expect("parse");
    let payload = value
        .as_object()
        .and_then(|object| object.get("payload"))
        .cloned()
        .expect("payload");
    let dto: InputValueDto = serde_json::from_value(payload).expect("deserialize dto");
    assert!(matches!(
        dto.to_input_value_with_limits(&limits)
            .expect_err("base64 limit"),
        RuntimeWireError::Base64 { .. }
    ));
    let shallow = RuntimeWireLimits {
        json: teburu_wire::JsonLimits {
            max_input_bytes: 1024 * 1024,
            max_depth: 1,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    assert!(matches!(
        BindingManifestDto::from_json_str_with_limits(
            &encode_manifest_json(&sample_manifest()).expect("manifest"),
            &shallow
        )
        .expect_err("depth"),
        RuntimeWireError::Json { .. }
    ));
}

#[test]
fn input_values_document_newer_version_and_bad_values_rejected() {
    let dto = teburu_wire::runtime::InputValuesDocumentDto::from_inputs(
        &BTreeMap::from([("x".to_owned(), InputValue::Integer(1))]),
        &[],
    )
    .expect("doc");
    let json = dto.to_canonical_json_string().expect("json");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        teburu_wire::runtime::InputValuesDocumentDto::from_json_str(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let wrong_kind = json.replacen(
        "\"x\":{\"kind\":\"integer\",\"value\":1}",
        "\"x\":{\"kind\":\"blob\",\"name\":\"b\",\"media_type\":null,\"data_base64\":\"!!!!\"}",
        1,
    );
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(&wrong_kind).is_err());
    let matrix_mismatch = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"x":{"kind":"matrix","rows":2,"cols":2,"values":[{"kind":"empty"}]}}}"#;
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(matrix_mismatch).is_err());
}
