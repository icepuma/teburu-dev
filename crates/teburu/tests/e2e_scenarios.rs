//! Synthetic end-to-end app scenarios (M9-27) and facade persistence checks.

mod common;

use std::collections::BTreeMap;

use common::quote_xlsx_bytes;
use teburu::bundle::{emit_bundle, export_bundle_json_with_computation, import_bundle_json};
use teburu::runtime::Runtime;
use teburu::teburu_core::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, FormFieldSpec, FormSpec, InputBinding,
    InputRequest, InputResponse, InputSpec, InputValue, MessageEvent, OutputBinding, OutputValue,
    RuntimeError, RuntimeOptions, SessionState, ValidationMode, ValidationOptions,
    ValidationPolicy, Workflow, WorkflowContext, WorkflowStep,
};
use teburu::teburu_wire::runtime::{InputValuesDocumentDto, encode_manifest_json};
use teburu::workbook::manifest_from_json;
use teburu_testkit::scenarios::{self, ScenarioCellContent, ScenarioSpec};

fn scenario_xlsx(scenario: &ScenarioSpec) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    for cell in scenario.cells {
        if builder.sheet_by_name_mut(cell.sheet).is_none() {
            builder.add_worksheet(cell.sheet);
        }
        let sheet = builder
            .sheet_by_name_mut(cell.sheet)
            .unwrap_or_else(|| panic!("sheet {} exists", cell.sheet));
        match cell.content {
            ScenarioCellContent::Number(value) => sheet
                .set_value(
                    cell.address,
                    CellValue::number(value).expect("finite fixture number"),
                )
                .expect("set number"),
            ScenarioCellContent::Text(text) => sheet
                .set_value(cell.address, CellValue::text(text))
                .expect("set text"),
            ScenarioCellContent::Bool(flag) => sheet
                .set_value(cell.address, CellValue::boolean(flag))
                .expect("set bool"),
            ScenarioCellContent::Formula(formula) => sheet
                .set_formula(cell.address, formula)
                .expect("set formula"),
        }
    }
    builder.build().expect("scenario workbook builds")
}

fn scenario_inputs(scenario: &ScenarioSpec) -> BTreeMap<String, InputValue> {
    InputValuesDocumentDto::from_json_str(scenario.inputs_json)
        .expect("scenario inputs schema")
        .named_inputs()
        .expect("scenario named inputs")
}

fn close(actual: &OutputValue, expected: f64, tolerance: f64) {
    match actual {
        OutputValue::Number(value) => assert!(
            (value - expected).abs() <= tolerance,
            "expected {expected} ± {tolerance}, got {value}"
        ),
        other => panic!("expected number {expected}, got {other:?}"),
    }
}

fn run_scenario(scenario: &ScenarioSpec) -> BTreeMap<String, OutputValue> {
    let bytes = scenario_xlsx(scenario);
    let mut runtime =
        Runtime::from_xlsx_manifest_json(&bytes, scenario.manifest_json, RuntimeOptions::default())
            .unwrap_or_else(|error| panic!("{} runtime: {error}", scenario.id));
    runtime
        .set_inputs(scenario_inputs(scenario))
        .unwrap_or_else(|error| panic!("{} inputs: {error}", scenario.id));
    runtime
        .recalculate()
        .unwrap_or_else(|error| panic!("{} recalc: {error}", scenario.id));
    let report = runtime
        .validate()
        .unwrap_or_else(|error| panic!("{} validate: {error}", scenario.id));
    assert!(
        report.ok,
        "{} validation not ok: {:?}",
        scenario.id, report.diagnostics
    );
    let outputs = runtime
        .read_outputs()
        .unwrap_or_else(|error| panic!("{} outputs: {error}", scenario.id));
    for output in scenario.expected_outputs {
        assert!(
            outputs.contains_key(*output),
            "{} missing output {output}",
            scenario.id
        );
    }
    assert!(!runtime.inner().is_dirty());
    assert!(runtime.calculation_overlay().is_some());
    outputs
}

#[test]
fn quote_calculator_scenario_inputs_outputs_and_validation() {
    let scenario = scenarios::scenario("quote-calculator").expect("scenario");
    let outputs = run_scenario(scenario);
    close(outputs.get("subtotal").expect("subtotal"), 500.0, 1e-9);
    close(outputs.get("total").expect("total"), 600.0, 1e-9);
    assert_eq!(
        outputs.get("tier"),
        Some(&OutputValue::Text("standard".to_owned()))
    );
}

