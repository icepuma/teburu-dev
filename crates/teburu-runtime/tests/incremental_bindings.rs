//! Incremental runtime recalculation, persisted computation state, extended
//! binding targets, and host-provider surface tests (M7-01/M7-02/M9-02/M9-03/
//! M9-04/M9-07/M9-31).

mod common;

use common::{TestWorkbook, addr, runtime, runtime_with};
use teburu_core::limits::Limits;
use teburu_runtime::{
    BindingManifest, BindingShape, BindingTarget, BindingType, CellInput, HostProvider,
    InputBinding, InputValue, MockHost, OutputBinding, OutputValue, RecalcMode, RuntimeError,
    RuntimeOptions, SessionState, codes, validate_manifest, validate_manifest_structure,
};

fn chain_workbook() -> TestWorkbook {
    TestWorkbook::new("incremental-chain")
        .number("Sheet1", "A1", 2.0)
        .formula("Sheet1", "B1", "=A1*2")
        .formula("Sheet1", "C1", "=B1+1")
        .formula("Sheet1", "D1", "=100")
        .formula("Sheet1", "E1", "=SEQUENCE(A1,1)")
        .formula("Sheet1", "G1", "=INDIRECT(\"A1\")+C1")
}

fn chain_manifest() -> BindingManifest {
    BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Integer,
        ))
        .with_output(OutputBinding::new(
            "double",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "C1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "constant",
            BindingTarget::cell("Sheet1", "D1").expect("target"),
            BindingType::Number,
        ))
        .with_output(
            OutputBinding::new(
                "spill",
                BindingTarget::spill("Sheet1", "E1").expect("target"),
                BindingType::matrix(BindingType::Integer),
            )
            .with_shape(BindingShape::matrix()),
        )
        .with_output(OutputBinding::new(
            "dynamic",
            BindingTarget::cell("Sheet1", "G1").expect("target"),
            BindingType::Number,
        ))
}

#[test]
fn incremental_recalc_only_evaluates_dirty_subgraph_and_matches_full() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    let first = rt.recalculate().expect("initial recalc");
    assert!(first.full);
    assert_eq!(first.evaluated_this_pass, 5);
    assert_eq!(first.spill_count, 1);
    assert_eq!(first.dirty_cells, 5);
    assert!(first.fresh);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(5.0)
    );
    let OutputValue::Matrix(matrix) = rt.read_output("spill").expect("spill") else {
        panic!("expected spill matrix");
    };
    assert_eq!((matrix.rows(), matrix.cols()), (2, 1));

    rt.set_input("quantity", InputValue::Integer(3))
        .expect("input");
    let second = rt.recalculate().expect("incremental recalc");
    assert!(!second.full);
    assert!(
        second.evaluated_this_pass < first.evaluated_this_pass,
        "dirty pass evaluated {} vs full {}",
        second.evaluated_this_pass,
        first.evaluated_this_pass
    );
    assert!(second.evaluated_this_pass >= 1);
    assert_eq!(second.spill_count, 1);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(7.0)
    );
    let OutputValue::Matrix(matrix) = rt.read_output("spill").expect("spill") else {
        panic!("expected spill matrix");
    };
    assert_eq!((matrix.rows(), matrix.cols()), (3, 1));

    // Compare against a fresh full recalculation of the same state.
    let mut fresh = runtime(chain_workbook().build_document(), chain_manifest());
    fresh
        .set_input("quantity", InputValue::Integer(3))
        .expect("input");
    let fresh_summary = fresh.recalculate().expect("fresh recalc");
    assert!(fresh_summary.full);
    assert_eq!(
        rt.read_outputs().expect("outputs"),
        fresh.read_outputs().expect("fresh outputs")
    );
    assert_eq!(rt.error_cells(), fresh.error_cells());
}

#[test]
fn auto_mode_batch_inputs_triggers_at_most_one_incremental_recalc() {
    let options = RuntimeOptions::new().with_recalc_mode(RecalcMode::Auto);
    let mut rt = runtime_with(chain_workbook().build_document(), chain_manifest(), options);
    let outcome = rt
        .set_inputs([("quantity", InputValue::Integer(2))])
        .expect("batch");
    assert_eq!(outcome.applied, 1);
    assert!(!rt.is_dirty());
    assert_eq!(rt.recalc_generation(), 1);
    let first = rt.last_recalc_summary().expect("summary").clone();
    assert!(first.full);
    rt.set_inputs([("quantity", InputValue::Integer(4))])
        .expect("second");
    assert_eq!(rt.recalc_generation(), 2);
    let second = rt.last_recalc_summary().expect("summary").clone();
    assert!(!second.full);
    assert!(second.evaluated_this_pass < first.evaluated_this_pass);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(9.0)
    );
}

