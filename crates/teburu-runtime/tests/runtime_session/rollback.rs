use crate::common::TestWorkbook;
use teburu_core::limits::Limits;
use teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
    OutputValue, RecalcMode, RuntimeError, RuntimeOptions, WorkbookRuntime,
};

fn multipass_spill_workbook() -> (teburu_core::document::WorkbookDocument, BindingManifest) {
    // Pass 1 evaluates B1 = SEQUENCE(A1), expanding spill range B1:B5 when A1 = 5.
    // Pass 2 evaluates C1 = B3 (spilled cell) and D1 = SUM(SEQUENCE(IF(C1>0, 200, 1))),
    // which exhausts a tight fuel budget in Pass 2 AFTER Pass 1 has mutated session
    // evaluation/spills.
    let doc = TestWorkbook::new("MultipassSpill")
        .number("Sheet1", "A1", 2.0)
        .number("Sheet1", "Z1", 10.0)
        .formula("Sheet1", "B1", "=SEQUENCE(A1)")
        .formula("Sheet1", "C1", "=B3+0")
        .formula("Sheet1", "D1", "=SUM(SEQUENCE(IF(C1>0,200,1)))")
        .formula("Sheet1", "E1", "=Z1+1")
        .build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "rows",
            BindingTarget::cell("Sheet1", "A1").expect("A1"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "other",
            BindingTarget::cell("Sheet1", "Z1").expect("Z1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "spilled_b3",
            BindingTarget::cell("Sheet1", "C1").expect("C1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "heavy_sum",
            BindingTarget::cell("Sheet1", "D1").expect("D1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "side_out",
            BindingTarget::cell("Sheet1", "E1").expect("E1"),
            BindingType::Number,
        ));
    (doc, manifest)
}

#[test]
fn failed_pass2_recalc_drops_mutated_session_for_manual_retry_and_auto_rollback() {
    let (doc, manifest) = multipass_spill_workbook();

    // 1. Manual mode: Pass 1 expands spill B1:B5, Pass 2 hits FuelExhausted.
    // Retrying with full limits must NOT see a stale session with unchanged overlays
    // or leaked Pass-1 state, and must match a fresh runtime identically.
    let mut manual = WorkbookRuntime::new(
        doc.clone(),
        manifest.clone(),
        RuntimeOptions::default().with_recalc_mode(RecalcMode::Manual),
    )
    .expect("manual runtime");
    manual.recalculate().expect("initial warm recalc");
    assert_eq!(
        manual.read_output("spilled_b3").expect("C1 initial"),
        OutputValue::Number(0.0)
    );
    assert_eq!(
        manual.read_output("heavy_sum").expect("D1 initial"),
        OutputValue::Number(1.0)
    );

    manual
        .set_input("rows", InputValue::Number(5.0))
        .expect("set rows=5");
    let tight = Limits::default().with_max_eval_steps(25);
    let err = manual
        .recalculate_with_limits(&tight)
        .expect_err("Pass 2 must exhaust fuel");
    assert!(matches!(err, RuntimeError::Eval(_)), "got {err:?}");

    // Retry with normal limits: must rebuild cleanly and compute C1=3, D1=20100.
    manual.recalculate().expect("retry with normal limits");
    let mut fresh_5 = WorkbookRuntime::new(
        doc.clone(),
        manifest.clone(),
        RuntimeOptions::default().with_recalc_mode(RecalcMode::Manual),
    )
    .expect("fresh_5");
    fresh_5
        .set_input("rows", InputValue::Number(5.0))
        .expect("fresh set rows=5");
    fresh_5.recalculate().expect("fresh recalc");

    assert_eq!(
        manual.read_output("spilled_b3").expect("manual C1"),
        OutputValue::Number(3.0)
    );
    assert_eq!(
        manual.read_output("heavy_sum").expect("manual D1"),
        OutputValue::Number(20_100.0)
    );
    assert_eq!(
        manual.read_outputs().expect("manual all"),
        fresh_5.read_outputs().expect("fresh_5 all")
    );
    assert_eq!(
        manual.calculation_overlay().cloned(),
        fresh_5.calculation_overlay().map(|o| {
            let mut copy = o.clone();
            copy.calculation_epoch = manual
                .calculation_overlay()
                .expect("manual overlay")
                .calculation_epoch;
            copy
        })
    );

    // 2. Auto mode: warm runtime with tight limits fails in Pass 2 on set_input("rows", 5).
    // Rollback must drop the partially-mutated session so a subsequent unrelated input
    // edit (`other = 42`) matches a fresh runtime with `rows = 2, other = 42` identically.
    let mut auto = WorkbookRuntime::new(
        doc.clone(),
        manifest.clone(),
        RuntimeOptions::default()
            .with_recalc_mode(RecalcMode::Auto)
            .with_limits(tight.clone()),
    )
    .expect("auto runtime");
    auto.recalculate().expect("initial auto recalc");
    let before_auto_snap = auto.snapshot();
    assert!(
        before_auto_snap
            .evaluation
            .as_ref()
            .is_some_and(|eval| eval.trace.passes > 0 && !eval.trace.cells.is_empty())
    );
    let auto_err = auto
        .set_input("rows", InputValue::Number(5.0))
        .expect_err("auto Pass 2 must exhaust fuel and roll back");
    assert!(
        matches!(auto_err, RuntimeError::Eval(_)),
        "got {auto_err:?}"
    );
    assert_eq!(auto.snapshot(), before_auto_snap);
    assert_eq!(
        auto.read_output("spilled_b3").expect("rolled back C1"),
        OutputValue::Number(0.0)
    );
    assert_eq!(
        auto.read_output("heavy_sum").expect("rolled back D1"),
        OutputValue::Number(1.0)
    );

    // Mutate an unrelated cell so Auto recalcs again; B1 must NOT retain Pass-1's 5-row spill.
    auto.set_input("other", InputValue::Number(42.0))
        .expect("unrelated input succeeds after rollback");
    let mut fresh_rolled = WorkbookRuntime::new(
        doc,
        manifest,
        RuntimeOptions::default()
            .with_recalc_mode(RecalcMode::Auto)
            .with_limits(tight),
    )
    .expect("fresh_rolled");
    fresh_rolled
        .set_input("other", InputValue::Number(42.0))
        .expect("fresh other=42");

    assert_eq!(
        auto.read_outputs().expect("auto all"),
        fresh_rolled.read_outputs().expect("fresh_rolled all")
    );
    assert_eq!(
        auto.read_output("spilled_b3").expect("C1 still 0"),
        OutputValue::Number(0.0)
    );
    assert_eq!(
        auto.read_output("side_out").expect("E1 updated"),
        OutputValue::Number(43.0)
    );
    assert_eq!(
        auto.calculation_overlay().expect("auto overlay").spills,
        fresh_rolled
            .calculation_overlay()
            .expect("fresh overlay")
            .spills
    );
}

#[test]
fn warm_in_place_sparse_diff_matches_fresh_runtime_and_handles_error_transitions() {
    let build_doc = || {
        let mut wb = TestWorkbook::new("SparseWarm").number("Sheet1", "A1", 2.0);
        for row in 1..=25 {
            wb = wb
                .number("Sheet1", &format!("B{row}"), f64::from(row))
                .formula("Sheet1", &format!("C{row}"), &format!("=B{row}*2+1"));
        }
        wb.formula("Sheet1", "D1", "=10/A1")
            .formula("Sheet1", "D2", "=D1+5")
            .formula("Sheet1", "D3", "=A1*3")
            .build_document()
    };
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "x",
            BindingTarget::cell("Sheet1", "A1").expect("A1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "ratio",
            BindingTarget::cell("Sheet1", "D1").expect("D1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "D2").expect("D2"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "triple",
            BindingTarget::cell("Sheet1", "D3").expect("D3"),
            BindingType::Number,
        ));
    let normalize_overlay = |rt: &WorkbookRuntime| {
        let mut overlay = rt.calculation_overlay().expect("overlay").clone();
        overlay.calculation_revision = 0;
        overlay.calculation_epoch = 0;
        overlay
    };

    let doc = build_doc();
    let mut warm = WorkbookRuntime::new(doc.clone(), manifest.clone(), RuntimeOptions::default())
        .expect("warm runtime");
    let first = warm.recalculate().expect("initial");
    assert!(first.full);
    assert_eq!(first.evaluated, 28);
    assert_eq!(first.changed, 28);
    assert_eq!(first.error_cells, 0);

    // 3 dirty cells out of 28 exercises the sparse in-place diff path (3 * 4 < 28).
    for (input, expected_changed, expected_errors) in [
        (5.0, 3usize, 0usize),
        (5.0, 0, 0),
        (0.0, 3, 2),
        (10.0, 3, 0),
    ] {
        warm.set_input("x", InputValue::Number(input))
            .expect("set x");
        let summary = warm.recalculate().expect("warm recalc");
        assert!(!summary.full);
        assert_eq!(summary.evaluated, 28);
        assert_eq!(summary.changed, expected_changed);
        assert_eq!(summary.error_cells, expected_errors);

        let mut fresh =
            WorkbookRuntime::new(doc.clone(), manifest.clone(), RuntimeOptions::default())
                .expect("fresh runtime");
        fresh
            .set_input("x", InputValue::Number(input))
            .expect("fresh set x");
        fresh.recalculate().expect("fresh recalc");

        assert_eq!(
            warm.read_outputs().expect("warm outputs"),
            fresh.read_outputs().expect("fresh outputs")
        );
        assert_eq!(warm.error_analysis(), fresh.error_analysis());
        assert_eq!(normalize_overlay(&warm), normalize_overlay(&fresh));
        let warm_cells: Vec<_> = warm
            .evaluated_cells()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let fresh_cells: Vec<_> = fresh
            .evaluated_cells()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        assert_eq!(warm_cells, fresh_cells);
        assert_eq!(
            warm.snapshot().evaluation.expect("warm snap").values,
            fresh.snapshot().evaluation.expect("fresh snap").values
        );
    }
}

#[test]
fn warm_in_place_sparse_falls_back_when_spill_appears_and_disappears() {
    let mut wb = TestWorkbook::new("DynamicSpillAppear").number("Sheet1", "A1", 1.0);
    for row in 1..=25 {
        wb = wb
            .number("Sheet1", &format!("B{row}"), f64::from(row))
            .formula("Sheet1", &format!("C{row}"), &format!("=B{row}*2"));
    }
    let doc = wb
        .formula("Sheet1", "D1", "=IF(A1>1,SEQUENCE(3),1)")
        .build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "mode",
            BindingTarget::cell("Sheet1", "A1").expect("A1"),
            BindingType::Number,
        ))
        .with_output(
            OutputBinding::new(
                "out",
                BindingTarget::spill("Sheet1", "D1").expect("D1"),
                BindingType::matrix(BindingType::Number),
            )
            .with_shape(teburu_runtime::BindingShape::matrix()),
        );
    let mut rt =
        WorkbookRuntime::new(doc.clone(), manifest.clone(), RuntimeOptions::default()).expect("rt");
    let first = rt.recalculate().expect("initial");
    assert_eq!(first.spill_count, 0);
    assert_eq!(first.evaluated, 26);

    // A1=2 introduces a 3-row spill (D1=1 unchanged, D2=2 and D3=3 added).
    rt.set_input("mode", InputValue::Number(2.0))
        .expect("mode=2");
    let expanded = rt.recalculate().expect("spill appear");
    assert_eq!(expanded.spill_count, 1);
    assert_eq!(expanded.evaluated, 28);
    assert_eq!(expanded.changed, 2);

    let mut fresh = WorkbookRuntime::new(doc.clone(), manifest.clone(), RuntimeOptions::default())
        .expect("fresh");
    fresh
        .set_input("mode", InputValue::Number(2.0))
        .expect("fresh mode=2");
    fresh.recalculate().expect("fresh recalc");
    assert_eq!(
        rt.read_output("out").expect("rt spill"),
        fresh.read_output("out").expect("fresh spill")
    );
    assert_eq!(
        rt.calculation_overlay().expect("rt overlay").spills,
        fresh.calculation_overlay().expect("fresh overlay").spills
    );

    // A1=1 collapses the spill back to scalar 1 (D2 and D3 removed).
    rt.set_input("mode", InputValue::Number(1.0))
        .expect("mode=1");
    let collapsed = rt.recalculate().expect("spill collapse");
    assert_eq!(collapsed.spill_count, 0);
    assert_eq!(collapsed.evaluated, 26);
    assert_eq!(collapsed.changed, 2);
}