#[test]
fn loan_model_scenario_pmt_and_total_outputs() {
    let scenario = scenarios::scenario("loan-model").expect("scenario");
    let outputs = run_scenario(scenario);
    let payment = match outputs.get("payment").expect("payment") {
        OutputValue::Number(value) => *value,
        other => panic!("expected payment number, got {other:?}"),
    };
    assert!(payment > 400.0 && payment < 500.0, "payment {payment}");
    let total = match outputs.get("total_paid").expect("total_paid") {
        OutputValue::Number(value) => *value,
        other => panic!("expected total_paid number, got {other:?}"),
    };
    assert!((total - payment * 48.0).abs() < 1e-6);
}

#[test]
fn unit_converter_scenario_numeric_and_label_outputs() {
    let scenario = scenarios::scenario("unit-converter").expect("scenario");
    let outputs = run_scenario(scenario);
    close(outputs.get("converted").expect("converted"), 12.7, 1e-9);
    assert_eq!(
        outputs.get("label"),
        Some(&OutputValue::Text("in->cm".to_owned()))
    );
}

#[test]
fn inventory_rollup_scenario_range_inputs_and_aggregates() {
    let scenario = scenarios::scenario("inventory-rollup").expect("scenario");
    let outputs = run_scenario(scenario);
    close(outputs.get("total_qty").expect("total_qty"), 8.0, 1e-9);
    close(outputs.get("total_value").expect("total_value"), 26.0, 1e-9);
    close(
        outputs.get("high_value_rows").expect("high_value_rows"),
        1.0,
        1e-9,
    );
}

#[test]
fn broken_quote_scenario_validate_diagnoses_formula_and_cycle_errors() {
    let scenario = scenarios::scenario("quote-calculator").expect("scenario");
    let mut bytes_builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = bytes_builder.sheet_mut(0).expect("default sheet");
    sheet
        .set_value("A1", CellValue::number(2.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("A2", CellValue::number(9.5).expect("finite"))
        .expect("A2");
    sheet.set_formula("A3", "=SUM(").expect("broken formula");
    sheet.set_formula("A4", "=A5+1").expect("cycle A4");
    sheet.set_formula("A5", "=A4+1").expect("cycle A5");
    let bytes = bytes_builder.build().expect("broken workbook builds");
    let manifest_json = r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"quantity","target":{"kind":"cell","sheet":"Sheet1","cell":"A3"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""},{"name":"missing","target":{"kind":"cell","sheet":"NoSheet","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[{"name":"out","target":{"kind":"cell","sheet":"Sheet1","cell":"A4"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":""}]}"#;
    let error = Runtime::from_xlsx_manifest_json(&bytes, manifest_json, RuntimeOptions::default())
        .expect_err("invalid manifest rejected");
    match error {
        teburu::FacadeError::Runtime(RuntimeError::InvalidManifest { diagnostics }) => {
            assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-005"));
            assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-003"));
        }
        other => panic!("unexpected error {other:?}"),
    }

    // Static validation diagnoses the broken formula and cycle even with a
    // clean binding manifest.
    let mut runtime =
        Runtime::from_xlsx_manifest_json(&bytes, scenario.manifest_json, RuntimeOptions::default())
            .expect("spill/reference manifest resolves against broken workbook columns");
    // The scenario manifest targets formulas A3/A5/B1; A3 is formula-protected
    // only for inputs, outputs are allowed to point at formula cells.
    let report = runtime
        .validate_with(ValidationOptions {
            mode: ValidationMode::StaticOnly,
            policy: ValidationPolicy::Strict,
            lints: teburu::teburu_runtime::LintConfig::recommended(),
        })
        .expect("static validation");
    assert!(!report.ok);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|diag| diag.code == "TB-VAL-001"),
        "missing cycle diagnostic: {:?}",
        report.diagnostics
    );
    assert!(
        report.diagnostics.iter().any(|diag| diag.category
            == teburu::teburu_core::DiagnosticCategory::Formula
            || diag.code.contains("FORMULA")),
        "missing parse diagnostic: {:?}",
        report.diagnostics
    );
}

