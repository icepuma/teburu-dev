//! Runtime session integration tests.

mod common;
#[path = "runtime_session/rollback.rs"]
mod rollback;

use common::{TestWorkbook, addr, date, quote_manifest, quote_workbook, runtime, runtime_with};
use teburu_core::date::{CivilDate, DateSystem};
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::Revision;
use teburu_core::limits::Limits;
use teburu_core::workbook::CalcSettings;
use teburu_runtime::{
    BindingManifest, BindingShape, BindingTarget, BindingType, CellInput, ErrorKind, InputBinding,
    InputValue, OutputBinding, OutputValue, OverwritePolicy, RecalcMode, RuntimeError,
    RuntimeOptions, SessionState, TableRegionKind, WorkbookRuntime,
};

#[test]
fn runtime_from_workbook_revision_and_base_immutability() {
    let document = quote_workbook().build_document_with_revision(Revision::new(7));
    let mut rt = runtime(document, quote_manifest());
    assert_eq!(rt.base_revision(), Revision::new(7));
    assert_eq!(rt.revision(), Revision::new(7));
    assert_eq!(rt.session_state(), SessionState::Ready);

    let outcome = rt
        .set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("set input");
    assert_eq!(outcome.applied, 1);
    assert_eq!(outcome.working_revision, Revision::new(8));
    assert_eq!(rt.base_revision(), Revision::new(7));
    assert_eq!(rt.revision(), Revision::new(8));
    // Base document cell is unchanged by runtime overlays.
    let base_a1 = rt
        .base_document()
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .cell(addr("A1"))
        .expect("A1")
        .value()
        .and_then(teburu_core::CellValue::as_number);
    assert_eq!(base_a1, Some(2.0));
    assert!(rt.overlay_cells().count() == 1);

    rt.reset();
    assert_eq!(rt.revision(), Revision::new(7));
    assert_eq!(rt.overlay_cells().count(), 0);
    assert_eq!(rt.current_inputs().len(), 0);
}

#[test]
fn set_input_recalculate_read_output_and_metadata() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("quantity");
    rt.set_input("price", InputValue::number(10.0).expect("finite"))
        .expect("price");
    let summary = rt.recalculate().expect("recalc");
    assert_eq!(summary.evaluated, 2);
    assert_eq!(summary.changed, 2);
    assert_eq!(summary.error_cells, 0);
    assert_eq!(summary.generation, 1);
    assert_eq!(rt.revision(), summary.working_revision);

    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(50.0)
    );
    assert_eq!(
        rt.read_output("label").expect("label"),
        OutputValue::Text("low".to_owned())
    );
    let with_meta = rt.read_output_with_metadata("total").expect("metadata");
    assert_eq!(with_meta.name, "total");
    assert!(with_meta.metadata.fresh);
    assert_eq!(with_meta.metadata.recalc_generation, 1);
    let meta = rt.output_metadata("total").expect("metadata");
    assert!(meta.fresh);
    assert!(!rt.is_dirty());

    rt.set_input("quantity", InputValue::number(20.0).expect("finite"))
        .expect("quantity");
    assert!(rt.is_dirty());
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("label").expect("label"),
        OutputValue::Text("high".to_owned())
    );
}

#[test]
fn stale_output_and_freshness_enforcement() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    let error = rt.read_output("total").expect_err("not yet recalculated");
    assert!(matches!(error, RuntimeError::OutputStale { .. }));
    assert!(!rt.output_metadata("total").expect("meta").fresh);
    rt.recalculate().expect("recalc");
    assert!(rt.output_metadata("total").expect("meta").fresh);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );

    rt.set_input("price", InputValue::number(2.0).expect("finite"))
        .expect("price");
    assert!(rt.is_dirty());
    assert!(matches!(
        rt.read_output("total").expect_err("stale"),
        RuntimeError::OutputStale { .. }
    ));
    assert!(!rt.output_metadata("total").expect("meta").fresh);
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(4.0)
    );
}

