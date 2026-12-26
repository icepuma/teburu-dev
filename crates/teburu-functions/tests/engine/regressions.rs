//! Regression tests for eta-lambdas, compiled/tree parity, array lifting,
//! operator/helper fuel enforcement, imported spill edits, and tracing.

use super::*;
use teburu_calc::EvalError;
use teburu_core::sheet::{Cell, Formula, FormulaKind};

fn eval_compiled_and_tree(f: &Fixture, sheet: &str, formula: &str) -> Value {
    let mut wb_fixture = Fixture::new(&[sheet]);
    wb_fixture.workbook = f.workbook.clone();
    wb_fixture.set_formula(sheet, "Z1", formula);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env1 = MockEnvironment::default();
    let tree = evaluate_formula(
        &f.workbook,
        &registry,
        &mut env1,
        &limits,
        &f.sheet_id(sheet),
        formula,
    )
    .expect("tree eval")
    .value;
    let mut env2 = MockEnvironment::default();
    let wb = evaluate_workbook(&wb_fixture.workbook, &registry, &mut env2, &limits)
        .expect("compiled eval");
    let sheet_id = wb_fixture.sheet_id(sheet);
    let top_left = wb
        .cell_value(&sheet_id, CellAddr::parse_a1("Z1").unwrap())
        .cloned()
        .unwrap_or(Value::Empty);
    match &tree {
        Value::Array(arr) => {
            assert_eq!(
                top_left,
                arr.get(0, 0).cloned().unwrap_or(Value::Empty),
                "compiled top-left mismatch for {formula}"
            );
            for r in 0..arr.rows() {
                for c in 0..arr.cols() {
                    let cell = CellAddr::new(1 + r as u32, 26 + c as u32).unwrap();
                    let actual = wb
                        .cell_value(&sheet_id, cell)
                        .cloned()
                        .unwrap_or(Value::Empty);
                    assert_eq!(
                        actual,
                        arr.get(r, c).cloned().unwrap_or(Value::Empty),
                        "compiled spill mismatch at ({r},{c}) for {formula}"
                    );
                }
            }
        }
        other => assert_eq!(&top_left, other, "compiled scalar mismatch for {formula}"),
    }
    tree
}

#[test]
fn xleta_eta_lambdas_work_in_makearray_groupby_pivotby_and_hstack() {
    let mut f = Fixture::new(&["Sheet1"]);
    let sheet = f.sheet_id("Sheet1");
    f.set_text("Sheet1", "A1", "Cat");
    f.set_text("Sheet1", "B1", "Region");
    f.set_text("Sheet1", "C1", "Sales");
    for (row, cat, reg, val) in [
        (2, "A", "North", 10.0),
        (3, "A", "South", 30.0),
        (4, "B", "North", 60.0),
    ] {
        f.set_text("Sheet1", &format!("A{row}"), cat);
        f.set_text("Sheet1", &format!("B{row}"), reg);
        f.set_number("Sheet1", &format!("C{row}"), val);
    }

    // MAKEARRAY expects a 2-argument eta-lambda.
    let made = eval_compiled_and_tree(&f, "Sheet1", "=_xlfn.MAKEARRAY(2,3,_xleta.SUM)");
    let (rows, cols, values) = array_data(&made);
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(2.0),
            Value::Number(3.0),
            Value::Number(4.0),
            Value::Number(3.0),
            Value::Number(4.0),
            Value::Number(5.0),
        ]
    );
    let pow = eval_compiled_and_tree(&f, "Sheet1", "=_xlfn.MAKEARRAY(2,2,_xleta.POWER)");
    assert_eq!(
        array_data(&pow).2,
        vec![
            Value::Number(1.0),
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(4.0),
        ]
    );

    // GROUPBY / PIVOTBY with _xleta.PERCENTOF (2-arg basis denominator).
    let gb_pct = eval_compiled_and_tree(
        &f,
        "Sheet1",
        "=_xlfn.GROUPBY(A2:A4,C2:C4,_xleta.PERCENTOF,0,0)",
    );
    assert_eq!(
        array_data(&gb_pct),
        (
            2,
            2,
            vec![
                Value::Text("A".into()),
                Value::Number(0.4),
                Value::Text("B".into()),
                Value::Number(0.6),
            ]
        )
    );
    // Standalone _xleta.PERCENTOF bound via LET keeps arity 2.
    let let_pct = eval_compiled_and_tree(
        &f,
        "Sheet1",
        "=LET(f,_xleta.PERCENTOF,_xlfn.GROUPBY(A2:A4,C2:C4,f,0,0))",
    );
    assert_eq!(let_pct, gb_pct);

    let pb_pct = eval_compiled_and_tree(
        &f,
        "Sheet1",
        "=_xlfn.PIVOTBY(A2:A4,B2:B4,C2:C4,_xleta.PERCENTOF,0,0,,0,,,2)",
    );
    let (pr, pc, pvals) = array_data(&pb_pct);
    assert_eq!((pr, pc), (2, 3));
    assert_eq!(pvals[1], Value::Number(0.1));
    assert_eq!(pvals[2], Value::Number(0.3));
    assert_eq!(pvals[4], Value::Number(0.6));
    assert_eq!(pvals[5], Value::Number(0.0));

    // HSTACK(_xleta.SUM, _xleta.AVERAGE) preserves built-in headers (not "Lambda 1").
    let stacked = eval_compiled_and_tree(
        &f,
        "Sheet1",
        "=_xlfn.GROUPBY(A1:A4,C1:C4,_xlfn.HSTACK(_xleta.SUM,_xleta.AVERAGE),3,0)",
    );
    let (sr, sc, svals) = array_data(&stacked);
    assert_eq!((sr, sc), (3, 3));
    assert_eq!(svals[0], Value::Text("Cat".into()));
    assert_eq!(svals[1], Value::Text("Sales - SUM".into()));
    assert_eq!(svals[2], Value::Text("Sales - AVERAGE".into()));
    assert_eq!(svals[4], Value::Number(40.0));
    assert_eq!(svals[5], Value::Number(20.0));
    let _ = sheet;
}