#[test]
fn warm_in_place_error_and_non_scalar_preserve_previous_evaluation() {
    // 1. Clean manual runtime whose retry fails with tight fuel must keep prior outputs/eval.
    let doc = TestWorkbook::new("VolatileFailure")
        .number("Sheet1", "A1", 7.0)
        .formula("Sheet1", "B1", "=SUM(SEQUENCE(100))+RAND()+A1")
        .build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "a",
            BindingTarget::cell("Sheet1", "A1").expect("A1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "b",
            BindingTarget::cell("Sheet1", "B1").expect("B1"),
            BindingType::Number,
        ));
    let mut rt = WorkbookRuntime::new(doc, manifest, RuntimeOptions::default()).expect("rt");
    rt.recalculate().expect("initial");
    let before_snap = rt.snapshot();
    assert!(
        before_snap
            .evaluation
            .as_ref()
            .is_some_and(|eval| eval.trace.passes > 0 && !eval.trace.cells.is_empty())
    );
    let before = rt.read_output("b").expect("before");
    let before_cells: Vec<_> = rt
        .evaluated_cells()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let tight = Limits::default().with_max_eval_steps(5);
    assert!(matches!(
        rt.recalculate_with_limits(&tight),
        Err(RuntimeError::Eval(_))
    ));
    assert!(!rt.is_dirty());
    assert_eq!(rt.read_output("b").expect("preserved output"), before);
    let after_cells: Vec<_> = rt
        .evaluated_cells()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    assert_eq!(after_cells, before_cells);
    assert_eq!(rt.snapshot(), before_snap);

    // 2. Non-scalar formula value (=LAMBDA(...)) preserves exact evaluation across recalc and error.
    let lambda_doc = TestWorkbook::new("LambdaValue")
        .number("Sheet1", "A1", 2.0)
        .formula("Sheet1", "B1", "=LAMBDA(x,x+A1)")
        .formula("Sheet1", "C1", "=SUM(SEQUENCE(A1*50))")
        .build_document();
    let lambda_manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "n",
            BindingTarget::cell("Sheet1", "A1").expect("A1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "sum",
            BindingTarget::cell("Sheet1", "C1").expect("C1"),
            BindingType::Number,
        ));
    let mut lrt = WorkbookRuntime::new(lambda_doc, lambda_manifest, RuntimeOptions::default())
        .expect("lambda rt");
    lrt.recalculate().expect("lambda initial");
    assert!(
        lrt.evaluated_cells()
            .any(|(_, value)| matches!(value, teburu_calc::Value::Lambda(_)))
    );
    lrt.set_input("n", InputValue::Number(3.0)).expect("n=3");
    assert!(matches!(
        lrt.recalculate_with_limits(&tight),
        Err(RuntimeError::Eval(_))
    ));
    assert!(
        lrt.evaluated_cells()
            .any(|(_, value)| matches!(value, teburu_calc::Value::Lambda(_)))
    );
    lrt.recalculate().expect("lambda retry");
    assert_eq!(
        lrt.read_output("sum").expect("sum"),
        OutputValue::Number(11_325.0)
    );
    assert!(
        lrt.evaluated_cells()
            .any(|(_, value)| matches!(value, teburu_calc::Value::Lambda(_)))
    );
}

