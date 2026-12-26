#![cfg(feature = "family-all")]

//! Dynamic-array spill integration tests.

mod common;

use common::Fixture;
use teburu_calc::error::{DIAG_SPILL_LIMIT, DIAG_SPILL_OBSTRUCTED};
use teburu_calc::spill::SpillStatus;
use teburu_calc::value::Value;
use teburu_calc::{EngineOptions, Limits, MockEnvironment, evaluate_workbook};
use teburu_core::address::CellAddr;
use teburu_core::value::{CellValue, ExcelError};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn eval(fixture: &Fixture) -> teburu_calc::WorkbookEvaluation {
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("workbook eval")
}

#[test]
fn sequence_spills_into_children_and_records_ownership() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3,2,1,1)");
    let result = eval(&fixture);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("A2")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("B3")),
        Some(&Value::Number(6.0))
    );
    assert_eq!(result.len(), 6);
    let info = result.spill_info(&sheet, addr("A1")).expect("spill info");
    assert_eq!(info.status, SpillStatus::Spilled);
    assert_eq!((info.rows, info.cols), (3, 2));
    assert_eq!(
        result.spill_owner(&sheet, addr("B2")),
        Some(&(sheet.clone(), addr("A1")))
    );
    assert_eq!(result.spill_range(&sheet, addr("A1")), Some(info.bounds));
    assert_eq!(
        result.trace.cells[&(sheet, addr("A1"))].spill_range,
        Some(info.bounds)
    );
}

#[test]
fn obstructed_spill_yields_spill_error_and_diagnostic() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A2", 99.0);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3)");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_eq!(result.cell_value(&sheet, addr("A2")), None);
    let info = result.spill_info(&sheet, addr("A1")).expect("info");
    assert_eq!(info.status, SpillStatus::Obstructed);
    assert_eq!(info.obstructed_by, Some(addr("A2")));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diag| diag.code == DIAG_SPILL_OBSTRUCTED)
    );
}

#[test]
fn spill_range_reference_reads_children_in_aggregations_and_formulas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3,1,10,10)");
    fixture.set_formula("Sheet1", "C1", "=SUM(A1#)");
    fixture.set_formula("Sheet1", "C2", "=A3");
    fixture.set_formula("Sheet1", "D1", "=A1#");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("C1")),
        Some(&Value::Number(60.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("C2")),
        Some(&Value::Number(30.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D1")),
        Some(&Value::Number(10.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D3")),
        Some(&Value::Number(30.0))
    );
}

#[test]
fn spill_range_on_scalar_returns_ref_error() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 5.0);
    fixture.set_formula("Sheet1", "B1", "=A1#");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("B1")),
        Some(&Value::Error(ExcelError::Ref))
    );
}

#[test]
fn spill_cleanup_on_recalculation_removes_stale_children() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B1", 3.0);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(B1)");
    fixture.set_formula("Sheet1", "C1", "=SUM(A1#)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(fixture.workbook.clone(), registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .with_options(EngineOptions::default())
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("A3")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("C1")), Some(&Value::Number(6.0)));
    session
        .set_cell_value(&sheet, addr("B1"), CellValue::Number(1.0))
        .expect("edit");
    let second = session.recalculate().expect("recalc");
    assert_eq!(second.value(&sheet, addr("A1")), Some(&Value::Number(1.0)));
    assert_eq!(second.value(&sheet, addr("A2")), None);
    assert_eq!(second.value(&sheet, addr("A3")), None);
    assert_eq!(second.value(&sheet, addr("C1")), Some(&Value::Number(1.0)));
    assert_eq!(second.evaluation.spill_owner(&sheet, addr("A2")), None);
}

#[test]
fn spill_budget_blocks_large_spill_with_diagnostic() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(5,1)");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let options = EngineOptions::default().with_max_spill_cells(2);
    let sheet = fixture.sheet_id("Sheet1");
    let out = teburu_calc::evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &std::collections::BTreeMap::new(),
        &options,
    )
    .expect("eval");
    assert_eq!(
        out.values.get(&(sheet.clone(), addr("A1"))),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert!(out.diagnostics.iter().any(|d| d.code == DIAG_SPILL_LIMIT));
}