#[test]
fn atomic_batch_and_batch_equals_sequential() {
    let mut batch_rt = runtime(quote_workbook().build_document(), quote_manifest());
    batch_rt
        .set_inputs([
            ("quantity", InputValue::number(5.0).expect("finite")),
            ("price", InputValue::number(3.0).expect("finite")),
        ])
        .expect("batch");
    let batch_summary = batch_rt.recalculate().expect("recalc batch");

    let mut seq_rt = runtime(quote_workbook().build_document(), quote_manifest());
    seq_rt
        .set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("quantity");
    seq_rt
        .set_input("price", InputValue::number(3.0).expect("finite"))
        .expect("price");
    let seq_summary = seq_rt.recalculate().expect("recalc seq");
    assert_eq!(batch_rt.read_outputs(), seq_rt.read_outputs());
    assert_eq!(batch_summary.evaluated, seq_summary.evaluated);
    assert_eq!(batch_summary.changed, seq_summary.changed);
    assert_eq!(
        batch_rt.read_output("total").expect("total"),
        OutputValue::Number(15.0)
    );

    // Invalid batch is rejected atomically: previous input values remain.
    let before_inputs = batch_rt.current_inputs().clone();
    let before_revision = batch_rt.revision();
    let error = batch_rt
        .set_inputs([
            ("quantity", InputValue::number(9.0).expect("finite")),
            ("price", InputValue::text("not a number")),
        ])
        .expect_err("type error");
    assert!(matches!(error, RuntimeError::InputConversion { .. }));
    assert_eq!(batch_rt.current_inputs(), &before_inputs);
    assert_eq!(batch_rt.revision(), before_revision);
    assert_eq!(
        batch_rt.read_output("total").expect("still fresh"),
        OutputValue::Number(15.0)
    );

    assert!(matches!(
        batch_rt.set_inputs([
            ("quantity", InputValue::number(1.0).expect("finite")),
            ("quantity", InputValue::number(2.0).expect("finite")),
        ]),
        Err(RuntimeError::DuplicateInput { .. })
    ));
    assert!(matches!(
        batch_rt.set_input("unknown", InputValue::integer(1)),
        Err(RuntimeError::UnknownInput { .. })
    ));
}

#[test]
fn auto_recalc_mode_recalculates_once_per_mutation() {
    let options = RuntimeOptions::new().with_recalc_mode(RecalcMode::Auto);
    let mut rt = runtime_with(quote_workbook().build_document(), quote_manifest(), options);
    let outcome = rt
        .set_inputs([
            ("quantity", InputValue::number(4.0).expect("finite")),
            ("price", InputValue::number(2.5).expect("finite")),
        ])
        .expect("set");
    assert_eq!(outcome.applied, 2);
    assert!(!rt.is_dirty());
    assert_eq!(rt.recalc_generation(), 1);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(10.0)
    );

    rt.set_input("price", InputValue::number(3.0).expect("finite"))
        .expect("price");
    assert_eq!(rt.recalc_generation(), 2);
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(12.0)
    );
}

#[test]
fn auto_recalc_rolls_back_on_failed_recalculation() {
    let options = RuntimeOptions::new()
        .with_recalc_mode(RecalcMode::Auto)
        .with_limits(Limits::default().with_max_eval_steps(1));
    let mut rt = runtime_with(quote_workbook().build_document(), quote_manifest(), options);
    let error = rt
        .set_input("quantity", InputValue::number(9.0).expect("finite"))
        .expect_err("fuel exhausted");
    assert!(matches!(error, RuntimeError::Eval(_)));
    assert!(rt.current_inputs().is_empty());
    assert_eq!(rt.overlay_cells().count(), 0);
    assert_eq!(rt.revision(), rt.base_revision());
    assert!(rt.is_dirty());

    // Per-call limits can give a fresh, larger fuel budget.
    rt.recalculate_with_limits(&Limits::default())
        .expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
}

#[test]
fn revert_input_and_empty_input_values() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("quantity");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(47.5)
    );

    assert!(rt.revert_input("quantity").expect("revert"));
    assert!(!rt.revert_input("quantity").expect("already reverted"));
    assert!(matches!(
        rt.revert_input("unknown"),
        Err(RuntimeError::UnknownInput { .. })
    ));
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );

    rt.set_input("price", InputValue::empty())
        .expect("empty price");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(0.0)
    );
}

