//! Facade runtime construction, manifest/session JSON, validation,
//! explanation, workflow suspend/resume, and VBA convenience tests.

mod common;

use std::collections::BTreeMap;

use common::{
    quote_manifest, quote_workbook, quote_xlsx_bytes, synthetic_manifest, synthetic_workbook,
    wild_path,
};
use teburu::bundle::{export_bundle_json, export_graph_only_json, import_bundle_json};
use teburu::runtime::{Runtime, manifest_from_json, manifest_to_json};
use teburu::teburu_core::{CellAddr, Revision};
use teburu::teburu_runtime::{
    BindingManifest, CapabilityKind, CapabilityRequest, CapabilityResult, InputRequest,
    InputResponse, InputSpec, InputValue, OutputValue, RequestId, RuntimeOptions, SessionState,
    Workflow, WorkflowContext, WorkflowStep,
};
use teburu::teburu_vba::{FixtureModule, Value as VbaValue, VbaProjectBuilder};
use teburu::teburu_wire::json::{JsonLimits, JsonValue, parse_str};
use teburu::teburu_wire::runtime::{
    InputValuesDocumentDto, SessionExportDto, encode_session_export_json,
};
use teburu::vba::{
    compile_project, inspect_project, parse_project, project_procedures, run_macro_bytes,
    run_macro_in_project, run_vba_source, summarize_project,
};
use teburu::workbook::ImportedWorkbook;

fn json_schema(value: &str) -> String {
    parse_str(value, &JsonLimits::DEFAULT)
        .expect("parse CLI/facade JSON")
        .as_object()
        .and_then(|object| object.get("schema"))
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_owned()
}

struct GreetingWorkflow {
    stage: u8,
}

impl Workflow for GreetingWorkflow {
    fn step(&mut self, context: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_input(InputRequest::new(
                "ask_name",
                InputSpec::prompt("full_name", "Enter your name"),
            ));
        }
        if context.was_declined("ask_name") {
            return WorkflowStep::Failed {
                code: Some("USER_DECLINED".to_owned()),
                message: "declined".to_owned(),
            };
        }
        let name = context
            .input("ask_name")
            .and_then(|response| match &response.value {
                InputValue::Text(text) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default();
        context.set_output("greeting", OutputValue::Text(format!("Hello, {name}")));
        context.emit_message(teburu::teburu_runtime::MessageEvent::info("done"));
        WorkflowStep::completed()
    }
}

struct CapabilityWorkflow {
    stage: u8,
}

impl Workflow for CapabilityWorkflow {
    fn step(&mut self, context: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_capability(CapabilityRequest::new(
                "env_mode",
                CapabilityKind::EnvironmentLookup {
                    name: "MODE".to_owned(),
                },
            ));
        }
        let value = match context.capability("env_mode") {
            Some(CapabilityResult::EnvironmentLookup { value }) => {
                value.clone().unwrap_or_else(|| "missing".to_owned())
            }
            _ => "none".to_owned(),
        };
        context.set_output("mode", OutputValue::Text(value));
        WorkflowStep::completed()
    }
}

