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
    let auto_err = auto
        .set_input("rows", InputValue::Number(5.0))
        .expect_err("auto Pass 2 must exhaust fuel and roll back");
    assert!(
        matches!(auto_err, RuntimeError::Eval(_)),
        "got {auto_err:?}"
    );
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