#[test]
fn manual_mode_marks_dirty_and_recalc_on_demand() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    assert!(rt.is_dirty());
    assert_eq!(rt.recalc_generation(), 0);
    assert!(matches!(
        rt.read_output("total"),
        Err(RuntimeError::OutputStale { .. })
    ));
    rt.recalculate().expect("recalc");
    assert!(!rt.is_dirty());
    let meta = rt.output_metadata("total").expect("meta");
    assert!(meta.fresh);
    assert_eq!(meta.recalc_generation, 1);
    let summary = rt.last_recalc_summary().expect("summary");
    assert_eq!(summary.epoch, 1);
    assert_eq!(summary.generation, 1);
    assert_eq!(summary.working_revision, rt.revision());
}

#[test]
fn whats_if_snapshot_restore_and_reset_preserve_incremental_correctness() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    rt.recalculate().expect("recalc");
    let snapshot = rt.snapshot();
    assert!(snapshot.computation_overlay.is_some());
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(5.0)
    );

    rt.set_input("quantity", InputValue::Integer(5))
        .expect("input");
    rt.recalculate().expect("recalc2");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(11.0)
    );
    rt.restore(snapshot).expect("restore");
    assert_eq!(
        rt.read_output("total").expect("restored total"),
        OutputValue::Number(5.0)
    );
    // Next recalc after restore starts from a consistent session and matches
    // a direct incremental update.
    rt.set_input("quantity", InputValue::Integer(3))
        .expect("input");
    rt.recalculate().expect("recalc3");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(7.0)
    );
    rt.reset();
    assert!(rt.calculation_overlay().is_none());
    assert!(rt.last_recalc_summary().is_none());
    assert!(rt.is_dirty());
    rt.recalculate().expect("reset recalc");
    assert_eq!(
        rt.read_output("total").expect("base total"),
        OutputValue::Number(5.0)
    );
}

#[test]
fn restored_computation_state_avoids_recompute_when_values_persisted() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    rt.recalculate().expect("recalc");
    let overlay = rt.calculation_overlay().expect("overlay").clone();
    assert!(overlay.computed_values_persisted);

    let mut restored = runtime(chain_workbook().build_document(), chain_manifest());
    restored
        .restore_computation_state(&overlay)
        .expect("restore state");
    assert!(!restored.is_dirty());
    // Fresh without calling recalculate().
    assert_eq!(
        restored.read_output("total").expect("total"),
        OutputValue::Number(5.0)
    );
    assert!(restored.output_metadata("total").expect("meta").fresh);
    assert_eq!(restored.recalc_generation(), overlay.calculation_epoch);
    assert_eq!(restored.revision().get(), overlay.calculation_revision);
    assert!(restored.calculation_overlay().is_some());
    let graph = restored.calculation_graph();
    assert!(graph.edges_of_kind(teburu_graph::EdgeKind::Spill).count() > 0);
    assert!(
        graph
            .edges_of_kind(teburu_graph::EdgeKind::References)
            .any(|edge| edge.property("resolved_by_evaluation")
                == Some(&teburu_graph::GraphValue::Bool(true)))
    );
}

#[test]
fn restored_computation_state_without_values_requires_recalculation() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    rt.recalculate().expect("recalc");
    let stripped = rt
        .calculation_overlay()
        .expect("overlay")
        .without_computed_values();
    let mut restored = runtime(chain_workbook().build_document(), chain_manifest());
    restored
        .restore_computation_state(&stripped)
        .expect("restore");
    assert!(restored.is_dirty());
    assert!(matches!(
        restored.read_output("total"),
        Err(RuntimeError::OutputStale { .. })
    ));
    restored
        .set_input("quantity", InputValue::Integer(2))
        .expect("input");
    restored.recalculate().expect("recalc");
    assert_eq!(
        restored.read_output("total").expect("total"),
        OutputValue::Number(5.0)
    );
}