#[test]
fn reset_clears_inputs_results_and_workflow_state() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("quantity");
    rt.recalculate().expect("recalc");
    let rev_before_reset = rt.revision();
    rt.reset();
    assert!(rt.revision() < rev_before_reset);
    assert_eq!(rt.revision(), rt.base_revision());
    assert!(rt.current_inputs().is_empty());
    assert_eq!(rt.overlay_cells().count(), 0);
    assert!(rt.error_cells().is_empty());
    assert!(rt.error_analysis().is_none());
    assert!(rt.is_dirty());
    assert_eq!(rt.session_state(), SessionState::Ready);
    rt.recalculate().expect("recalc base");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
}

#[test]
fn snapshot_restore_what_if_and_session_isolation() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("quantity");
    rt.recalculate().expect("recalc");
    let snapshot = rt.snapshot();
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(47.5)
    );

    rt.set_input("quantity", InputValue::number(10.0).expect("finite"))
        .expect("quantity");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(95.0)
    );

    rt.restore(snapshot).expect("restore");
    assert_eq!(
        rt.read_output("total").expect("restored"),
        OutputValue::Number(47.5)
    );
    assert_eq!(
        rt.current_inputs().get("quantity"),
        Some(&InputValue::Number(5.0))
    );

    // Two sessions with the same base document do not leak state.
    let doc = quote_workbook().build_document();
    let mut a = runtime(doc.clone(), quote_manifest());
    let mut b = runtime(doc, quote_manifest());
    a.set_input("quantity", InputValue::number(50.0).expect("finite"))
        .expect("a");
    assert!(b.current_inputs().is_empty());
    b.recalculate().expect("b recalc");
    a.recalculate().expect("a recalc");
    assert_eq!(
        b.read_output("total").expect("b total"),
        OutputValue::Number(19.0)
    );
}

#[test]
fn range_matrix_input_output_and_single_cell_array_output() {
    let manifest = BindingManifest::new()
        .with_input(
            InputBinding::new(
                "grid",
                BindingTarget::range("Sheet1", "A1:B2").expect("range"),
                BindingType::matrix(BindingType::Number),
            )
            .with_shape(BindingShape::matrix_of(2, 2)),
        )
        .with_output(OutputBinding::new(
            "grid_out",
            BindingTarget::range("Sheet1", "D1:E2").expect("range"),
            BindingType::matrix(BindingType::Number),
        ))
        .with_output(OutputBinding::new(
            "array_out",
            BindingTarget::cell("Sheet1", "G1").expect("target"),
            BindingType::matrix(BindingType::Number),
        ));
    let doc = TestWorkbook::new("matrix-runtime")
        .number("Sheet1", "A1", 1.0)
        .number("Sheet1", "A2", 2.0)
        .number("Sheet1", "B1", 3.0)
        .number("Sheet1", "B2", 4.0)
        .formula("Sheet1", "C1", "=SUM(A1:B2)")
        .formula("Sheet1", "D1", "=A1*10")
        .formula("Sheet1", "E1", "=B1*10")
        .formula("Sheet1", "D2", "=A2*10")
        .formula("Sheet1", "E2", "=B2*10")
        .formula("Sheet1", "G1", "=SEQUENCE(2,2)")
        .build_document();
    let mut rt = runtime(doc, manifest);
    let matrix = InputValue::matrix(
        2,
        2,
        vec![
            InputValue::number(5.0).expect("finite"),
            InputValue::number(6.0).expect("finite"),
            InputValue::number(7.0).expect("finite"),
            InputValue::number(8.0).expect("finite"),
        ],
    )
    .expect("matrix");
    rt.set_input("grid", matrix.clone()).expect("grid");
    rt.recalculate().expect("recalc");

    let OutputValue::Matrix(grid_out) = rt.read_output("grid_out").expect("grid out") else {
        panic!("expected matrix output");
    };
    assert_eq!((grid_out.rows(), grid_out.cols()), (2, 2));
    assert_eq!(
        grid_out.values(),
        &[
            OutputValue::Number(50.0),
            OutputValue::Number(60.0),
            OutputValue::Number(70.0),
            OutputValue::Number(80.0)
        ]
    );
    let OutputValue::Matrix(array_out) = rt.read_output("array_out").expect("array out") else {
        panic!("expected array output");
    };
    assert_eq!((array_out.rows(), array_out.cols()), (2, 2));
    assert_eq!(array_out.values()[0], OutputValue::Number(1.0));
    assert_eq!(array_out.values()[3], OutputValue::Number(4.0));

    // Wrong matrix dimensions are rejected atomically.
    let before = rt.current_inputs().clone();
    let wrong = InputValue::matrix(1, 2, vec![InputValue::integer(1), InputValue::integer(2)])
        .expect("matrix");
    assert!(matches!(
        rt.set_input("grid", wrong),
        Err(RuntimeError::InputConversion { .. })
    ));
    assert_eq!(rt.current_inputs(), &before);
}