#[test]
fn implicit_intersection_iferror_ifna_if_missing_and_1x1_criteria_parity() {
    let mut f = Fixture::new(&["Sheet1"]);
    for (row, a, b) in [(1, 10.0, 2.0), (2, 20.0, 0.0), (3, 30.0, 5.0)] {
        f.set_number("Sheet1", &format!("A{row}"), a);
        f.set_number("Sheet1", &format!("B{row}"), b);
    }
    f.set_text("Sheet1", "C1", "same");
    f.set_text("Sheet1", "C2", "same");
    f.set_text("Sheet1", "C3", "same");

    // @ implicit intersection on arrays matches across tree, compiled, and LET.
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=@SEQUENCE(3)"),
        Value::Number(1.0)
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=@{10,20,30}"),
        Value::Number(10.0)
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=LET(x,SEQUENCE(3),@x)"),
        Value::Number(1.0)
    );

    // IFERROR / IFNA lift elementwise over arrays and remain lazy when no error matches.
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=SUM(IFERROR(A1:A3/B1:B3,0))"),
        Value::Number(11.0)
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=LET(r,A1:A3/B1:B3,SUM(IFERROR(r,0)))"),
        Value::Number(11.0)
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(&f, "Sheet1", "=IFERROR({1,2},1/0)")).2,
        vec![Value::Number(1.0), Value::Number(2.0)]
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(
            &f,
            "Sheet1",
            "=IFNA({1,#N/A,#DIV/0!},99)"
        ))
        .2,
        vec![
            Value::Number(1.0),
            Value::Number(99.0),
            Value::Error(ExcelError::Div0),
        ]
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(
            &f,
            "Sheet1",
            "=IFERROR({1,#DIV/0!;3,#N/A},{10,20})"
        )),
        (
            2,
            2,
            vec![
                Value::Number(1.0),
                Value::Number(20.0),
                Value::Number(3.0),
                Value::Number(20.0),
            ]
        )
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(
            &f,
            "Sheet1",
            "=IFERROR({1,#DIV/0!},)"
        ))
        .2,
        vec![Value::Number(1.0), Value::Number(0.0)]
    );

    // IF(FALSE, 1, ) (explicit missing 3rd arg) -> 0, whereas IF(FALSE, 1) -> FALSE.
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=IF(FALSE,1)"),
        Value::Bool(false)
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=IF(FALSE,1,)"),
        Value::Number(0.0)
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=LET(x,FALSE,IF(x,1,))"),
        Value::Number(0.0)
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(
            &f,
            "Sheet1",
            "=IF({TRUE,FALSE},7,)"
        ))
        .2,
        vec![Value::Number(7.0), Value::Number(0.0)]
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(&f, "Sheet1", "=IF({TRUE,FALSE},7)")).2,
        vec![Value::Number(7.0), Value::Bool(false)]
    );

    // 1x1 Value::Array criteria (e.g. UNIQUE over identical values) in COUNTIF / SUMIF.
    assert_eq!(
        array_data(&eval_compiled_and_tree(
            &f,
            "Sheet1",
            "=COUNTIF(C1:C3,UNIQUE(C1:C3))"
        ))
        .2,
        vec![Value::Number(3.0)]
    );
    assert_eq!(
        array_data(&eval_compiled_and_tree(
            &f,
            "Sheet1",
            "=COUNTIF(A1:A3,{20})"
        ))
        .2,
        vec![Value::Number(1.0)]
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=SUMIF(C1:C3,UNIQUE(C1:C3),A1:A3)"),
        Value::Number(60.0)
    );
    assert_eq!(
        eval_compiled_and_tree(&f, "Sheet1", "=SUMIFS(A1:A3,C1:C3,{\"same\"})"),
        Value::Number(60.0)
    );
}