#[test]
fn invalid_computation_overlay_rejected_at_restore() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    let mut overlay = teburu_graph::GraphComputationOverlay::default();
    let sheet_id = rt
        .base_document()
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    overlay.cells.insert(
        (sheet_id, addr("A1")),
        teburu_graph::CellComputationState {
            computed_value: Some(teburu_graph::ScalarComputationValue::Number(f64::INFINITY)),
            ..teburu_graph::CellComputationState::default()
        },
    );
    assert!(matches!(
        rt.restore_computation_state(&overlay),
        Err(RuntimeError::InvalidState { .. })
    ));
}

#[test]
fn per_call_limits_do_not_corrupt_incremental_session() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    let error = rt
        .recalculate_with_limits(&Limits::default().with_max_eval_steps(1))
        .expect_err("fuel");
    assert!(matches!(error, RuntimeError::Eval(_)));
    assert!(rt.is_dirty());
    let summary = rt.recalculate().expect("normal recalc");
    assert_eq!(summary.spill_count, 1);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(5.0)
    );
}

#[test]
fn extended_input_output_bindings_validate_runtime_and_workflows() {
    let doc = chain_workbook().build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Integer,
        ))
        .with_input(InputBinding::new(
            "workflow_qty",
            BindingTarget::workflow_argument("quote", "quantity"),
            BindingType::Integer,
        ))
        .with_input(InputBinding::new(
            "macro_text",
            BindingTarget::procedure_argument("Module1.Run", "text"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "prompt_name",
            BindingTarget::prompt_field("customer"),
            BindingType::Text,
        ))
        .with_input(
            InputBinding::new(
                "form_priority",
                BindingTarget::form_field("details", "priority"),
                BindingType::Text,
            )
            .with_constraints(
                teburu_runtime::BindingConstraints::new().with_allowed_values(["low", "high"]),
            ),
        )
        .with_input(InputBinding::new(
            "message_choice",
            BindingTarget::message_response("confirm"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "host_region",
            BindingTarget::host_input("region", Some("environment")),
            BindingType::Text,
        ))
        .with_input(
            InputBinding::new(
                "upload",
                BindingTarget::FileInput {
                    name: "upload".to_owned(),
                    media_types: vec!["text/plain".to_owned()],
                    max_bytes: Some(8),
                },
                BindingType::Any,
            )
            .with_default(InputValue::Blob(
                teburu_runtime::BlobValue::new("a.txt", b"hi".to_vec())
                    .with_media_type("text/plain"),
            )),
        )
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "C1").expect("target"),
            BindingType::Number,
        ))
        .with_output(
            OutputBinding::new(
                "spill_grid",
                BindingTarget::spill("Sheet1", "E1").expect("target"),
                BindingType::matrix(BindingType::Integer),
            )
            .with_shape(BindingShape::matrix()),
        )
        .with_output(OutputBinding::new(
            "flow_result",
            BindingTarget::workflow_return("quote"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "message",
            BindingTarget::message_event("quote_done"),
            BindingType::Text,
        ));
    let diagnostics = validate_manifest(&manifest, doc.workbook());
    assert!(
        diagnostics.iter().all(|diag| !diag.is_error()),
        "{diagnostics:?}"
    );
    let mut rt = runtime_with(
        doc,
        manifest,
        RuntimeOptions::new().with_recalc_mode(RecalcMode::Auto),
    );
    let outcome = rt
        .set_inputs([
            ("quantity", InputValue::Integer(2)),
            ("workflow_qty", InputValue::Integer(5)),
            ("macro_text", InputValue::text("hello")),
            ("prompt_name", InputValue::text("Ada")),
            ("form_priority", InputValue::text("high")),
            ("message_choice", InputValue::text("ok")),
            ("host_region", InputValue::text("eu")),
            (
                "upload",
                InputValue::Blob(
                    teburu_runtime::BlobValue::new("a.txt", b"hi".to_vec())
                        .with_media_type("text/plain"),
                ),
            ),
        ])
        .expect("all inputs");
    assert_eq!(outcome.applied, 8);
    assert_eq!(
        rt.input_value("workflow_qty"),
        Some(&InputValue::Integer(5))
    );
    assert_eq!(
        rt.input_value("prompt_name"),
        Some(&InputValue::text("Ada"))
    );
    assert!(!rt.is_dirty());
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(5.0)
    );
    let OutputValue::Matrix(matrix) = rt.read_output("spill_grid").expect("spill") else {
        panic!("expected matrix");
    };
    assert_eq!((matrix.rows(), matrix.cols()), (2, 1));

    // Invalid form option/constraint rejected atomically.
    let before = rt.current_inputs().clone();
    let error = rt
        .set_input("form_priority", InputValue::text("urgent"))
        .expect_err("constraint");
    assert!(matches!(error, RuntimeError::InputConversion { .. }));
    assert_eq!(rt.current_inputs(), &before);

    // File blob type/media/size constraints.
    let error = rt
        .set_input("upload", InputValue::text("not a blob"))
        .expect_err("blob type");
    assert!(matches!(error, RuntimeError::InputConversion { .. }));
    let error = rt
        .set_input(
            "upload",
            InputValue::Blob(
                teburu_runtime::BlobValue::new("a.txt", b"too large payload".to_vec())
                    .with_media_type("text/plain"),
            ),
        )
        .expect_err("blob size");
    assert!(matches!(error, RuntimeError::InputConversion { .. }));
    assert_eq!(rt.current_inputs(), &before);

    // Snapshot preserves non-workbook inputs too.
    let snapshot = rt.snapshot();
    rt.set_input("workflow_qty", InputValue::Integer(9))
        .expect("input");
    rt.restore(snapshot).expect("restore");
    assert_eq!(
        rt.input_value("workflow_qty"),
        Some(&InputValue::Integer(5))
    );
    assert_eq!(
        rt.read_output("flow_result").expect("empty flow output"),
        OutputValue::Empty
    );
}

