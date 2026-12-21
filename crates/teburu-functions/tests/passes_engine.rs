#![cfg(feature = "family-all")]

//! Compare edited sessions with fresh calculations, and check when a full
//! calculation needs another pass.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{
    DIAG_DYNAMIC_PASS_LIMIT, EngineOptions, EvalError, Limits, WorkbookSession,
    WorkbookSessionBuilder,
};
use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::Workbook;

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn options() -> EngineOptions {
    EngineOptions::default().with_max_trace_entries(0)
}

// The low limit keeps recursion within the stack of an unoptimized test thread.
fn limits() -> Limits {
    Limits::default().with_max_formula_depth(64)
}

fn session(workbook: Workbook, options: EngineOptions) -> WorkbookSession<'static> {
    WorkbookSessionBuilder::new(workbook, teburu_functions::builtin_registry())
        .with_options(options)
        .with_limits(&limits())
        .build()
}

/// Builds a one-sheet workbook. Text starting with `=` is a formula, the rest are numbers.
fn sheet(cells: &[(&str, &str)]) -> (Workbook, SheetId) {
    let mut fixture = Fixture::new(&["S"]);
    for (cell, text) in cells {
        if text.starts_with('=') {
            fixture.set_formula("S", cell, text);
        } else {
            fixture.set_number("S", cell, text.parse().expect("number"));
        }
    }
    let id = fixture.sheet_id("S");
    (fixture.workbook, id)
}

/// Applies one edit. Empty text clears the cell.
fn edit(session: &mut WorkbookSession<'_>, id: &SheetId, cell: &str, text: &str) {
    if text.is_empty() {
        session.clear_cell(id, addr(cell)).expect("clear");
    } else if text.starts_with('=') {
        session
            .set_cell_formula(id, addr(cell), text)
            .expect("formula");
    } else {
        session
            .set_cell_value(
                id,
                addr(cell),
                CellValue::Number(text.parse().expect("number")),
            )
            .expect("value");
    }
}

fn assert_fresh(session: &WorkbookSession<'_>, context: &str) {
    let mut fresh = self::session(session.workbook().clone(), options());
    fresh.recalculate_full().expect("fresh calculation");
    assert_eq!(session.values(), fresh.values(), "{context}: values");
    assert_eq!(session.spills(), fresh.spills(), "{context}: spills");
    assert_eq!(
        session.dynamic_edges(),
        fresh.dynamic_edges(),
        "{context}: dynamic edges"
    );
    assert_eq!(
        session.diagnostics(),
        fresh.diagnostics(),
        "{context}: diagnostics"
    );
}

/// Applies each edit, recalculates and compares with a fresh calculation.
fn follow(cells: &[(&str, &str)], edits: &[(&str, &str)]) -> (WorkbookSession<'static>, SheetId) {
    let (workbook, id) = sheet(cells);
    let mut session = session(workbook, options());
    session.recalculate_full().expect("open");
    for (cell, text) in edits {
        edit(&mut session, &id, cell, text);
        session.recalculate().expect("edit");
        assert_fresh(&session, &format!("{cell} set to {text:?}"));
    }
    (session, id)
}

#[test]
fn cycles_have_the_same_result_on_opening_and_after_edits() {
    let (session, id) = follow(
        &[("A1", "1"), ("A5", "=IFERROR(A5,7)+A1")],
        &[("A1", "2"), ("A1", "1")],
    );
    assert_eq!(session.value(&id, addr("A5")), Some(&Value::Number(8.)));
    follow(
        &[("A1", "1"), ("B1", "=IFERROR(C1,7)+A1"), ("C1", "=B1*2")],
        &[("A1", "2"), ("A1", "1")],
    );
}

#[test]
fn a_cycle_through_a_plain_reference_reports_its_first_member() {
    let (session, _) = follow(
        &[("A1", "1"), ("B1", "=A6"), ("A6", "=B1+A1")],
        &[("A1", "2")],
    );
    let messages: Vec<_> = session.diagnostics().iter().map(|d| &d.message).collect();
    assert_eq!(messages, ["circular reference detected at B1 on sheet S"]);
}