#[test]
fn broken_loan_scenario_reports_error_outputs_and_analysis() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("default");
    sheet
        .set_value("A1", CellValue::number(1000.0).expect("finite"))
        .expect("A1");
    sheet.set_formula("A2", "=1/0").expect("A2 error");
    let bytes = builder.build().expect("build");
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "principal",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "payment",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ));
    let mut runtime = Runtime::from_xlsx_manifest_json(
        &bytes,
        &encode_manifest_json(&manifest).expect("manifest json"),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("payment").expect("error is data"),
        OutputValue::Error(teburu::teburu_core::ExcelError::Div0)
    );
    let report = runtime.validate().expect("full validation");
    assert!(!report.ok);
    assert!(report.summary.error_cells >= 1);
    let explanation = runtime
        .explain_output("payment")
        .expect("output explanation");
    assert_eq!(
        explanation.error,
        Some(teburu::teburu_core::ExcelError::Div0)
    );
    assert!(!explanation.root_causes.is_empty());

    let bad_default = BindingManifest::new().with_input(
        InputBinding::new(
            "principal",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        )
        .with_default(InputValue::Text("not a number".to_owned())),
    );
    let diagnostics = teburu::teburu_runtime::validate_manifest(
        &bad_default,
        runtime.inner().base_document().workbook(),
    );
    assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-008"));
}

#[test]
fn broken_unit_and_inventory_scenarios_report_shape_constraint_and_blank_diagnostics() {
    let scenario = scenarios::scenario("unit-converter").expect("scenario");
    let bytes = scenario_xlsx(scenario);
    let manifest = BindingManifest::new()
        .with_input(
            InputBinding::new(
                "value",
                BindingTarget::cell("Convert", "A1").expect("target"),
                BindingType::Number,
            )
            .with_shape(teburu::teburu_runtime::BindingShape::matrix_of(2, 1)),
        )
        .with_input(
            InputBinding::new(
                "from_unit",
                BindingTarget::cell("Convert", "A3").expect("target"),
                BindingType::Text,
            )
            .with_constraints(teburu::teburu_runtime::BindingConstraints::new().with_min_length(5)),
        )
        .with_output(OutputBinding::new(
            "blank",
            BindingTarget::cell("Convert", "Z9").expect("target"),
            BindingType::Number,
        ));
    let json = encode_manifest_json(&manifest).expect("manifest json");
    let error = Runtime::from_xlsx_manifest_json(&bytes, &json, RuntimeOptions::default())
        .expect_err("shape mismatch rejected");
    match error {
        teburu::FacadeError::Runtime(RuntimeError::InvalidManifest { diagnostics }) => {
            assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-004"));
        }
        other => panic!("unexpected {other:?}"),
    }

    // Valid runtime rejects a constraint violation atomically.
    let mut runtime =
        Runtime::from_xlsx_manifest_json(&bytes, scenario.manifest_json, RuntimeOptions::default())
            .expect("runtime");
    let before = runtime.inner().current_inputs().clone();
    let error = runtime
        .set_input("from_unit", InputValue::text(""))
        .expect_err("min_length constraint");
    assert!(matches!(error, RuntimeError::InputConversion { .. }));
    assert_eq!(runtime.inner().current_inputs(), &before);

    let inventory = scenarios::scenario("inventory-rollup").expect("inventory");
    let inventory_bytes = scenario_xlsx(inventory);
    let bad_manifest = BindingManifest::new()
        .with_input(
            InputBinding::new(
                "quantities",
                BindingTarget::range("Inventory", "B2:B3").expect("target"),
                BindingType::matrix(BindingType::Integer),
            )
            .with_shape(teburu::teburu_runtime::BindingShape::matrix_of(3, 1)),
        )
        .with_output(OutputBinding::new(
            "blank",
            BindingTarget::cell("Inventory", "Z20").expect("target"),
            BindingType::Number,
        ));
    let diagnostics = teburu::teburu_runtime::validate_manifest(
        &bad_manifest,
        &teburu::ImportedWorkbook::from_bytes(&inventory_bytes)
            .expect("import")
            .document()
            .workbook()
            .clone(),
    );
    assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-004"));
    assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-006"));
}

struct OrderWorkflow {
    stage: u8,
}