#[test]
fn binding_validation_rejects_bad_workbook_targets_and_spill_inputs() {
    let workbook = chain_workbook().build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "spill_input",
            BindingTarget::spill("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "missing_arg",
            BindingTarget::workflow_argument("", "qty"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "hidden_formula",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "bad_output_kind",
            BindingTarget::prompt_field("x"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "spill",
            BindingTarget::spill("NoSheet", "A1").expect("target"),
            BindingType::matrix(BindingType::Number),
        ));
    let diagnostics = validate_manifest(&manifest, workbook.workbook());
    assert!(
        diagnostics
            .iter()
            .any(|diag| diag.code == codes::BIND_TARGET_ROLE)
    );
    assert!(
        diagnostics
            .iter()
            .any(|diag| diag.code == codes::BIND_TARGET_FIELD)
    );
    assert!(
        diagnostics
            .iter()
            .any(|diag| diag.code == codes::BIND_FORMULA_PROTECTED)
    );
    assert!(
        diagnostics
            .iter()
            .any(|diag| diag.code == codes::BIND_UNRESOLVED_TARGET)
    );
    let structure = validate_manifest_structure(&manifest);
    assert!(
        structure
            .iter()
            .any(|diag| diag.code == codes::BIND_TARGET_ROLE)
    );
}

#[test]
fn validate_manifest_structure_rejects_non_blob_file_input_default() {
    let manifest = BindingManifest::new().with_input(
        InputBinding::new(
            "upload",
            BindingTarget::FileInput {
                name: "upload".to_owned(),
                media_types: Vec::new(),
                max_bytes: None,
            },
            BindingType::Any,
        )
        .with_default(InputValue::text("not-a-blob")),
    );
    let structure = validate_manifest_structure(&manifest);
    assert!(
        structure
            .iter()
            .any(|diag| diag.code == codes::BIND_INVALID_DEFAULT),
        "expected BIND_INVALID_DEFAULT for non-blob FileInput default, got {structure:?}"
    );
}

#[test]
fn host_provider_descriptor_mockhost_file_picker_and_async_suspension() {
    let host = MockHost::new()
        .with_vfs_file("/workspace/a.txt", b"hello".to_vec())
        .with_vfs_root("/workspace")
        .with_http_response(
            teburu_runtime::HttpMethod::Get,
            "https://example.com/data",
            teburu_runtime::HttpResponse::new(200, b"ok".to_vec()),
        )
        .with_environment("TEBURU_MODE", "test")
        .with_clipboard_text("clip")
        .with_host_object("Scripting.Dictionary", [("count", "0")])
        .with_external_data("source", b"payload".to_vec())
        .with_input_response("prompt", InputValue::text("Ada"))
        .with_file_picker_selection(["/workspace/a.txt"]);
    let descriptor = host.descriptor();
    assert_eq!(descriptor.name, "mock-host");
    assert!(descriptor.sync_inputs && descriptor.sync_capabilities);
    assert!(descriptor.suspend_resume);
    assert!(descriptor.allowed_capabilities.contains(&"vfs".to_owned()));
    assert!(descriptor.declared_inputs.contains(&"prompt".to_owned()));
    let mut host = host;
    let picker = teburu_runtime::CapabilityRequest::new(
        "pick",
        teburu_runtime::CapabilityKind::Custom {
            name: "vba.file_picker".to_owned(),
            parameters: std::collections::BTreeMap::new(),
        },
    )
    .with_policy(
        teburu_runtime::CapabilityPolicy::new()
            .with_allowlist(["vba.file_picker"])
            .with_require_consent(false),
    );
    match host.resolve_capability(&picker).expect("picker result") {
        teburu_runtime::CapabilityResult::Custom {
            value: InputValue::Text(paths),
        } => assert_eq!(paths, "/workspace/a.txt"),
        other => panic!("unexpected picker result {other:?}"),
    }
    let rt = runtime(chain_workbook().build_document(), chain_manifest())
        .with_host_provider(Box::new(host));
    let descriptor = rt.host_provider_descriptor().expect("descriptor");
    assert_eq!(descriptor.name, "mock-host");
}

#[test]
fn non_workbook_outputs_can_be_read_from_workflow_outputs_and_messages() {
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Integer,
        ))
        .with_output(OutputBinding::new(
            "flow_result",
            BindingTarget::workflow_return("quote"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "message",
            BindingTarget::message_event("quote_done"),
            BindingType::Text,
        ));
    let mut rt = runtime(chain_workbook().build_document(), manifest);
    rt.register_workflow_simple("quote", || Box::new(OutputWorkflow))
        .expect("register");
    let outcome = rt.run_workflow("quote").expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        rt.read_output("flow_result").expect("flow_result"),
        OutputValue::Text("done".to_owned())
    );
    assert_eq!(
        rt.read_output("message").expect("message"),
        OutputValue::Text("quote complete".to_owned())
    );
}