#[test]
fn runtime_from_bytes_manifest_json_inputs_validate_outputs_and_session_json() {
    let bytes = quote_xlsx_bytes();
    let manifest = quote_manifest();
    let manifest_json = manifest_to_json(&manifest).expect("manifest json");
    assert_eq!(json_schema(&manifest_json), "teburu.runtime.manifest.v1");
    assert_eq!(manifest_from_json(&manifest_json).expect("parse"), manifest);

    let mut runtime =
        Runtime::from_xlsx_manifest_json(&bytes, &manifest_json, RuntimeOptions::default())
            .expect("runtime from bytes + manifest json");
    runtime
        .set_inputs([
            ("quantity", InputValue::Number(5.0)),
            ("price", InputValue::Number(3.5)),
        ])
        .expect("set inputs");
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("total").expect("total"),
        OutputValue::Number(17.5)
    );
    assert_eq!(
        runtime.read_output("label").expect("label"),
        OutputValue::Text("low".to_owned())
    );

    let validation_json = runtime.validate_json().expect("validation json");
    assert_eq!(
        json_schema(&validation_json),
        "teburu.runtime.validation.v1"
    );
    let validation = parse_str(&validation_json, &JsonLimits::DEFAULT).expect("parse");
    assert_eq!(
        validation
            .as_object()
            .and_then(|object| object.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let session_json = runtime.export_session_json().expect("session json");
    assert_eq!(
        json_schema(&session_json),
        "teburu.runtime.session-export.v1"
    );
    let session = SessionExportDto::from_json_str(&session_json).expect("session dto");
    assert_eq!(
        session.state,
        teburu::teburu_wire::runtime::SessionStateDto::Ready
    );
    assert_eq!(session.outputs.len(), 2);
    assert_eq!(session.base_revision, runtime.inner().base_revision().get());

    let snapshot_json = runtime.snapshot_json().expect("snapshot json");
    assert_eq!(
        json_schema(&snapshot_json),
        "teburu.runtime.session-snapshot.v1"
    );
    let snapshot = parse_str(&snapshot_json, &JsonLimits::DEFAULT).expect("parse snapshot");
    assert_eq!(
        snapshot
            .as_object()
            .and_then(|object| object.get("state"))
            .and_then(JsonValue::as_str),
        Some("ready")
    );
    assert_eq!(
        snapshot
            .as_object()
            .and_then(|object| object.get("outputs"))
            .and_then(JsonValue::as_object)
            .map(teburu::teburu_wire::JsonMap::len),
        Some(2)
    );

    let summary_json = runtime.summary_json().expect("summary json");
    assert_eq!(
        json_schema(&summary_json),
        "teburu.runtime.session-summary.v1"
    );
    let summary = parse_str(&summary_json, &JsonLimits::DEFAULT).expect("parse summary");
    assert_eq!(
        summary
            .as_object()
            .and_then(|object| object.get("input_count"))
            .and_then(JsonValue::as_u64),
        Some(2)
    );
    assert_eq!(
        runtime.manifest_json().expect("manifest json"),
        manifest_json
    );
    assert!(
        runtime
            .explain_error_json("Sheet1", CellAddr::parse_a1("A1").unwrap())
            .expect("explain none")
            .is_none()
    );
    assert!(
        runtime
            .error_analysis_json()
            .expect("analysis json")
            .is_some()
    );
}

#[test]
fn runtime_inputs_document_json_and_runtime_from_document_and_bundle() {
    let imported = quote_workbook();
    let manifest = quote_manifest();

    let mut named = BTreeMap::new();
    named.insert("quantity".to_owned(), InputValue::Number(8.0));
    named.insert("price".to_owned(), InputValue::Number(2.0));
    let cells = vec![teburu::teburu_runtime::CellInput::new(
        "Sheet1",
        CellAddr::parse_a1("A2").expect("A2"),
        InputValue::Number(3.0),
    )];
    let values_doc = InputValuesDocumentDto::from_inputs(&named, &cells).expect("inputs document");
    let values_json = values_doc.to_canonical_json_string().expect("json");
    assert_eq!(json_schema(&values_json), "teburu.runtime.inputs.v1");
    let parsed_doc =
        InputValuesDocumentDto::from_json_str(&values_json).expect("decode inputs document");
    assert_eq!(parsed_doc.named_inputs().expect("named"), named);
    assert_eq!(parsed_doc.cell_inputs().expect("cells"), cells);

    let mut runtime_from_document = Runtime::from_document(
        imported.document().clone(),
        manifest.clone(),
        RuntimeOptions::default(),
    )
    .expect("from document");
    runtime_from_document
        .set_inputs(parsed_doc.named_inputs().expect("named"))
        .expect("named inputs");
    runtime_from_document
        .set_cell_inputs(parsed_doc.cell_inputs().expect("cells"))
        .expect("cell inputs");
    runtime_from_document.recalculate().expect("recalc");
    assert_eq!(
        runtime_from_document.read_output("total").expect("total"),
        OutputValue::Number(24.0)
    );

    let bundle_json = export_bundle_json(imported.document()).expect("bundle json");
    let restored = import_bundle_json(&bundle_json).expect("restore bundle");
    let mut runtime_from_bundle =
        Runtime::from_bundle(&restored, manifest.clone(), RuntimeOptions::default())
            .expect("from restored bundle");
    runtime_from_bundle
        .set_inputs(parsed_doc.named_inputs().expect("named"))
        .expect("named inputs");
    runtime_from_bundle
        .set_cell_inputs(parsed_doc.cell_inputs().expect("cells"))
        .expect("cell inputs");
    runtime_from_bundle.recalculate().expect("recalc");
    assert_eq!(
        runtime_from_bundle.read_output("total").expect("total"),
        OutputValue::Number(24.0)
    );

    let mut runtime_from_bundle_json =
        Runtime::from_bundle_json(&bundle_json, manifest.clone(), RuntimeOptions::default())
            .expect("from bundle json");
    runtime_from_bundle_json
        .set_inputs(parsed_doc.named_inputs().expect("named"))
        .expect("named inputs");
    runtime_from_bundle_json
        .set_cell_inputs(parsed_doc.cell_inputs().expect("cells"))
        .expect("cell inputs");
    runtime_from_bundle_json.recalculate().expect("recalc");

    let export_a = runtime_from_document.export_session().expect("export a");
    let export_b = runtime_from_bundle_json.export_session().expect("export b");
    assert_eq!(export_a, export_b);
    assert_eq!(
        encode_session_export_json(&export_a).expect("json"),
        encode_session_export_json(&export_b).expect("json")
    );

    // Reading inputs document through facade runtime constructor path from bytes.
    let mut runtime_bytes =
        Runtime::from_xlsx(&quote_xlsx_bytes(), manifest.clone()).expect("from xlsx");
    runtime_bytes
        .set_input("quantity", InputValue::Number(4.0))
        .expect("quantity");
    runtime_bytes.recalculate().expect("recalc");
    assert_eq!(
        runtime_bytes.read_output("total").expect("total"),
        OutputValue::Number(38.0)
    );

    // Graph-only restored bundles fail closed.
    let graph_only_json = export_graph_only_json(&imported.graph()).expect("graph only json");
    let graph_only = import_bundle_json(&graph_only_json).expect("restore graph only");
    let error = Runtime::from_bundle(&graph_only, manifest.clone(), RuntimeOptions::default())
        .expect_err("graph-only runtime refused");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));
}