#[test]
fn a_repaired_name_leaves_no_diagnostic() {
    let mut fixture = Fixture::new(&["S"]);
    fixture.set_number("S", "B1", 1.);
    fixture.set_formula("S", "A1", "=Total+1");
    fixture.set_formula("S", "C1", "=Total");
    fixture.add_name("Total", "SUM(S!$A$1:$B$1)*2");
    let id = fixture.sheet_id("S");
    let mut session = session(fixture.workbook, options());
    session.recalculate_full().expect("open");
    assert!(!session.diagnostics().is_empty());
    edit(&mut session, &id, "A1", "4");
    session.recalculate().expect("edit");
    assert!(session.diagnostics().is_empty());
    assert_fresh(&session, "repaired name");
}

#[test]
fn an_edit_that_closes_a_dynamic_cycle_enters_it_like_a_fresh_calculation() {
    follow(
        &[
            ("D1", "5"),
            ("A5", "5"),
            ("A1", "=IFERROR(C1,5)+1"),
            ("C1", "=INDIRECT(\"A\"&D1)"),
        ],
        &[("D1", "1"), ("D1", "5")],
    );
}

fn chain(target: u32, pointer: &str) -> (Workbook, SheetId) {
    let mut fixture = Fixture::new(&["S"]);
    fixture.set_number("S", "D1", 1.);
    fixture.set_formula("S", "B1", "=D1");
    for row in 2..=600 {
        fixture.set_formula("S", &format!("B{row}"), &format!("=B{}+1", row - 1));
    }
    fixture.set_number("S", "C1", f64::from(target));
    fixture.set_formula("S", "A1", pointer);
    let id = fixture.sheet_id("S");
    (fixture.workbook, id)
}

#[test]
fn a_dynamic_reference_above_a_long_chain_does_not_exhaust_the_recursion_limit() {
    for pointer in ["=INDIRECT(\"B\"&C1)", "=OFFSET(B1,C1-1,0)"] {
        let (workbook, id) = chain(600, pointer);
        let mut session = session(workbook, options());
        session.recalculate_full().expect("open");
        assert_eq!(session.value(&id, addr("A1")), Some(&Value::Number(600.)));
        assert_eq!(session.evaluation().trace.passes, 1);
    }
}

#[test]
fn a_dynamic_reference_into_a_long_dynamic_chain_learns_its_order() {
    let (mut workbook, id) = chain(600, "=INDIRECT(\"B\"&C1)");
    workbook.sheet_mut(&id).expect("sheet").data_mut().insert(
        addr("B1"),
        teburu_core::sheet::Cell::from_formula(teburu_core::sheet::Formula::normal(
            "=OFFSET(D1,0,0)",
        )),
    );
    let mut session = session(workbook, options());
    session.recalculate_full().expect("open");
    assert_eq!(session.value(&id, addr("A1")), Some(&Value::Number(600.)));
}

#[test]
fn retargeting_a_reference_while_its_chain_changes_does_not_exhaust_the_recursion_limit() {
    let (workbook, id) = chain(1, "=INDIRECT(\"B\"&C1)");
    let mut session = session(workbook, options());
    session.recalculate_full().expect("open");
    edit(&mut session, &id, "C1", "600");
    edit(&mut session, &id, "D1", "3");
    session.recalculate().expect("edit");
    assert_eq!(session.value(&id, addr("A1")), Some(&Value::Number(602.)));
    assert_fresh(&session, "retargeted");
}

#[test]
fn a_real_cycle_longer_than_the_recursion_limit_still_reports_the_limit() {
    let (mut workbook, id) = chain(600, "=INDIRECT(\"B\"&C1)");
    workbook.sheet_mut(&id).expect("sheet").data_mut().insert(
        addr("B1"),
        teburu_core::sheet::Cell::from_formula(teburu_core::sheet::Formula::normal("=A1")),
    );
    let mut session = session(workbook, options());
    assert!(matches!(
        session.recalculate_full(),
        Err(EvalError::RecursionLimitExceeded { .. })
    ));
}

#[test]
fn resolved_acyclic_dynamic_references_need_one_pass() {
    let (workbook, id) = sheet(&[
        ("A1", "4"),
        ("B1", "=OFFSET(A1,0,0)+1"),
        ("B2", "=B1*2"),
        ("B3", "=INDIRECT(\"B2\")"),
    ]);
    let mut single = session(workbook.clone(), options());
    let profile = single.recalculate_profiled(&|| 0.).expect("profile");
    assert_eq!(profile.passes, 1);
    assert_eq!(profile.functions["OFFSET"].0, 1);
    assert_eq!(single.value(&id, addr("B3")), Some(&Value::Number(10.)));
    // The pass limit counts passes that could not settle.
    let mut limited = session(workbook, options().with_max_dynamic_passes(0));
    limited.recalculate_full().expect("limited");
    assert!(
        limited
            .diagnostics()
            .iter()
            .all(|d| d.code != DIAG_DYNAMIC_PASS_LIMIT)
    );
    assert_eq!(limited.values(), single.values());
}