#[test]
fn warm_in_place_iterative_error_preserves_full_snapshot_trace_and_iterative_reports() {
    use teburu_core::workbook::CalcSettings;

    let doc = TestWorkbook::new("IterativeRollback")
        .calc_settings(
            CalcSettings::default()
                .with_iterate(true)
                .with_iterate_count(20)
                .with_iterate_delta(0.001),
        )
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "B1", "=B1*0.5+A1")
        .formula("Sheet1", "C1", "=SUM(SEQUENCE(IF(A1>1,500,1)))")
        .build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "seed",
            BindingTarget::cell("Sheet1", "A1").expect("A1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "converged",
            BindingTarget::cell("Sheet1", "B1").expect("B1"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "heavy",
            BindingTarget::cell("Sheet1", "C1").expect("C1"),
            BindingType::Number,
        ));

    let tight = Limits::default().with_max_eval_steps(200);
    let mut auto = WorkbookRuntime::new(
        doc,
        manifest,
        RuntimeOptions::default()
            .with_recalc_mode(RecalcMode::Auto)
            .with_limits(tight),
    )
    .expect("iterative auto rt");
    auto.recalculate().expect("initial iterative recalc");
    let before_snap = auto.snapshot();
    let eval = before_snap.evaluation.as_ref().expect("initial eval");
    assert!(eval.trace.passes > 0);
    assert!(!eval.trace.cells.is_empty());
    assert!(
        !eval.iterative.is_empty(),
        "expected iterative SCC report in snapshot"
    );

    let err = auto
        .set_input("seed", InputValue::Number(5.0))
        .expect_err("tight fuel must fail and roll back");
    assert!(matches!(err, RuntimeError::Eval(_)), "got {err:?}");
    assert_eq!(auto.snapshot(), before_snap);
}