#[test]
fn spill_chain_stabilizes_and_clear_anchor_removes_owned_children() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3)");
    fixture.set_formula("Sheet1", "B1", "=A1#");
    fixture.set_formula("Sheet1", "D1", "=SUM(B1#)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(fixture.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("A3")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("B3")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(6.0)));
    assert_eq!(first.evaluation.spills.len(), 2);
    assert!(first.evaluation.trace.passes >= 2);
    session
        .clear_cell(&sheet, addr("A1"))
        .expect("clear anchor");
    let cleared = session.recalculate().expect("recalc");
    for stale in ["A1", "A2", "A3", "B2", "B3"] {
        assert_eq!(cleared.value(&sheet, addr(stale)), None, "{stale}");
    }
    assert_eq!(
        cleared.value(&sheet, addr("B1")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert!(cleared.evaluation.spills.is_empty());
    let full = session.recalculate_full().expect("full");
    assert_eq!(cleared.evaluation.values, full.evaluation.values);
    assert_eq!(cleared.evaluation.diagnostics, full.evaluation.diagnostics);
}

#[test]
fn spill_off_sheet_reports_spill_error() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "XFD1", "=SEQUENCE(1,2)");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("XFD1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    let info = result.spill_info(&sheet, addr("XFD1")).expect("info");
    assert_eq!(info.status, SpillStatus::Obstructed);
    assert_eq!((info.rows, info.cols), (1, 2));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_OBSTRUCTED)
    );
}

#[test]
fn legacy_array_formula_context_is_not_spilled() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_array_formula("Sheet1", "A1", "=SEQUENCE(2)", "A1:A2");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert!(matches!(
        result.cell_value(&sheet, addr("A1")),
        Some(Value::Array(_))
    ));
    assert!(result.spills.is_empty());
    assert_eq!(result.cell_value(&sheet, addr("A2")), None);
}

#[test]
fn workbook_evaluator_evaluate_cell_sees_spill_anchor_children_and_options() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(2,2,1,1)");
    fixture.set_formula("Sheet1", "D1", "=SUM(A1#)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut evaluator =
        teburu_calc::WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    assert_eq!(
        evaluator
            .evaluate_cell(&sheet, addr("B2"))
            .expect("child")
            .value,
        Value::Number(4.0)
    );
    assert_eq!(
        evaluator
            .evaluate_cell(&sheet, addr("D1"))
            .expect("sum")
            .value,
        Value::Number(10.0)
    );
    let mut env2 = MockEnvironment::default();
    let low = EngineOptions::default().with_max_spill_cells(1);
    let mut limited =
        teburu_calc::WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env2, &limits)
            .with_options(low);
    let limited_cell = limited.evaluate_cell(&sheet, addr("A1")).expect("limited");
    assert_eq!(limited_cell.value, Value::Error(ExcelError::Spill));
    assert!(
        limited_cell
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_LIMIT)
    );
}

#[test]
fn trim_reference_includes_spill_children_and_preserves_blank_edges() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_formula("Sheet1", "B2", "=SEQUENCE(3,2)");
    f.set_formula("Sheet1", "G1", "=ROWS(A1.:.E9)");
    f.set_formula("Sheet1", "G2", "=COLUMNS(A1.:.E9)");
    f.set_formula("Sheet1", "G3", "=SUM(A1.:.E9)");
    let result = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    for (address, expected) in [("G1", 3.0), ("G2", 2.0), ("G3", 21.0)] {
        assert_eq!(
            result.cell_value(&sheet, addr(address)),
            Some(&Value::Number(expected)),
            "{address}"
        );
    }
}

#[test]
fn imported_dynamic_array_cached_children_spill_and_edit_blocks() {
    let mut f = Fixture::new(&["Sheet1"]);
    let sheet = f.sheet_id("Sheet1");
    let range = teburu_core::address::RangeRef::parse_a1("A1:A3").unwrap();
    f.workbook.sheet_mut(&sheet).unwrap().data_mut().insert(
        addr("A1"),
        teburu_core::sheet::Cell::from_formula(teburu_core::sheet::Formula::new(
            "=SEQUENCE(3)",
            teburu_core::sheet::FormulaKind::dynamic_array(Some(range)),
        )),
    );
    f.set_number("Sheet1", "A2", 2.0);
    f.set_number("Sheet1", "A3", 3.0);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let mut session = teburu_calc::workbook_session_builder(f.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("A1")), Some(&Value::Number(1.0)));
    assert_eq!(first.value(&sheet, addr("A2")), Some(&Value::Number(2.0)));
    assert_eq!(first.value(&sheet, addr("A3")), Some(&Value::Number(3.0)));
    session
        .set_cell_value(&sheet, addr("A2"), CellValue::Number(99.0))
        .expect("edit child");
    let blocked = session.recalculate().expect("recalc after edit");
    assert_eq!(
        blocked.value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    let full = session.recalculate_full().expect("full recalc");
    assert_eq!(blocked.evaluation.values, full.evaluation.values);
}