#[test]
fn defined_name_table_region_outputs_and_introspection() {
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total_named",
            BindingTarget::defined_name("Total"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "table_data",
            BindingTarget::table_region("Sales", TableRegionKind::Data),
            BindingType::matrix(BindingType::Number),
        ));
    let doc = TestWorkbook::new("named-table")
        .number("Sheet1", "A1", 2.0)
        .formula("Sheet1", "A2", "=A1*5")
        .defined_name("Total", "=Sheet1!$A$2")
        .table("Sales", "Sheet1", "D1:E3", &["Qty", "Amt"], true, false)
        .number("Sheet1", "D2", 1.0)
        .number("Sheet1", "E2", 20.0)
        .number("Sheet1", "D3", 2.0)
        .number("Sheet1", "E3", 40.0)
        .build_document();
    let mut rt = runtime(doc, manifest);
    rt.set_input("quantity", InputValue::number(7.0).expect("finite"))
        .expect("quantity");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total_named").expect("named"),
        OutputValue::Number(35.0)
    );
    let OutputValue::Matrix(data) = rt.read_output("table_data").expect("table") else {
        panic!("expected table matrix");
    };
    assert_eq!(
        data.values(),
        &[
            OutputValue::Number(1.0),
            OutputValue::Number(20.0),
            OutputValue::Number(2.0),
            OutputValue::Number(40.0)
        ]
    );

    let deps = rt.input_to_output_dependencies();
    assert!(
        deps.get("quantity")
            .expect("quantity deps")
            .contains(&"total_named".to_owned())
    );
    assert_eq!(rt.outputs_affected_by_input("quantity"), deps["quantity"]);
}

#[test]
fn direct_cell_inputs_formula_protection_and_overrides() {
    let document = quote_workbook().build_document();
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "total",
        BindingTarget::cell("Sheet1", "A3").expect("target"),
        BindingType::Number,
    ));
    let mut rt = runtime(document.clone(), manifest.clone());
    assert!(matches!(
        rt.set_cell_input(
            "Sheet1",
            addr("A3"),
            InputValue::number(99.0).expect("finite")
        ),
        Err(RuntimeError::FormulaProtected { .. })
    ));
    rt.set_cell_input(
        "Sheet1",
        addr("A1"),
        InputValue::number(4.0).expect("finite"),
    )
    .expect("A1 overlay");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(38.0)
    );

    let options = RuntimeOptions::new().with_allow_direct_formula_overwrite(true);
    let mut rt2 = runtime_with(document, manifest, options);
    rt2.set_cell_inputs([
        CellInput::new(
            "Sheet1",
            addr("A1"),
            InputValue::number(4.0).expect("finite"),
        ),
        CellInput::new(
            "Sheet1",
            addr("A3"),
            InputValue::number(999.0).expect("finite"),
        ),
    ])
    .expect("overlays");
    rt2.recalculate().expect("recalc");
    assert_eq!(
        rt2.read_output("total").expect("total"),
        OutputValue::Number(999.0)
    );
    let wrong_shape =
        InputValue::matrix(2, 1, vec![InputValue::integer(1), InputValue::integer(2)])
            .expect("matrix");
    assert!(matches!(
        rt2.set_cell_input("Sheet1", addr("A1"), wrong_shape),
        Err(RuntimeError::InvalidCellInput { .. })
    ));
    rt2.reset();
    rt2.recalculate().expect("recalc base");
    assert_eq!(
        rt2.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
}