#[test]
fn array_operators_and_lift_unary_enforce_fuel_limits() {
    let f = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let sheet = f.sheet_id("Sheet1");

    for (formula, tight_budget) in [
        ("=SEQUENCE(100,1)+SEQUENCE(1,100)", 5_000u64),
        ("=-SEQUENCE(100,100)", 15_000u64),
        ("=SEQUENCE(100,100)%", 15_000u64),
        ("=ABS(SEQUENCE(100,100))", 15_000u64),
        ("=NOT(SEQUENCE(100,100))", 15_000u64),
    ] {
        let tight = Limits::default().with_max_eval_steps(tight_budget);
        let mut env = MockEnvironment::default();
        let err = evaluate_formula(&f.workbook, &registry, &mut env, &tight, &sheet, formula)
            .expect_err("expected FuelExhausted in tree eval");
        assert!(
            matches!(err, EvalError::FuelExhausted { .. }),
            "tree eval {formula}: got {err:?}"
        );

        let mut wb_f = Fixture::new(&["Sheet1"]);
        wb_f.set_formula("Sheet1", "A1", formula);
        let mut env2 = MockEnvironment::default();
        let err2 = evaluate_workbook(&wb_f.workbook, &registry, &mut env2, &tight)
            .expect_err("expected FuelExhausted in compiled eval");
        assert!(
            matches!(err2, EvalError::FuelExhausted { .. }),
            "compiled eval {formula}: got {err2:?}"
        );
    }
}