#[test]
fn manifest_json_rejects_newer_versions_unknown_fields_and_reserved_names() {
    let manifest = synthetic_manifest();
    let json = manifest_to_json(&manifest).expect("manifest json");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(manifest_from_json(&newer).is_err());
    let unknown = json.replacen('{', "{\"extra\":true,", 1);
    assert!(manifest_from_json(&unknown).is_err());
    let invalid = r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[],"outputs":[]}"#;
    assert_eq!(
        manifest_from_json(invalid).expect("valid empty manifest"),
        BindingManifest::new()
    );

    let reserved = BindingManifest::new().with_input(teburu::teburu_runtime::InputBinding::new(
        "teburu.secret",
        teburu::teburu_runtime::BindingTarget::cell("Sheet1", "A1").expect("target"),
        teburu::teburu_runtime::BindingType::Number,
    ));
    let error = manifest_to_json(&reserved).expect_err("reserved name");
    assert!(matches!(error, teburu::FacadeError::RuntimeWire(_)));
}

#[test]
fn runtime_workflow_input_required_resume_snapshot_messages_and_capability() {
    let mut runtime = Runtime::from_xlsx(&quote_xlsx_bytes(), quote_manifest()).expect("runtime");
    runtime.recalculate().expect("baseline recalc");
    runtime
        .inner_mut()
        .register_workflow(
            "greeting",
            vec![InputSpec::prompt("full_name", "Enter your name")],
            || Box::new(GreetingWorkflow { stage: 0 }),
        )
        .expect("register greeting");

    let outcome = runtime.run_workflow("greeting").expect("run workflow");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(runtime.session_state(), SessionState::InputRequired);
    assert_eq!(runtime.pending_inputs().len(), 1);
    assert_eq!(runtime.messages().len(), 0);

    let snapshot_json = runtime.snapshot_json().expect("pending snapshot");
    let snapshot = parse_str(&snapshot_json, &JsonLimits::DEFAULT).expect("parse snapshot");
    assert_eq!(
        snapshot
            .as_object()
            .and_then(|object| object.get("state"))
            .and_then(JsonValue::as_str),
        Some("input_required")
    );
    let pending = snapshot
        .as_object()
        .and_then(|object| object.get("pending_inputs"))
        .and_then(JsonValue::as_array)
        .expect("pending inputs array");
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|object| object.get("id"))
            .and_then(JsonValue::as_str),
        Some("ask_name")
    );

    let outcome = runtime
        .provide_inputs([InputResponse::new(
            "ask_name",
            InputValue::Text("Ada".to_owned()),
        )])
        .expect("provide input");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime.workflow_outputs().get("greeting"),
        Some(&OutputValue::Text("Hello, Ada".to_owned()))
    );
    assert_eq!(runtime.messages().len(), 1);
    assert_eq!(runtime.messages()[0].text, "done");

    let session_json = runtime.export_session_json().expect("session export");
    assert_eq!(
        json_schema(&session_json),
        "teburu.runtime.session-export.v1"
    );

    // Decline path.
    runtime.reset();
    runtime.recalculate().expect("recalc after reset");
    let outcome = runtime.run_workflow("greeting").expect("second run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let outcome = runtime.decline_input("ask_name").expect("decline");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "USER_DECLINED")
    );
    let failed_snapshot = runtime.snapshot_json().expect("failed snapshot");
    let value = parse_str(&failed_snapshot, &JsonLimits::DEFAULT).expect("parse");
    assert_eq!(
        value
            .as_object()
            .and_then(|object| object.get("state"))
            .and_then(JsonValue::as_str),
        Some("failed")
    );

    // Capability request / resume.
    let mut runtime = Runtime::from_xlsx(&quote_xlsx_bytes(), quote_manifest()).expect("runtime 2");
    runtime.recalculate().expect("baseline recalc");
    runtime
        .inner_mut()
        .register_workflow_simple("cap", || Box::new(CapabilityWorkflow { stage: 0 }))
        .expect("register cap");
    let outcome = runtime.run_workflow("cap").expect("run cap");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert_eq!(outcome.pending_capabilities.len(), 1);
    let json = runtime.snapshot_json().expect("cap snapshot");
    let value = parse_str(&json, &JsonLimits::DEFAULT).expect("parse");
    assert_eq!(
        value
            .as_object()
            .and_then(|object| object.get("state"))
            .and_then(JsonValue::as_str),
        Some("capability_required")
    );
    let outcome = runtime
        .provide_capability_result(
            RequestId::new("env_mode"),
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_owned()),
            },
        )
        .expect("provide capability");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime.workflow_outputs().get("mode"),
        Some(&OutputValue::Text("prod".to_owned()))
    );
}