impl Workflow for OrderWorkflow {
    fn step(&mut self, context: &mut WorkflowContext<'_>) -> WorkflowStep {
        match self.stage {
            0 => {
                self.stage = 1;
                context.emit_message(
                    MessageEvent::info("order workflow started").with_title("order_started"),
                );
                WorkflowStep::request_input(InputRequest::new(
                    "prompt_customer",
                    InputSpec::prompt("customer", "Customer name?"),
                ))
            }
            1 => {
                self.stage = 2;
                if context.was_declined("prompt_customer") {
                    return WorkflowStep::failed("customer prompt declined");
                }
                let customer = context
                    .input("prompt_customer")
                    .and_then(|response| response.value.as_text())
                    .unwrap_or("anonymous")
                    .to_owned();
                context.set_output("customer", OutputValue::Text(customer));
                WorkflowStep::request_input(InputRequest::new(
                    "form_details",
                    InputSpec::form(
                        "details",
                        FormSpec::new("Order details")
                            .with_field(FormFieldSpec::new(
                                "priority",
                                "Priority",
                                BindingType::Text,
                            ))
                            .with_field(FormFieldSpec::new(
                                "quantity",
                                "Quantity",
                                BindingType::Integer,
                            )),
                    ),
                ))
            }
            _ => {
                if context.was_declined("form_details") {
                    return WorkflowStep::failed("form declined");
                }
                let priority = match context
                    .input("form_details")
                    .map(|response| &response.value)
                {
                    Some(InputValue::Form(fields)) => fields
                        .get("priority")
                        .and_then(InputValue::as_text)
                        .unwrap_or("normal")
                        .to_owned(),
                    _ => "normal".to_owned(),
                };
                context.set_output(
                    "flow_result",
                    OutputValue::Text(format!("priority:{priority}")),
                );
                context.emit_message(MessageEvent::info("order complete").with_title("order_done"));
                WorkflowStep::completed()
            }
        }
    }
}

#[test]
fn prompt_form_workflow_scenario_declares_inputs_and_suspends_resumes() {
    let scenario = scenarios::scenario("prompt-form-workflow").expect("scenario");
    let bytes = scenario_xlsx(scenario);
    let mut runtime =
        Runtime::from_xlsx_manifest_json(&bytes, scenario.manifest_json, RuntimeOptions::default())
            .expect("runtime with extended manifest");
    let manifest = manifest_from_json(scenario.manifest_json).expect("manifest");
    assert_eq!(manifest.inputs.len(), 8);
    assert_eq!(manifest.outputs.len(), 3);
    // Set all non-workbook declared inputs from the scenario document plus file
    // attachment; validation succeeds for every target kind.
    let mut inputs = scenario_inputs(scenario);
    inputs.insert(
        "attachment".to_owned(),
        InputValue::Blob(
            teburu::teburu_runtime::BlobValue::new("note.txt", b"order".to_vec())
                .with_media_type("text/plain"),
        ),
    );
    runtime.set_inputs(inputs).expect("scenario inputs");
    runtime.recalculate().expect("recalc cell output");
    assert_eq!(
        runtime.read_output("computed").expect("computed"),
        OutputValue::Number(30.0)
    );

    runtime
        .inner_mut()
        .register_workflow_simple("order", || Box::new(OrderWorkflow { stage: 0 }))
        .expect("register");
    let outcome = runtime.run_workflow("order").expect("start workflow");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    let outcome = runtime
        .provide_inputs([InputResponse::new(
            "prompt_customer",
            InputValue::text("Ada"),
        )])
        .expect("resume prompt");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    let mut fields = BTreeMap::new();
    fields.insert("priority".to_owned(), InputValue::text("high"));
    fields.insert("quantity".to_owned(), InputValue::Integer(3));
    let outcome = runtime
        .provide_inputs([InputResponse::new("form_details", InputValue::Form(fields))])
        .expect("resume form");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime.read_output("flow_result").expect("flow result"),
        OutputValue::Text("priority:high".to_owned())
    );
    assert_eq!(
        runtime.read_output("completed_message").expect("message"),
        OutputValue::Text("order complete".to_owned())
    );
    assert!(runtime.output_metadata("flow_result").expect("meta").fresh);
}