#[test]
fn imported_spill_edits_handle_pre_recalc_same_value_and_clear_restore() {
    let make_imported = || {
        let mut f = Fixture::new(&["Sheet1"]);
        let sheet = f.sheet_id("Sheet1");
        let range = RangeRef::parse_a1("A1:A3").unwrap();
        f.workbook.sheet_mut(&sheet).unwrap().data_mut().insert(
            CellAddr::parse_a1("A1").unwrap(),
            Cell::from_formula(Formula::new(
                "=SEQUENCE(3)",
                FormulaKind::dynamic_array(Some(range)),
            )),
        );
        f.set_number("Sheet1", "A2", 2.0);
        f.set_number("Sheet1", "A3", 3.0);
        (f.workbook, sheet)
    };
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let a1 = CellAddr::parse_a1("A1").unwrap();
    let a2 = CellAddr::parse_a1("A2").unwrap();
    let a3 = CellAddr::parse_a1("A3").unwrap();

    // Case 1: Editing cached spill child BEFORE first recalculate must obstruct spill.
    let (wb1, sheet1) = make_imported();
    let mut env1 = MockEnvironment::default();
    let mut s1 = teburu_calc::workbook_session_builder(wb1, registry.clone())
        .with_environment(&mut env1)
        .with_limits(&limits)
        .build();
    s1.set_cell_value(&sheet1, a2, CellValue::Number(99.0))
        .expect("pre-recalc edit");
    let r1 = s1.recalculate().expect("recalc");
    assert_eq!(
        r1.value(&sheet1, a1),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_eq!(
        r1.evaluation.spill_info(&sheet1, a1).unwrap().obstructed_by,
        Some(a2)
    );

    // Case 2: Typing the SAME scalar value as Excel's cached spill child obstructs spill.
    let (wb2, sheet2) = make_imported();
    let mut env2 = MockEnvironment::default();
    let mut s2 = teburu_calc::workbook_session_builder(wb2, registry.clone())
        .with_environment(&mut env2)
        .with_limits(&limits)
        .build();
    let _ = s2.recalculate().expect("initial");
    s2.set_cell_value(&sheet2, a2, CellValue::Number(2.0))
        .expect("same-value edit");
    let r2 = s2.recalculate().expect("recalc after same-value edit");
    assert_eq!(
        r2.value(&sheet2, a1),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_eq!(
        r2.evaluation.spill_info(&sheet2, a1).unwrap().obstructed_by,
        Some(a2)
    );

    // Case 3: Editing A3 reports obstruction at A3 (not stale sibling A2), and clearing A3 restores spill.
    let (wb3, sheet3) = make_imported();
    let mut env3 = MockEnvironment::default();
    let mut s3 = teburu_calc::workbook_session_builder(wb3, registry)
        .with_environment(&mut env3)
        .with_limits(&limits)
        .build();
    let _ = s3.recalculate().expect("initial");
    s3.set_cell_value(&sheet3, a3, CellValue::Number(77.0))
        .expect("edit A3");
    let blocked = s3.recalculate().expect("blocked");
    assert_eq!(
        blocked.value(&sheet3, a1),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_eq!(
        blocked
            .evaluation
            .spill_info(&sheet3, a1)
            .unwrap()
            .obstructed_by,
        Some(a3)
    );
    s3.clear_cell(&sheet3, a3).expect("clear A3");
    let restored = s3.recalculate().expect("restored");
    assert_eq!(restored.value(&sheet3, a1), Some(&Value::Number(1.0)));
    assert_eq!(restored.value(&sheet3, a2), Some(&Value::Number(2.0)));
    assert_eq!(restored.value(&sheet3, a3), Some(&Value::Number(3.0)));
    let full = s3.recalculate_full().expect("full");
    assert_eq!(restored.evaluation.values, full.evaluation.values);
}

#[test]
fn indirect_and_offset_precedent_traces_match_with_and_without_unrelated_overlay() {
    let mut f = Fixture::new(&["Sheet1"]);
    let sheet = f.sheet_id("Sheet1");
    f.set_number("Sheet1", "A1", 42.0);
    f.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")");
    f.set_formula("Sheet1", "B2", "=OFFSET(A1,0,0)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();

    let mut env1 = MockEnvironment::default();
    let plain = WorkbookEvaluator::new(&f.workbook, &registry, &mut env1, &limits)
        .evaluate_all()
        .expect("plain");

    let mut env2 = MockEnvironment::default();
    let mut with_overlay = WorkbookEvaluator::new(&f.workbook, &registry, &mut env2, &limits);
    with_overlay.set_overlay(
        sheet.clone(),
        CellAddr::parse_a1("Z99").unwrap(),
        Value::Number(1.0),
    );
    let overlaid = with_overlay.evaluate_all().expect("overlaid");

    for cell in ["B1", "B2"] {
        let key = (sheet.clone(), CellAddr::parse_a1(cell).unwrap());
        assert_eq!(
            plain.trace.cells.get(&key).map(|t| &t.precedents),
            overlaid.trace.cells.get(&key).map(|t| &t.precedents),
            "trace precedents diverged for {cell}"
        );
        assert!(
            plain.trace.cells[&key]
                .precedents
                .iter()
                .any(|p| p.bounds.contains(CellAddr::parse_a1("A1").unwrap())),
            "expected A1 precedent recorded for {cell}"
        );
    }
}