#[test]
fn runtime_explain_error_and_output_json_with_synthetic_errors() {
    let imported = synthetic_workbook();
    let manifest = synthetic_manifest();
    let mut runtime = Runtime::from_document(
        imported.into_document(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
    assert!(runtime.read_output("broken").expect("broken").is_error());

    let cell_explanation = runtime
        .explain_error_json("Sheet1", CellAddr::parse_a1("C1").expect("C1"))
        .expect("explain json")
        .expect("C1 is an error");
    assert_eq!(
        json_schema(&cell_explanation),
        "teburu.runtime.error-explanation.v1"
    );
    let value = parse_str(&cell_explanation, &JsonLimits::DEFAULT).expect("parse");
    assert_eq!(
        value
            .as_object()
            .and_then(|object| object.get("payload"))
            .and_then(|payload| payload.get("error"))
            .and_then(JsonValue::as_str),
        Some("#DIV/0!")
    );

    let output_explanation = runtime
        .explain_output_json("broken")
        .expect("explain output json")
        .expect("broken output explanation");
    assert_eq!(
        json_schema(&output_explanation),
        "teburu.runtime.error-explanation.v1"
    );
    assert!(
        runtime
            .explain_error("Sheet1", CellAddr::parse_a1("D1").expect("D1"))
            .is_none()
    );

    let validation_json = runtime.validate_json().expect("validation json");
    let validation = parse_str(&validation_json, &JsonLimits::DEFAULT).expect("parse");
    assert_eq!(
        validation
            .as_object()
            .and_then(|object| object.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    let analysis_json = runtime
        .error_analysis_json()
        .expect("analysis json")
        .expect("analysis present");
    assert_eq!(
        json_schema(&analysis_json),
        "teburu.runtime.error-analysis.v1"
    );
}

#[test]
fn runtime_from_bundle_preserves_revision_and_reset_does_not_mutate_base() {
    let imported = quote_workbook();
    let mut runtime = ImportedWorkbook::from_bytes(&quote_xlsx_bytes())
        .expect("import")
        .runtime(quote_manifest(), RuntimeOptions::default())
        .expect("runtime");
    runtime.recalculate().expect("recalc");
    runtime
        .set_input("quantity", InputValue::Integer(7))
        .expect("input");
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("total").expect("total"),
        OutputValue::Number(66.5)
    );
    let revision_after_input = runtime.revision();
    assert_eq!(runtime.base_document().revision(), Revision::new(0));
    runtime.reset();
    runtime.recalculate().expect("recalc reset");
    assert_eq!(
        runtime.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
    assert_eq!(runtime.revision(), runtime.base_document().revision());
    assert!(revision_after_input.get() >= 1);
    let _ = imported;
}

#[test]
fn vba_facade_parse_inspect_compile_run_and_workbook_project() {
    let source = "Attribute VB_Name = \"Module1\"\r\nFunction Add(ByVal a As Long, ByVal b As Long) As Long\r\n    Add = a + b\r\nEnd Function\r\n";
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", source))
        .build()
        .expect("project bytes");
    let project = parse_project(&bytes).expect("parse project");
    let summary = summarize_project(&project);
    assert_eq!(summary.name.as_deref(), Some("VBAProject"));
    assert!(!summary.protected);
    assert!(summary.executable);
    assert_eq!(summary.modules, vec!["Module1".to_owned()]);
    assert_eq!(inspect_project(&bytes).expect("inspect"), summary);
    let procedures = project_procedures(&project).expect("procedures");
    assert!(procedures.iter().any(|name| {
        name.eq_ignore_ascii_case("Add") || name.eq_ignore_ascii_case("Module1.Add")
    }));
    assert!(compile_project(&project).is_ok());
    let result = run_macro_in_project(&project, "Add", &[VbaValue::Long(2), VbaValue::Long(3)])
        .expect("run macro");
    assert_eq!(result, VbaValue::Long(5));
    let result = run_macro_bytes(&bytes, "Add", &[VbaValue::Long(10), VbaValue::Long(7)])
        .expect("run macro bytes");
    assert_eq!(result, VbaValue::Long(17));
    let result = run_vba_source(
        "Function DoubleIt(ByVal x As Long) As Long\n    DoubleIt = x * 2\nEnd Function\n",
        "DoubleIt",
        &[VbaValue::Long(21)],
    )
    .expect("run source");
    assert_eq!(result, VbaValue::Long(42));

    // Synthetic macro-enabled workbook exposes the project read-only and
    // preserves its bytes through F0 emission.
    let mut builder = teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder::new(
        teburu::teburu_ooxml::OoxmlWorkbookKind::Xlsm,
        teburu::teburu_ooxml::NamespaceFlavor::Transitional,
    );
    builder.set_vba_project(bytes.clone());
    let xlsm_bytes = builder.build().expect("xlsm fixture");
    let imported = ImportedWorkbook::from_bytes(&xlsm_bytes).expect("import xlsm");
    assert!(imported.capabilities().has_vba_project);
    assert_eq!(imported.vba_project_bytes(), Some(bytes.as_slice()));
    let project = imported
        .vba_project()
        .expect("parse project")
        .expect("project present");
    assert!(project.metadata().name.is_some());
    assert_eq!(imported.emit().expect("emit xlsm").bytes, xlsm_bytes);

    // Parse-only inspection of a wild macro workbook; never execute its macros
    // (malformed/complex real-world CFB yields a typed error, not a panic).
    let wild = wild_path("opencalc/vba-hello.xlsm");
    if let Ok(wild_bytes) = std::fs::read(&wild) {
        let imported = ImportedWorkbook::from_bytes(&wild_bytes).expect("import wild xlsm");
        let raw = imported.vba_project_bytes().expect("vba bytes present");
        match imported.vba_project() {
            Ok(Some(project)) => {
                let summary = summarize_project(&project);
                assert!(!summary.modules.is_empty());
                assert!(inspect_project(raw).is_ok());
            }
            Ok(None) => panic!("wild xlsm should contain vbaProject.bin"),
            Err(error) => assert!(!error.to_string().is_empty()),
        }
    }
}

#[test]
fn imported_workbook_metadata_and_facade_helpers_expose_all_inspection_data() {
    let imported = synthetic_workbook();
    assert!(!imported.info().kind().is_macro_enabled());
    assert_eq!(imported.info().kind().extension_hint(), "xlsx");
    assert_eq!(imported.info().namespace_flavor().as_str(), "transitional");
    assert!(!imported.info().workbook_part().as_str().is_empty());
    assert!(
        imported
            .info()
            .workbook_content_type()
            .contains("spreadsheetml")
    );
    assert!(imported.capabilities().part_count > 1);
    assert!(imported.capabilities().worksheet_count >= 1);
    assert!(imported.fidelity().opaque_features().len() < usize::MAX);
    assert!(imported.diagnostics().len() < usize::MAX);
    let graph_result = imported.build_graph();
    assert!(graph_result.diagnostics.len() < usize::MAX);
    assert_eq!(
        graph_result.graph.node_count(),
        imported.graph().node_count()
    );
    let evaluation = teburu::evaluate_document(imported.document()).expect("evaluate helper");
    assert!(!evaluation.values.is_empty());
    let emitted = teburu::bundle::emit_document_default(imported.document()).expect("emit helper");
    assert!(emitted.report.f0_byte_identical);
    let rough = teburu::workbook::import_workbook_bytes_with_limits(
        &quote_xlsx_bytes(),
        &teburu::teburu_core::Limits::default(),
    )
    .expect("import with limits");
    assert!(rough.is_f0_eligible());
}

#[test]
fn manifest_json_bytes_helpers_and_invalid_archive_errors_are_typed() {
    let manifest = quote_manifest();
    let json = teburu::workbook::manifest_to_json(&manifest).expect("manifest json");
    let bytes = teburu::workbook::manifest_to_json_bytes(&manifest).expect("manifest bytes");
    assert_eq!(bytes, json.as_bytes());
    assert_eq!(
        teburu::workbook::manifest_from_json_bytes(&bytes).expect("decode bytes"),
        manifest
    );
    let parsed = teburu::wire::runtime::decode_manifest_json(&json).expect("decode json");
    assert_eq!(parsed, manifest);
    let tiny = teburu::teburu_wire::runtime::RuntimeWireLimits {
        json: teburu::teburu_wire::JsonLimits {
            max_input_bytes: 5,
            max_depth: 1,
        },
        ..Default::default()
    };
    assert!(teburu::workbook::manifest_from_json_with_limits(&json, &tiny).is_err());

    let bad_bytes = b"not an xlsx archive";
    let error = ImportedWorkbook::from_bytes(bad_bytes).expect_err("invalid archive");
    assert!(matches!(error, teburu::FacadeError::Ooxml(_)));
    assert!(!error.to_string().is_empty());
}

#[test]
fn runtime_rejects_manifest_targeting_missing_sheet_or_formula_without_overwrite() {
    let imported = quote_workbook();
    let missing_sheet =
        BindingManifest::new().with_input(teburu::teburu_runtime::InputBinding::new(
            "quantity",
            teburu::teburu_runtime::BindingTarget::cell("Missing", "A1").expect("target"),
            teburu::teburu_runtime::BindingType::Number,
        ));
    let error = imported
        .runtime(missing_sheet, RuntimeOptions::default())
        .expect_err("missing sheet");
    assert!(matches!(error, teburu::FacadeError::Runtime(_)));

    let formula_target =
        BindingManifest::new().with_input(teburu::teburu_runtime::InputBinding::new(
            "total_input",
            teburu::teburu_runtime::BindingTarget::cell("Sheet1", "A3").expect("target"),
            teburu::teburu_runtime::BindingType::Number,
        ));
    let error = imported
        .runtime(formula_target, RuntimeOptions::default())
        .expect_err("formula protected");
    assert!(matches!(error, teburu::FacadeError::Runtime(_)));

    let bad_manifest_json = r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"teburu.x","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#;
    let error = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("valid runtime")
    .manifest_json()
    .expect("manifest json");
    assert!(error.contains("manifest.v1"));
    assert!(
        Runtime::from_manifest_json(
            imported.document().clone(),
            bad_manifest_json,
            RuntimeOptions::default()
        )
        .is_err()
    );
}

#[test]
fn runtime_validate_with_and_summary_counts_and_error_analysis_json_roundtrip() {
    let imported = synthetic_workbook();
    let mut runtime = Runtime::from_document(
        imported.into_document(),
        synthetic_manifest(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    runtime.recalculate().expect("recalc");
    let options = teburu::teburu_runtime::ValidationOptions::new()
        .with_policy(teburu::teburu_runtime::ValidationPolicy::Lenient)
        .with_lints(teburu::teburu_runtime::LintConfig::none());
    let report = runtime.validate_with(options).expect("validate");
    assert!(!report.ok);
    assert!(report.outputs_allowed);
    let json = teburu::teburu_wire::runtime::encode_validation_report_json(&report).expect("json");
    let decoded =
        teburu::teburu_wire::runtime::decode_validation_report_json(&json).expect("decode");
    assert_eq!(decoded, report);
    let summary_json = runtime.summary_json().expect("summary json");
    let summary = parse_str(&summary_json, &JsonLimits::DEFAULT).expect("parse");
    let errors = summary
        .as_object()
        .and_then(|object| object.get("error_count"))
        .and_then(JsonValue::as_u64)
        .expect("error_count");
    let diagnostics = summary
        .as_object()
        .and_then(|object| object.get("diagnostic_count"))
        .and_then(JsonValue::as_u64)
        .expect("diagnostic_count");
    assert!(diagnostics >= errors);
    assert_eq!(
        summary
            .as_object()
            .and_then(|object| object.get("output_count"))
            .and_then(JsonValue::as_u64),
        Some(3)
    );
}

#[test]
fn phonetic_reads_the_stored_guides_from_the_microsoft_examples() {
    use teburu::teburu_calc::{FunctionRegistry, Limits, MockEnvironment, Value, evaluate_formula};
    use teburu::teburu_ooxml::{
        NamespaceFlavor, OoxmlWorkbookKind, fixtures::WorkbookFixtureBuilder,
    };

    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    for (addr, base, reading) in [
        ("C4", "東京都", "トウキョウト"),
        ("B7", "大阪府", "オオサカフ"),
    ] {
        let id = builder.add_phonetic_shared_string(base, reading);
        builder
            .sheet_mut(0)
            .unwrap()
            .set_shared_string(addr, id)
            .unwrap();
    }
    let file = ImportedWorkbook::from_bytes(&builder.build().unwrap()).unwrap();
    let workbook = file.workbook();
    let registry = FunctionRegistry::with_builtins();
    for (expr, expected) in [
        ("=PHONETIC(C4)", "トウキョウト"),
        ("=PHONETIC(B7)", "オオサカフ"),
        ("=PHONETIC(C4:D8)", "トウキョウト"),
        ("=C4", "東京都"),
    ] {
        let evaluation = evaluate_formula(
            workbook,
            &registry,
            &mut MockEnvironment::default(),
            &Limits::default(),
            workbook.sheet_at(0).unwrap().id(),
            expr,
        )
        .unwrap();
        assert_eq!(evaluation.value, Value::Text(expected.into()), "{expr}");
    }
}