struct OutputWorkflow;

impl teburu_runtime::Workflow for OutputWorkflow {
    fn step(
        &mut self,
        ctx: &mut teburu_runtime::WorkflowContext<'_>,
    ) -> teburu_runtime::WorkflowStep {
        ctx.emit_message(
            teburu_runtime::MessageEvent::info("quote complete").with_title("quote_done"),
        );
        ctx.set_output("flow_result", OutputValue::Text("done".to_owned()));
        teburu_runtime::WorkflowStep::completed()
    }
}

#[test]
fn cell_inputs_batch_still_work_with_incremental_engine() {
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_cell_inputs([CellInput::new("Sheet1", addr("A1"), InputValue::Integer(4))])
        .expect("cell input");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("double").expect("double"),
        OutputValue::Number(8.0)
    );
    assert_eq!(
        rt.read_output("constant").expect("constant"),
        OutputValue::Number(100.0)
    );
}

#[test]
fn combined_inputs_and_cell_inputs_single_recalc_and_atomic_rollback() {
    let options = RuntimeOptions::new().with_recalc_mode(RecalcMode::Auto);
    let mut rt = runtime_with(chain_workbook().build_document(), chain_manifest(), options);
    let base_rev = rt.revision();
    rt.set_inputs_and_cell_inputs(
        [("quantity".to_owned(), InputValue::Integer(3))],
        [CellInput::new("Sheet1", addr("H1"), InputValue::Integer(9))],
    )
    .expect("combined batch");
    assert_eq!(rt.recalc_generation(), 1);
    assert_eq!(rt.revision().get(), base_rev.get() + 1);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(7.0)
    );
    let overlay_before = rt.calculation_overlay().expect("overlay").clone();
    let inputs_before = rt.current_inputs().clone();

    // Valid named input paired with a protected formula cell must roll back cleanly.
    let err = rt
        .set_inputs_and_cell_inputs(
            [("quantity".to_owned(), InputValue::Integer(10))],
            [CellInput::new(
                "Sheet1",
                addr("B1"),
                InputValue::Integer(99),
            )],
        )
        .expect_err("formula protected");
    assert!(matches!(err, RuntimeError::FormulaProtected { .. }));
    assert_eq!(rt.current_inputs(), &inputs_before);
    assert_eq!(rt.recalc_generation(), 1);
    assert_eq!(rt.revision().get(), base_rev.get() + 1);
    assert_eq!(rt.calculation_overlay(), Some(&overlay_before));
    assert_eq!(
        rt.read_output("total").expect("unchanged total"),
        OutputValue::Number(7.0)
    );

    // Combined named + cell batch enforces total max_inputs.
    let mut capped = runtime_with(
        chain_workbook().build_document(),
        chain_manifest(),
        RuntimeOptions::new().with_limits(Limits::default().with_max_inputs(1)),
    );
    let err = capped
        .set_inputs_and_cell_inputs(
            [("quantity".to_owned(), InputValue::Integer(2))],
            [CellInput::new("Sheet1", addr("H1"), InputValue::Integer(1))],
        )
        .expect_err("combined limit");
    assert!(matches!(
        err,
        RuntimeError::LimitExceeded {
            limit: "max_inputs",
            actual: 2,
            maximum: 1
        }
    ));
    assert!(capped.current_inputs().is_empty());
    assert_eq!(capped.overlay_cells().count(), 0);

    // Auto-recalc failure rolls back inputs/overlays AND preserves prior calculation_overlay.
    let mut fuel_rt = runtime_with(
        chain_workbook().build_document(),
        chain_manifest(),
        RuntimeOptions::new()
            .with_recalc_mode(RecalcMode::Auto)
            .with_limits(Limits::default().with_max_eval_steps(1)),
    );
    fuel_rt
        .recalculate_with_limits(&Limits::default())
        .expect("initial recalc");
    let before_overlay = fuel_rt.calculation_overlay().expect("overlay").clone();
    let before_rev = fuel_rt.revision();
    let err = fuel_rt
        .set_inputs_and_cell_inputs(
            [("quantity".to_owned(), InputValue::Integer(4))],
            [CellInput::new("Sheet1", addr("H1"), InputValue::Integer(5))],
        )
        .expect_err("fuel exhausted");
    assert!(matches!(err, RuntimeError::Eval(_)));
    assert!(fuel_rt.current_inputs().is_empty());
    assert_eq!(fuel_rt.overlay_cells().count(), 0);
    assert_eq!(fuel_rt.revision(), before_rev);
    assert!(!fuel_rt.is_dirty());
    assert_eq!(fuel_rt.calculation_overlay(), Some(&before_overlay));
    assert_eq!(
        fuel_rt.read_output("total").expect("preserved output"),
        OutputValue::Number(5.0)
    );
}