#[test]
fn anchorarray_and_xleta_eta_lambdas_evaluate() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_formula("Sheet1", "A1", "=SEQUENCE(2,3,1,1)");
    f.set_formula("Sheet1", "E1", "=SUM(_xlfn.ANCHORARRAY(A1))");
    f.set_formula("Sheet1", "E2", "=_xlfn.BYROW(A1:C2,_xleta.AVERAGE)");
    f.set_formula("Sheet1", "E4", "=_xlfn.BYROW(A1:C2,_xleta.STDEV.S)");
    f.set_formula("Sheet1", "E6", "=_xlfn.REDUCE(0,A1:C2,_xleta.SUM)");
    let result = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("E1")),
        Some(&Value::Number(21.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("E2")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("E3")),
        Some(&Value::Number(5.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("E4")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("E5")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("E6")),
        Some(&Value::Number(21.0))
    );
}

#[test]
fn array_lifted_if_and_countif_extract_unique_values() {
    let mut f = Fixture::new(&["Sheet1"]);
    for (row, text) in [(1, "Alpha"), (2, "Beta"), (3, "Alpha"), (4, "Gamma")] {
        f.set_text("Sheet1", &format!("A{row}"), text);
    }
    f.set_text("Sheet1", "C1", "Header");
    for row in 2..=5 {
        let prev = row - 1;
        f.set_formula(
            "Sheet1",
            &format!("C{row}"),
            &format!(
                "=IFERROR(INDEX($A$1:$A$4,MATCH(0,IF($A$1:$A$4<>\"\",COUNTIF($C$1:C{prev},$A$1:$A$4),1),0)),\"\")"
            ),
        );
    }
    let result = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("C2")),
        Some(&Value::Text("Alpha".to_owned()))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("C3")),
        Some(&Value::Text("Beta".to_owned()))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("C4")),
        Some(&Value::Text("Gamma".to_owned()))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("C5")),
        Some(&Value::Text(String::new()))
    );
}