#[test]
fn input_overwrite_policy_allows_formula_overlay() {
    let manifest = BindingManifest::new()
        .with_input(
            InputBinding::new(
                "override_total",
                BindingTarget::cell("Sheet1", "A3").expect("target"),
                BindingType::Number,
            )
            .with_overwrite_policy(OverwritePolicy::AllowFormulaOverwrite),
        )
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ));
    let mut rt = runtime(quote_workbook().build_document(), manifest);
    rt.set_input("override_total", InputValue::number(100.0).expect("finite"))
        .expect("override");
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(100.0)
    );
}

#[test]
fn limits_max_inputs_max_input_bytes_and_fuel_per_call() {
    let manifest = quote_manifest();
    let error = WorkbookRuntime::new(
        quote_workbook().build_document(),
        manifest.clone(),
        RuntimeOptions::new().with_limits(Limits::default().with_max_inputs(1)),
    )
    .expect_err("max_inputs exceeded");
    assert!(matches!(
        error,
        RuntimeError::LimitExceeded {
            limit: "max_inputs",
            ..
        }
    ));

    let mut rt = runtime_with(
        quote_workbook().build_document(),
        manifest,
        RuntimeOptions::new().with_limits(Limits::default().with_max_input_bytes(10)),
    );
    let error = rt
        .set_input("quantity", InputValue::number(3.0).expect("finite"))
        .expect_err("input bytes limit");
    assert!(matches!(
        error,
        RuntimeError::LimitExceeded {
            limit: "max_input_bytes",
            ..
        }
    ));
    assert!(rt.current_inputs().is_empty());

    let mut fuel_rt = runtime(quote_workbook().build_document(), quote_manifest());
    let error = fuel_rt
        .recalculate_with_limits(&Limits::default().with_max_eval_steps(1))
        .expect_err("fuel exhausted");
    match error {
        RuntimeError::Eval(teburu_calc::EvalError::FuelExhausted { limit }) => {
            assert_eq!(limit, 1);
        }
        other => panic!("unexpected error: {other}"),
    }
    assert!(fuel_rt.is_dirty());
    let summary = fuel_rt.recalculate().expect("fresh fuel next call");
    assert_eq!(summary.evaluated, 2);
    assert_eq!(
        fuel_rt.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
}

#[test]
fn runtime_output_errors_as_values_vs_conversion_errors() {
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "err_out",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "bad_text",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ));
    let doc = TestWorkbook::new("output-errors")
        .text("Sheet1", "A1", "hello")
        .formula("Sheet1", "A2", "=1/0")
        .build_document();
    let mut rt = runtime(doc, manifest);
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("err_out").expect("excel error is data"),
        OutputValue::Error(teburu_core::ExcelError::Div0)
    );
    assert!(matches!(
        rt.read_output("bad_text"),
        Err(RuntimeError::OutputConversion { .. })
    ));

    let analysis = rt.error_analysis().expect("analysis");
    assert_eq!(analysis.error_cells.len(), 1);
    let cell = &analysis.error_cells[0];
    assert_eq!(cell.error, teburu_core::ExcelError::Div0);
    assert_eq!(cell.kind, ErrorKind::DivisionByZero);
    assert!(cell.is_root_cause);
}