#[test]
fn restore_computation_state_is_atomic_and_clears_summary_and_active_run() {
    struct SuspendOnce;
    impl teburu_runtime::Workflow for SuspendOnce {
        fn step(
            &mut self,
            _ctx: &mut teburu_runtime::WorkflowContext<'_>,
        ) -> teburu_runtime::WorkflowStep {
            teburu_runtime::WorkflowStep::request_input(teburu_runtime::InputRequest::new(
                "ask",
                teburu_runtime::InputSpec::value("ask", BindingType::Text),
            ))
        }
    }

    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    rt.set_input("quantity", InputValue::Integer(2))
        .expect("input");
    rt.recalculate().expect("recalc");
    let good_overlay = rt.calculation_overlay().expect("overlay").clone();
    assert!(rt.last_recalc_summary().is_some());

    // Invalid spill status fails without mutating prior overlay or fresh outputs.
    let mut bad_spill = good_overlay.clone();
    bad_spill.spills[0].status = "unknown_status".to_owned();
    assert!(matches!(
        rt.restore_computation_state(&bad_spill),
        Err(RuntimeError::InvalidState { .. })
    ));
    assert!(!rt.is_dirty());
    assert_eq!(rt.calculation_overlay(), Some(&good_overlay));
    assert_eq!(
        rt.read_output("total").expect("still fresh"),
        OutputValue::Number(5.0)
    );

    // Unknown sheet_id in cells fails atomically.
    let mut bad_sheet = good_overlay.clone();
    let missing_sheet = teburu_core::ids::SheetId::derive_for_workbook(
        rt.base_document().workbook().id(),
        "MissingSheet",
    );
    bad_sheet.cells.insert(
        (missing_sheet, addr("A1")),
        teburu_graph::CellComputationState::default(),
    );
    assert!(matches!(
        rt.restore_computation_state(&bad_sheet),
        Err(RuntimeError::InvalidState { .. })
    ));
    assert_eq!(rt.calculation_overlay(), Some(&good_overlay));

    // Valid restore clears stale last_recalc_summary and any suspended workflow state.
    rt.register_workflow_simple("suspend", || Box::new(SuspendOnce))
        .expect("register");
    let suspended = rt.run_workflow("suspend").expect("suspend");
    assert_eq!(suspended.state, SessionState::InputRequired);
    assert!(!rt.pending_inputs().is_empty());

    rt.restore_computation_state(&good_overlay)
        .expect("valid restore");
    assert_eq!(rt.session_state(), SessionState::Ready);
    assert!(rt.pending_inputs().is_empty());
    assert!(rt.last_recalc_summary().is_none());
}