#[test]
fn facade_bundle_persists_computation_for_fresh_runtime_restore() {
    let bytes = quote_xlsx_bytes();
    let imported = teburu::workbook::ImportedWorkbook::from_bytes(&bytes).expect("import");
    let manifest = common::quote_manifest();
    let _manifest_json = encode_manifest_json(&manifest).expect("manifest json");
    let mut runtime =
        Runtime::from_bytes(&bytes, manifest.clone(), RuntimeOptions::default()).expect("runtime");
    runtime.recalculate().expect("recalc base");
    assert_eq!(
        runtime.read_output("total").expect("base total"),
        OutputValue::Number(19.0)
    );
    let overlay = runtime.calculation_overlay().expect("overlay").clone();
    let doc = imported.document();

    let json = export_bundle_json_with_computation(doc, &overlay, true).expect("bundle json");
    let restored = import_bundle_json(&json).expect("import bundle");
    assert_eq!(restored.computation_state(), Some(&overlay));
    let runtime2 = Runtime::from_bundle(&restored, manifest.clone(), RuntimeOptions::default())
        .expect("runtime from restored bundle");
    assert!(!runtime2.inner().is_dirty());
    assert_eq!(
        runtime2.read_output("total").expect("restored total"),
        OutputValue::Number(19.0)
    );
    assert_eq!(
        runtime2.read_output("label").expect("restored label"),
        OutputValue::Text("low".to_owned())
    );
    assert!(runtime2.calculation_overlay().is_some());

    // Without persisted values the restored runtime must recalc before reads.
    let stripped_json =
        export_bundle_json_with_computation(doc, &overlay, false).expect("stripped json");
    let restored_stripped = import_bundle_json(&stripped_json).expect("import stripped");
    let mut runtime3 =
        Runtime::from_bundle(&restored_stripped, manifest, RuntimeOptions::default())
            .expect("runtime stripped");
    assert!(runtime3.inner().is_dirty());
    assert!(matches!(
        runtime3.read_output("total"),
        Err(RuntimeError::OutputStale { .. })
    ));
    runtime3.recalculate().expect("recalc stripped");
    assert_eq!(
        runtime3.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );

    // Graph-only projection of an enriched bundle remains read-only for emit.
    let graph_only = teburu::bundle::bundle_from_document_with_computation(doc, &overlay, true)
        .expect("bundle")
        .to_graph_only()
        .expect("graph-only");
    let graph_only_restored =
        import_bundle_json(&graph_only.to_canonical_json_string().expect("json"))
            .expect("restore graph-only");
    assert!(graph_only_restored.is_read_only());
    assert!(matches!(
        emit_bundle(&graph_only_restored),
        Err(teburu::FacadeError::Bundle(_))
    ));
}

#[test]
fn facade_runtime_from_restored_bundle_and_document_surfaces_typed_init_errors() {
    let bytes = quote_xlsx_bytes();
    let imported = teburu::workbook::ImportedWorkbook::from_bytes(&bytes).expect("import");
    let bad_manifest = BindingManifest::new().with_input(InputBinding::new(
        "bad",
        BindingTarget::cell("Missing", "A1").expect("target"),
        BindingType::Number,
    ));
    let error = Runtime::from_document(
        imported.document().clone(),
        bad_manifest,
        RuntimeOptions::default(),
    )
    .expect_err("invalid target");
    assert!(matches!(
        error,
        teburu::FacadeError::Runtime(RuntimeError::InvalidManifest { .. })
    ));
    let graph_only = imported.to_graph_only_bundle().expect("graph-only");
    let json = graph_only.to_canonical_json_string().expect("json");
    let error =
        Runtime::from_bundle_json(&json, common::quote_manifest(), RuntimeOptions::default())
            .expect_err("graph-only runtime construction fails closed");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));
    // Limits validation error is typed.
    let limits = teburu::teburu_core::Limits::default().with_max_inputs(0);
    let error = Runtime::from_document(
        imported.document().clone(),
        common::quote_manifest(),
        RuntimeOptions::default().with_limits(limits),
    )
    .expect_err("invalid limits");
    assert!(
        matches!(
            error,
            teburu::FacadeError::Runtime(
                RuntimeError::Limit(_) | RuntimeError::LimitExceeded { .. }
            )
        ),
        "unexpected limit error {error:?}"
    );
}