#[test]
fn an_unrelated_static_cycle_does_not_require_another_pass() {
    let (workbook, _) = sheet(&[
        ("A1", "=IF(FALSE,A1,7)"),
        ("A2", "=A1+1"),
        ("B1", "=INDIRECT(\"A1\")"),
    ]);
    let mut session = session(workbook, options());
    assert_eq!(session.recalculate_profiled(&|| 0.).unwrap().passes, 1);
}

#[test]
fn a_dynamic_cycle_still_requires_another_pass() {
    let (workbook, id) = sheet(&[("A1", "=IFERROR(INDIRECT(\"B1\"),1)"), ("B1", "=A1")]);
    let mut session = session(workbook, options());
    assert_eq!(session.recalculate_profiled(&|| 0.).unwrap().passes, 2);
    assert_eq!(session.value(&id, addr("A1")), Some(&Value::Number(1.)));
}

#[test]
fn replaced_and_cleared_formulas_leave_no_results() {
    let (session, id) = follow(&[("A1", "1"), ("B1", "=A1+1")], &[("B1", "5"), ("A1", "2")]);
    assert_eq!(session.value(&id, addr("B1")), None);
    follow(&[("A1", "1"), ("B1", "=A1+1")], &[("B1", "")]);
    let (session, _) = follow(&[("B1", "=SEQUENCE(3)")], &[("B1", ""), ("D1", "=B2+1")]);
    assert!(session.spills().is_empty());
}

#[test]
fn a_spill_uses_cells_that_another_spill_released() {
    let (session, id) = follow(
        &[
            ("A1", "3"),
            ("D1", "=SEQUENCE(A1)"),
            ("C3", "=SEQUENCE(1,3)"),
        ],
        &[("A1", "2"), ("A1", "3"), ("A1", "2")],
    );
    assert_eq!(session.value(&id, addr("E3")), Some(&Value::Number(3.)));
}

#[test]
fn a_blocked_spill_reports_the_first_obstruction_after_another_spill_grows() {
    follow(
        &[
            ("C4", "7"),
            ("A4", "=A2:D2*1"),
            ("C1", "0"),
            ("B3", "=SEQUENCE(C1+1)"),
        ],
        &[("C1", "1"), ("C1", "0")],
    );
}

#[test]
fn a_growing_spill_competes_for_cells_like_a_fresh_calculation() {
    let (session, id) = follow(
        &[
            ("A1", "2"),
            ("D1", "=SEQUENCE(A1)"),
            ("C3", "=SEQUENCE(1,3)"),
        ],
        &[("A1", "3")],
    );
    assert_eq!(
        session.value(&id, addr("C3")),
        Some(&Value::Error(ExcelError::Spill))
    );
}

#[test]
fn typing_into_a_large_spill_visits_each_anchor_once() {
    let (mut session, id) = follow(&[("A1", "1"), ("B1", "=SEQUENCE(20000)*A1")], &[]);
    edit(&mut session, &id, "B7", "3");
    let result = session.recalculate().expect("edit");
    // The edited cell and the anchor with its children, each once.
    assert_eq!(result.changed_cells, 20_000);
    assert_eq!(
        session.value(&id, addr("B1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_fresh(&session, "typed into a spill");
}

#[test]
fn many_dynamic_references_keep_incremental_calculation() {
    let mut fixture = Fixture::new(&["S"]);
    for row in 1..=1025 {
        fixture.set_number("S", &format!("A{row}"), f64::from(row));
        fixture.set_formula("S", &format!("B{row}"), &format!("=OFFSET(A{row},0,0)"));
    }
    let id = fixture.sheet_id("S");
    let mut session = session(fixture.workbook, options().with_fixed_clock(true));
    session.recalculate_full().expect("open");
    assert_eq!(session.dynamic_edges().len(), 1025);
    edit(&mut session, &id, "A5", "99");
    assert_eq!(session.recalculate().expect("edit").evaluated_cells, 1);
}