#[test]
fn sumif_index_matches_scan_on_blanks_numeric_text_and_errors() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_text("Sheet1", "A1", "apple");
    f.set_text("Sheet1", "A2", "");
    // A3 left blank
    f.set_text("Sheet1", "A4", "10");
    f.set_number("Sheet1", "A5", 10.0);
    f.set_text("Sheet1", "A6", "APPLE");
    f.set_number("Sheet1", "B1", 1.0);
    f.set_number("Sheet1", "B2", 2.0);
    f.set_number("Sheet1", "B3", 4.0);
    f.set_number("Sheet1", "B4", 8.0);
    f.set_number("Sheet1", "B5", 16.0);
    f.set_number("Sheet1", "B6", 32.0);
    // Repeated queries trigger the bounded SUMIF/SUMIFS index.
    f.set_formula("Sheet1", "D1", "=SUMIF(A1:A6,\"apple\",B1:B6)");
    f.set_formula("Sheet1", "D2", "=SUMIF(A1:A6,\"apple\",B1:B6)");
    f.set_formula("Sheet1", "D3", "=SUMIF(A1:A6,\"\",B1:B6)");
    f.set_formula("Sheet1", "D4", "=SUMIF(A1:A6,\"\",B1:B6)");
    f.set_formula("Sheet1", "D5", "=SUMIF(A1:A6,10,B1:B6)");
    f.set_formula("Sheet1", "D6", "=SUMIFS(B1:B6,A1:A6,\"apple\")");
    f.set_formula("Sheet1", "D7", "=SUMIFS(B1:B6,A1:A6,10)");
    let result = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("D1")),
        Some(&Value::Number(33.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D2")),
        Some(&Value::Number(33.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D3")),
        Some(&Value::Number(6.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D4")),
        Some(&Value::Number(6.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D5")),
        Some(&Value::Number(24.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D6")),
        Some(&Value::Number(33.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D7")),
        Some(&Value::Number(24.0))
    );

    // Error in sum range propagates even through indexed queries.
    f.set_formula("Sheet1", "B6", "=1/0");
    let err_result = eval(&f);
    assert_eq!(
        err_result.cell_value(&sheet, addr("D2")),
        Some(&Value::Error(ExcelError::Div0))
    );
}

#[test]
fn compiled_session_incremental_matches_full_evaluation() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_number("Sheet1", "A1", 10.0);
    f.set_number("Sheet1", "A2", 20.0);
    f.set_formula("Sheet1", "B1", "=IF(A1>5,A1+A2,0)");
    f.set_formula("Sheet1", "B2", "=IFERROR(1/(A1-10),B1*2)");
    f.set_formula("Sheet1", "B3", "=IFS(A1=10,\"ten\",TRUE,\"other\")");
    f.set_formula("Sheet1", "B4", "=SWITCH(A1,10,100,20,200,0)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = f.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(f.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("first");
    assert_eq!(first.value(&sheet, addr("B1")), Some(&Value::Number(30.0)));
    assert_eq!(first.value(&sheet, addr("B2")), Some(&Value::Number(60.0)));
    assert_eq!(
        first.value(&sheet, addr("B3")),
        Some(&Value::Text("ten".to_owned()))
    );
    assert_eq!(first.value(&sheet, addr("B4")), Some(&Value::Number(100.0)));
    // Lazily materialize bound_workbook() to verify API compatibility.
    assert_eq!(session.bound_workbook().formulas.len(), 4);
    session
        .set_cell_value(&sheet, addr("A1"), CellValue::Number(20.0))
        .expect("edit");
    let inc = session.recalculate().expect("incremental");
    let full = session.recalculate_full().expect("full");
    assert_eq!(inc.evaluation.values, full.evaluation.values);
    assert_eq!(inc.evaluation.diagnostics, full.evaluation.diagnostics);
}

#[test]
fn compiled_session_evaluates_builtin_and_custom_lazy_functions() {
    use teburu_calc::functions::FunctionOrigin;
    use teburu_calc::registry::{ArgMode, FunctionCategory, FunctionMetadata};

    let mut f = Fixture::new(&["Sheet1"]);
    f.set_number("Sheet1", "A1", 10.0);
    f.set_number("Sheet1", "A2", 20.0);
    f.set_number("Sheet1", "A3", 30.0);
    f.set_text("Sheet1", "B1", "x");
    f.set_text("Sheet1", "B2", "y");
    f.set_text("Sheet1", "B3", "z");
    f.set_formula("Sheet1", "C1", "=CHOOSE(2,1/0,A2,1/0)");
    f.set_formula("Sheet1", "C2", "=XLOOKUP(\"y\",B1:B3,A1:A3,\"miss\")");
    f.set_formula("Sheet1", "C3", "=SUM(FILTER(A1:A3,A1:A3>=20))");
    f.set_formula("Sheet1", "C4", "=MYLAZY(1,A3,1/0)");

    let mut registry = teburu_functions::builtin_registry();
    registry
        .register_closure(
            FunctionMetadata::new("MYLAZY", 3, Some(3), FunctionCategory::UserDefined)
                .with_origin(FunctionOrigin::Custom)
                .with_arg_mode(ArgMode::Lazy),
            |ctx, args| {
                let pick = ctx.evaluate_value(&args[0])?;
                if matches!(pick, Value::Number(n) if n == 1.0) {
                    Ok(ctx.evaluate_value(&args[1])?)
                } else {
                    Ok(ctx.evaluate_value(&args[2])?)
                }
            },
        )
        .expect("register MYLAZY");

    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = f.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(f.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let result = session.recalculate().expect("recalc");
    assert_eq!(result.value(&sheet, addr("C1")), Some(&Value::Number(20.0)));
    assert_eq!(result.value(&sheet, addr("C2")), Some(&Value::Number(20.0)));
    assert_eq!(result.value(&sheet, addr("C3")), Some(&Value::Number(50.0)));
    assert_eq!(result.value(&sheet, addr("C4")), Some(&Value::Number(30.0)));
}

#[test]
fn if_array_lazy_broadcast_missing_and_limits() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_formula("Sheet1", "A1", "=IF({TRUE,TRUE},{10,20},1/0)");
    f.set_formula("Sheet1", "A2", "=IF({FALSE,FALSE},1/0,{30,40})");
    f.set_formula("Sheet1", "A3", "=IF({TRUE,FALSE},,99)");
    f.set_formula("Sheet1", "A4", "=IF({TRUE,FALSE},7)");
    f.set_formula("Sheet1", "A5", "=IF({TRUE,TRUE},{1,2,3},0)");
    f.set_formula("Sheet1", "A6", "=IF({TRUE;FALSE},{1,2},{3,4})");
    f.set_formula("Sheet1", "A8", "=IF({TRUE,FALSE},{1;2},{3;4})");

    // Condition range with TRUE, #DIV/0!, uncoercible text, and FALSE.
    f.set_bool("Sheet1", "D1", true);
    f.set_formula("Sheet1", "D2", "=1/0");
    f.set_text("Sheet1", "D3", "bad");
    f.set_bool("Sheet1", "D4", false);
    f.set_formula("Sheet1", "E1", "=IF(D1:D4,{1;2;3;4},{5;6;7;8})");

    // Exercise fold_logicals across references, arrays, scalars, errors, and empty inputs.
    f.set_number("Sheet1", "G1", 1.0);
    f.set_bool("Sheet1", "G2", true);
    f.set_text("Sheet1", "G3", "ignore");
    f.set_formula("Sheet1", "H1", "=AND(G1:G4,{TRUE,2},TRUE,1,\"TRUE\")");
    f.set_formula("Sheet1", "H2", "=OR(G1:G4,{FALSE,0},FALSE,0)");
    f.set_formula("Sheet1", "H3", "=XOR(G1:G4,{TRUE,0},FALSE)");
    f.set_formula("Sheet1", "H4", "=AND(G3)");
    f.set_formula("Sheet1", "H5", "=AND(D1:D4)");
    f.set_formula("Sheet1", "H6", "=OR({1,#N/A})");
    f.set_formula("Sheet1", "H7", "=AND(#REF!)");

    let res = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    assert_eq!(
        res.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(10.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(20.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A2")),
        Some(&Value::Number(30.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B2")),
        Some(&Value::Number(40.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A3")),
        Some(&Value::Number(0.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B3")),
        Some(&Value::Number(99.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A4")),
        Some(&Value::Number(7.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B4")),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C5")),
        Some(&Value::Error(ExcelError::Na))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A6")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B6")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A7")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B7")),
        Some(&Value::Number(4.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A8")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B8")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("A9")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("B9")),
        Some(&Value::Number(4.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("E1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("E2")),
        Some(&Value::Error(ExcelError::Div0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("E3")),
        Some(&Value::Error(ExcelError::Value))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("E4")),
        Some(&Value::Number(8.0))
    );
    assert_eq!(res.cell_value(&sheet, addr("H1")), Some(&Value::Bool(true)));
    assert_eq!(res.cell_value(&sheet, addr("H2")), Some(&Value::Bool(true)));
    assert_eq!(res.cell_value(&sheet, addr("H3")), Some(&Value::Bool(true)));
    assert_eq!(
        res.cell_value(&sheet, addr("H4")),
        Some(&Value::Error(ExcelError::Value))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("H5")),
        Some(&Value::Error(ExcelError::Div0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("H6")),
        Some(&Value::Error(ExcelError::Na))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("H7")),
        Some(&Value::Error(ExcelError::Ref))
    );

    let mut limited = Fixture::new(&["Sheet1"]);
    limited.set_formula("Sheet1", "A1", "=IF({TRUE;FALSE},{1,2},{3,4})");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits {
        max_array_cells: 2,
        ..Limits::default()
    };
    let err = evaluate_workbook(&limited.workbook, &registry, &mut env, &limits)
        .expect_err("expected array limit");
    assert!(matches!(
        err,
        teburu_calc::error::EvalError::ArrayLimitExceeded { cells: 4, limit: 2 }
    ));
}

#[test]
fn sumif_and_sumifs_indexed_and_empty_extent() {
    let mut f = Fixture::new(&["Sheet1"]);
    for row in 1..=20 {
        let key = if row % 2 == 0 { "k1" } else { "k2" };
        f.set_text("Sheet1", &format!("A{row}"), key);
        f.set_number("Sheet1", &format!("B{row}"), row as f64);
    }
    f.set_formula("Sheet1", "C1", "=SUMIF(A1:A20,\"k1\",B1:B20)");
    f.set_formula("Sheet1", "C2", "=SUMIFS(B1:B20,A1:A20,\"k1\")");
    f.set_formula("Sheet1", "C3", "=SUMIF(D1:D20,\"k1\",E1:E20)");
    let res = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    assert_eq!(
        res.cell_value(&sheet, addr("C1")),
        Some(&Value::Number(110.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C2")),
        Some(&Value::Number(110.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C3")),
        Some(&Value::Number(0.0))
    );
}

#[test]
fn mmult_rectangular_beyond_max_dim_and_limits() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_formula(
        "Sheet1",
        "A1",
        "=MMULT(SEQUENCE(1,70,1,0),SEQUENCE(70,1,1,0))",
    );
    let res = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    assert_eq!(
        res.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(70.0))
    );

    let mut too_many_ops = Fixture::new(&["Sheet1"]);
    too_many_ops.set_formula(
        "Sheet1",
        "A1",
        "=MMULT(SEQUENCE(1000,20,1,0),SEQUENCE(20,201,1,0))",
    );
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let err = evaluate_workbook(&too_many_ops.workbook, &registry, &mut env, &limits)
        .expect_err("expected matrix_ops limit");
    assert!(matches!(
        err,
        teburu_calc::error::EvalError::ResourceLimitExceeded {
            resource: "matrix_ops",
            limit: 4_000_000
        }
    ));

    let mut small = Fixture::new(&["Sheet1"]);
    small.set_formula("Sheet1", "A1", "=MMULT(SEQUENCE(2,1),SEQUENCE(1,2))");
    let limits = Limits {
        max_array_cells: 2,
        ..Limits::default()
    };
    let err = evaluate_workbook(&small.workbook, &registry, &mut env, &limits)
        .expect_err("expected array limit");
    assert!(matches!(
        err,
        teburu_calc::error::EvalError::ArrayLimitExceeded { cells: 4, limit: 2 }
    ));
}

#[test]
fn countif_array_reference_and_non_reference_branches() {
    let mut f = Fixture::new(&["Sheet1"]);
    let sheet = f.sheet_id("Sheet1");
    f.set_number("Sheet1", "A1", 0.0);
    f.set_number("Sheet1", "A2", 5.0);
    f.set_text("Sheet1", "A3", "");
    f.set_text("Sheet1", "A4", "abc");
    f.set_text("Sheet1", "A5", "42");
    f.set_bool("Sheet1", "A6", true);
    f.set_value("Sheet1", "A7", CellValue::Error(ExcelError::Na));
    // A8:A10 intentionally empty -> 3 blank slots.

    f.set_text("Sheet1", "B1", "abc");
    f.set_number("Sheet1", "B2", 42.0);
    f.set_bool("Sheet1", "B3", true);
    f.set_text("Sheet1", "B4", "");
    f.set_text("Sheet1", "B5", ">1");
    f.set_text("Sheet1", "B6", "a*");
    f.set_value("Sheet1", "B7", CellValue::Error(ExcelError::Div0));

    f.set_formula("Sheet1", "C1", "=COUNTIF(A1:A10,B1:B7)");
    f.set_formula("Sheet1", "D1", "=COUNTIF({1,2,2},{1,2,#N/A})");
    f.set_formula("Sheet1", "G1", "=COUNTIF(#REF!,1)");
    f.set_formula("Sheet1", "G2", "=COUNTIF(A1:A10,B1)");
    f.set_formula("Sheet1", "G3", "=COUNTIF(A1:A10,0)");

    let res = eval(&f);
    assert_eq!(
        res.cell_value(&sheet, addr("C1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C2")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C3")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C4")),
        Some(&Value::Number(4.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C5")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C6")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("C7")),
        Some(&Value::Error(ExcelError::Div0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("D1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("E1")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("F1")),
        Some(&Value::Error(ExcelError::Na))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("G1")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("G2")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        res.cell_value(&sheet, addr("G3")),
        Some(&Value::Number(1.0))
    );

    let mut limited = Fixture::new(&["Sheet1"]);
    limited.set_formula("Sheet1", "A1", "=COUNTIF(A2:A4,{1,2,3})");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits {
        max_array_cells: 2,
        ..Limits::default()
    };
    let err = evaluate_workbook(&limited.workbook, &registry, &mut env, &limits)
        .expect_err("expected array limit");
    assert!(matches!(
        err,
        teburu_calc::error::EvalError::ArrayLimitExceeded { cells: 3, limit: 2 }
    ));
}