#[test]
fn cached_incremental_error_analysis_matches_fresh_across_transitions_and_base_replace() {
    // 1. Clean -> clean -> overlay error -> clean -> formula error -> clean.
    let mut rt = runtime(chain_workbook().build_document(), chain_manifest());
    let fresh_analysis = |quantity: Option<InputValue>, extra: Option<(&str, InputValue)>| {
        let mut fresh = runtime(chain_workbook().build_document(), chain_manifest());
        if let Some(q) = quantity {
            fresh.set_input("quantity", q).expect("q");
        }
        if let Some((cell, val)) = extra {
            fresh.set_cell_input("Sheet1", addr(cell), val).expect("c");
        }
        fresh.recalculate().expect("fresh recalc");
        fresh.error_analysis().expect("analysis").clone()
    };

    rt.recalculate().expect("r0");
    assert_eq!(
        rt.error_analysis().cloned(),
        Some(fresh_analysis(None, None))
    );

    // Warm clean -> clean fast path.
    rt.set_input("quantity", InputValue::Integer(3))
        .expect("q3");
    rt.recalculate().expect("r1");
    assert_eq!(
        rt.error_analysis().cloned(),
        Some(fresh_analysis(Some(InputValue::Integer(3)), None))
    );

    // Inject error via direct overlay, then remove it via numeric overlay.
    let err_val = InputValue::Error(teburu_core::ExcelError::Div0);
    rt.set_cell_input("Sheet1", addr("H1"), err_val.clone())
        .expect("err overlay");
    rt.recalculate().expect("r2");
    assert_eq!(rt.error_cells().len(), 1);
    assert_eq!(
        rt.error_analysis().cloned(),
        Some(fresh_analysis(
            Some(InputValue::Integer(3)),
            Some(("H1", err_val))
        ))
    );

    rt.set_cell_input("Sheet1", addr("H1"), InputValue::Integer(1))
        .expect("clear err");
    rt.recalculate().expect("r3");
    assert!(rt.error_cells().is_empty());
    assert_eq!(
        rt.error_analysis().cloned(),
        Some(fresh_analysis(
            Some(InputValue::Integer(3)),
            Some(("H1", InputValue::Integer(1)))
        ))
    );

    // 2. Base workbook with a static error cell + replace_base_document refreshes cache.
    let mut doc_with_err = TestWorkbook::new("base-err")
        .number("Sheet1", "A1", 2.0)
        .formula("Sheet1", "B1", "=A1*2")
        .build_document();
    let sheet_id = doc_with_err.workbook().sheets()[0].id().clone();
    doc_with_err
        .apply_edit(teburu_core::DocumentEdit::set_value(
            sheet_id,
            addr("Z1"),
            teburu_core::CellValue::Error(teburu_core::ExcelError::Value),
        ))
        .expect("set base error");
    let simple_manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "x",
            BindingTarget::cell("Sheet1", "A1").expect("t"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "y",
            BindingTarget::cell("Sheet1", "B1").expect("t"),
            BindingType::Number,
        ));
    let mut rt_err = runtime(doc_with_err, simple_manifest);
    rt_err.recalculate().expect("recalc base err");
    assert_eq!(rt_err.error_cells().len(), 1);

    // Replacing base with a clean workbook must invalidate cached base_error_cells.
    let clean_doc = TestWorkbook::new("base-clean")
        .number("Sheet1", "A1", 2.0)
        .formula("Sheet1", "B1", "=A1*2")
        .build_document();
    rt_err.replace_base_document(clean_doc).expect("replace");
    rt_err.recalculate().expect("recalc after replace");
    assert!(rt_err.error_cells().is_empty());
}