#[test]
fn date_binding_runtime_both_date_systems() {
    for (system, expected_serial) in [
        (DateSystem::Date1900, 36_526.0),
        (DateSystem::Date1904, 35_064.0),
    ] {
        let manifest = BindingManifest::new()
            .with_input(InputBinding::new(
                "start",
                BindingTarget::cell("Sheet1", "A1").expect("target"),
                BindingType::Date,
            ))
            .with_output(OutputBinding::new(
                "next_day",
                BindingTarget::cell("Sheet1", "B1").expect("target"),
                BindingType::Date,
            ));
        let doc = TestWorkbook::new("dates")
            .calc_settings(CalcSettings::default().with_date_system(system))
            .formula("Sheet1", "B1", "=A1+1")
            .build_document();
        let mut rt = runtime(doc, manifest);
        rt.set_input("start", InputValue::Date(date(2000, 1, 1)))
            .expect("date input");
        rt.recalculate().expect("recalc");
        assert_eq!(
            rt.read_output("next_day").expect("next day"),
            OutputValue::Date(date(2000, 1, 2))
        );
        let serial_cell = rt.overlay_cells().find_map(|(_, value)| value.as_number());
        assert_eq!(serial_cell, Some(expected_serial));
    }
}

#[test]
fn recalc_summary_is_deterministic_and_repeat_changed_zero() {
    let mut a = runtime(quote_workbook().build_document(), quote_manifest());
    let mut b = runtime(quote_workbook().build_document(), quote_manifest());
    a.set_input("quantity", InputValue::number(3.0).expect("finite"))
        .expect("a");
    b.set_input("quantity", InputValue::number(3.0).expect("finite"))
        .expect("b");
    let first_a = a.recalculate().expect("recalc a");
    let first_b = b.recalculate().expect("recalc b");
    assert_eq!(first_a.evaluated, first_b.evaluated);
    assert_eq!(first_a.changed, first_b.changed);
    assert_eq!(first_a.error_cells, first_b.error_cells);
    assert_eq!(first_a.diagnostics, first_b.diagnostics);
    let second = a.recalculate().expect("repeat recalc");
    assert_eq!(second.evaluated, first_a.evaluated);
    assert_eq!(second.changed, 0);
    assert_eq!(second.generation, first_a.generation + 1);
}

#[test]
fn export_session_requires_fresh_and_is_plain_data() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    assert!(matches!(
        rt.export_session(),
        Err(RuntimeError::EvaluationStale)
    ));
    rt.set_input("quantity", InputValue::number(5.0).expect("finite"))
        .expect("input");
    rt.recalculate().expect("recalc");
    let export = rt.export_session().expect("export");
    assert_eq!(export.state, SessionState::Ready);
    assert_eq!(
        export.inputs.get("quantity"),
        Some(&InputValue::Number(5.0))
    );
    assert_eq!(
        export.outputs.get("total"),
        Some(&OutputValue::Number(47.5))
    );
    assert!(export.messages.is_empty());
    assert!(!export.dirty);
    assert_eq!(export.base_revision, rt.base_revision());
    assert_eq!(export.working_revision, rt.revision());
}

#[test]
fn setting_same_input_is_unchanged_and_revision_does_not_advance() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    let first = rt
        .set_input("quantity", InputValue::number(2.0).expect("finite"))
        .expect("first");
    assert_eq!((first.applied, first.unchanged), (1, 0));
    let rev = rt.revision();
    let second = rt
        .set_input("quantity", InputValue::number(2.0).expect("finite"))
        .expect("second");
    assert_eq!((second.applied, second.unchanged), (0, 1));
    assert_eq!(rt.revision(), rev);
    let third = rt
        .set_input("quantity", InputValue::number(2.0).expect("finite"))
        .expect("third");
    assert_eq!((third.applied, third.unchanged), (0, 1));
}

#[test]
fn runtime_construction_from_workbook_revision_and_injected_environment() {
    let workbook = quote_workbook().build_workbook();
    let mut rt = WorkbookRuntime::from_workbook(
        workbook,
        Revision::new(3),
        quote_manifest(),
        RuntimeOptions::default(),
    )
    .expect("from workbook");
    assert_eq!(rt.base_revision(), Revision::new(3));
    rt.recalculate().expect("recalc");
    assert_eq!(
        rt.read_output("total").expect("total"),
        OutputValue::Number(19.0)
    );
    let _ = CivilDate::new(2000, 1, 1).expect("date");
}

fn _assert_document_type(_: WorkbookDocument) {}

#[test]
fn warm_recalculations_match_a_new_runtime() {
    type Inputs<'a> = &'a [(&'a str, f64)];
    let workbook = || {
        TestWorkbook::new("warm")
            .add_sheet("Sheet1")
            .number("Sheet1", "A1", 1.0)
            .number("Sheet1", "A2", 2.0)
            .number("Sheet1", "D1", 10.0)
            .number("Sheet1", "D2", 20.0)
            .formula("Sheet1", "B1", "=10/A1")
            .formula("Sheet1", "B2", "=B1+A2")
            .formula("Sheet1", "B3", "=SUM(B1:B2)")
            .formula("Sheet1", "B4", "=MATCH(A2*10,D1:D2,0)")
            .formula("Sheet1", "B5", "=ROW(A1)")
            .formula("Sheet1", "B6", "=B7")
            .formula("Sheet1", "B7", "=B6")
            .build_document()
    };
    let recalculate = |rt: &mut WorkbookRuntime, inputs: Inputs<'_>| {
        for (cell, value) in inputs {
            rt.set_cell_input("Sheet1", addr(cell), InputValue::Number(*value))
                .expect("input");
        }
        rt.recalculate().expect("recalc")
    };
    let overlay = |rt: &WorkbookRuntime| {
        let mut overlay = rt.calculation_overlay().expect("overlay").clone();
        overlay.calculation_revision = 0;
        overlay.calculation_epoch = 0;
        overlay
    };
    let mut warm = runtime(workbook(), BindingManifest::new());
    recalculate(&mut warm, &[]);
    // Errors appear and go away. D2 is inside the lookup range.
    let steps: [Inputs<'_>; 5] = [
        &[("A1", 5.0)],
        &[("A1", 0.0)],
        &[("A1", 2.0), ("A2", 1.0)],
        &[("D2", 30.0)],
        &[("A2", 3.0)],
    ];
    let mut inputs = Vec::new();
    for step in steps {
        inputs.extend_from_slice(step);
        let summary = recalculate(&mut warm, step);
        let mut fresh = runtime(workbook(), BindingManifest::new());
        let expected = recalculate(&mut fresh, &inputs);
        assert_eq!(warm.error_analysis(), fresh.error_analysis());
        assert_eq!(summary.error_cells, expected.error_cells);
        assert_eq!(overlay(&warm), overlay(&fresh));
        let written = warm.calculation_overlay().expect("overlay");
        assert_eq!(written.calculation_epoch, summary.generation);
        assert_eq!(written.calculation_revision, warm.revision().get());
    }
}

#[test]
fn replace_base_document_revalidates_direct_inputs_and_rebuilds_overlays() {
    use teburu_core::workbook::DefinedName;

    let build_doc = |rate_ref: &str, protect_a1: bool| {
        let mut builder = TestWorkbook::new("replace-base")
            .number("Sheet1", "B1", 10.0)
            .number("Sheet1", "C1", 25.0)
            .formula("Sheet1", "D1", "=A1+Rate");
        builder = if protect_a1 {
            builder.formula("Sheet1", "A1", "=1+1")
        } else {
            builder.number("Sheet1", "A1", 2.0)
        };
        let mut wb = builder.build_workbook();
        wb.add_defined_name(
            DefinedName::new("Rate", teburu_core::DefinedNameScope::Workbook, rate_ref)
                .expect("defined name"),
        )
        .expect("add name");
        let package = teburu_core::Package::from_parts(Vec::new(), None).expect("package");
        WorkbookDocument::new(package, wb, teburu_core::Limits::default()).expect("doc")
    };

    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "rate",
            BindingTarget::defined_name("Rate"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "sum",
            BindingTarget::cell("Sheet1", "D1").expect("out"),
            BindingType::Number,
        ));

    let mut rt = runtime(build_doc("Sheet1!$B$1", false), manifest);
    rt.set_input("rate", InputValue::Number(5.0)).expect("rate");
    rt.set_cell_input("Sheet1", addr("A1"), InputValue::Number(3.0))
        .expect("direct a1");
    rt.recalculate().expect("recalc 1");
    assert_eq!(
        rt.read_output("sum").expect("sum 1"),
        OutputValue::Number(8.0)
    );

    // Replacing with a workbook that places a formula at A1 must fail closed without mutation.
    let err = rt
        .replace_base_document(build_doc("Sheet1!$B$1", true))
        .expect_err("formula protection on direct input");
    assert!(matches!(err, RuntimeError::FormulaProtected { .. }));
    assert!(rt.recalculate().is_ok());
    assert_eq!(
        rt.read_output("sum").expect("unchanged"),
        OutputValue::Number(8.0)
    );

    // Moving Rate from B1 to C1 must rebuild overlays so D1 reads 5 + 3 = 8 and B1 is not overlaid.
    let moved = build_doc("Sheet1!$C$1", false).with_revision_preserving_baseline(Revision::new(2));
    rt.replace_base_document(moved).expect("move defined name");
    rt.recalculate().expect("recalc 2");
    assert_eq!(
        rt.read_output("sum").expect("sum 2"),
        OutputValue::Number(8.0)
    );
}

#[test]
fn restore_is_atomic_and_clears_last_recalc_summary() {
    use teburu_graph::overlay::GraphComputationOverlay;

    let mut rt = WorkbookRuntime::new(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::default()
            .with_limits(teburu_core::Limits::default().with_max_input_bytes(16)),
    )
    .expect("runtime");
    rt.set_input("quantity", InputValue::Number(3.0))
        .expect("qty");
    rt.recalculate().expect("recalc");
    assert!(rt.last_recalc_summary().is_some());
    let good_snapshot = rt.snapshot();

    // Valid restore clears stale last_recalc_summary.
    rt.set_input("quantity", InputValue::Number(9.0))
        .expect("qty 9");
    rt.recalculate().expect("recalc 2");
    assert!(rt.last_recalc_summary().is_some());
    rt.restore(good_snapshot.clone()).expect("restore good");
    assert!(rt.last_recalc_summary().is_none());
    assert_eq!(
        rt.read_output("total").expect("restored output"),
        OutputValue::Number(28.5)
    );

    // Snapshot with oversized direct input fails atomically.
    let sheet_id = rt.base_document().workbook().sheets()[0].id().clone();
    let mut bad_size = good_snapshot.clone();
    bad_size
        .inputs
        .insert("quantity".to_owned(), InputValue::Number(1.0));
    bad_size.direct_inputs.insert(
        (sheet_id.clone(), addr("Z9")),
        InputValue::text("this string exceeds sixteen bytes"),
    );
    assert!(matches!(
        rt.restore(bad_size),
        Err(RuntimeError::LimitExceeded {
            limit: "max_input_bytes",
            ..
        })
    ));
    assert_eq!(
        rt.read_output("total").expect("still restored"),
        OutputValue::Number(28.5)
    );

    // Snapshot with invalid computation_overlay fails atomically.
    let mut bad_overlay = good_snapshot.clone();
    bad_overlay
        .inputs
        .insert("quantity".to_owned(), InputValue::Number(1.0));
    let mut invalid_comp = GraphComputationOverlay::default();
    invalid_comp
        .dynamic_edges
        .push(teburu_graph::overlay::DynamicDependencyOverlay {
            dependent_sheet_id: sheet_id.clone(),
            dependent_address: addr("A1"),
            function: String::new(),
            target_sheet_id: sheet_id,
            target_sheet_name: "Sheet1".to_owned(),
            bounds: teburu_core::address::RangeRef::parse_a1("A1:A1").expect("range"),
        });
    bad_overlay.computation_overlay = Some(invalid_comp);
    assert!(matches!(
        rt.restore(bad_overlay),
        Err(RuntimeError::InvalidState { .. })
    ));
    assert_eq!(
        rt.read_output("total")
            .expect("unchanged after bad overlay"),
        OutputValue::Number(28.5)
    );
}
