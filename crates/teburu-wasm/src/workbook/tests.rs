//! Native checks for state that JavaScript reads through a workbook handle.

use super::{
    CellAddr, CellEdit, OutputValue, WorkbookHandle, WorkbookSession, raw_output_from_calc,
};
use teburu::teburu_calc::WorkbookSessionBuilder;
use teburu::teburu_core::sheet::Formula;
use teburu::teburu_core::value::CellValue;

const SHEET: &str = "Sheet1";
const QUOTE: &[u8] = include_bytes!("../../tests/fixtures/quote.xlsx");

/// Opens a small workbook and stores inputs in column J and formulas in column K.
fn open(inputs: &[(&str, CellValue)], formulas: &[&str]) -> WorkbookHandle {
    let mut book = WorkbookHandle::import_internal(QUOTE, None).expect("import");
    let sheet = super::find_sheet(&book, SHEET).expect("sheet").id().clone();
    for (cell, value) in inputs {
        book.document
            .apply_a1_edit(&sheet, cell, CellEdit::SetValue(value.clone()))
            .expect("input");
    }
    for (index, formula) in formulas.iter().enumerate() {
        let edit = CellEdit::SetFormula(Formula::normal(*formula));
        book.document
            .apply_a1_edit(&sheet, &format!("K{}", index + 1), edit)
            .expect("formula");
    }
    book.session = Some(Box::new(fresh(&book)));
    book
}

fn fresh(book: &WorkbookHandle) -> WorkbookSession<'static> {
    let registry = teburu::teburu_functions::builtin_registry();
    WorkbookSessionBuilder::new(book.document.workbook().clone(), registry)
        .build_profiled(&|| 0.0)
        .expect("full calculation")
        .0
}

fn results(session: &WorkbookSession<'_>, count: usize) -> Vec<OutputValue> {
    let sheet = session.workbook().sheet_by_name(SHEET).expect("sheet").id();
    (1..=count)
        .map(|row| {
            let addr = CellAddr::parse_a1(&format!("K{row}")).expect("address");
            raw_output_from_calc(
                session
                    .evaluation()
                    .cell_value(sheet, addr)
                    .expect("result"),
            )
            .expect("output")
        })
        .collect()
}

#[test]
fn clearing_an_input_reuses_the_session_and_matches_a_full_calculation() {
    let formulas = [
        "=COUNTBLANK(J1:J4)",
        "=COUNTA(J1:J4)",
        "=COUNTA(J:J)",
        "=ISBLANK(J2)",
        "=J2=\"\"",
        "=SUM(J1:J4)",
        "=AVERAGE(J1:J4)",
        "=MATCH(9,J1:J4,0)",
        "=SUM(OFFSET(J1,1,0,2,1))",
        "=ISBLANK(INDIRECT(\"J2\"))",
        "=K1+K6",
        "=IF(J2=0,\"none\",\"some\")",
        "=ROWS(J:J)",
        "=J2&\"x\"",
        "=SUM(J3:J4)",
    ];
    let inputs = [
        ("J1", CellValue::Number(4.0)),
        ("J2", CellValue::Number(9.0)),
        ("J4", CellValue::Text("text".to_owned())),
    ];
    let mut book = open(&inputs, &formulas);
    for cell in ["J2", "J4", "J1"] {
        book.clear_cell_json(SHEET, cell).expect("clear");
        let session = book.session.as_mut().expect("session is kept");
        let (evaluated, profile) = {
            let profile = session.recalculate_profiled(&|| 0.0).expect("recalculate");
            (session.last_stats().evaluated_cells, profile)
        };
        assert!(
            evaluated > 0 && evaluated < profile.formulas,
            "{cell}: {evaluated}"
        );
        let actual = results(book.session.as_ref().expect("session"), formulas.len());
        assert_eq!(
            actual,
            results(&fresh(&book), formulas.len()),
            "after clearing {cell}"
        );
    }
}

#[test]
fn clearing_a_formula_requires_a_full_calculation() {
    let mut book = open(&[], &["=1+1", "=K1+1"]);
    book.clear_cell_json(SHEET, "K1").expect("clear");
    assert!(book.session.is_none());
}

#[test]
fn clearing_an_obstruction_releases_the_spill() {
    let mut book = open(&[("K2", CellValue::Number(9.0))], &["=SEQUENCE(3)"]);
    let blocked = results(book.session.as_ref().expect("session"), 1);
    assert!(matches!(blocked[0], OutputValue::Error(_)), "{blocked:?}");
    book.clear_cell_json(SHEET, "K2").expect("clear");
    let session = book.session.as_mut().expect("session is kept");
    session.recalculate_profiled(&|| 0.0).expect("recalculate");
    let spilled = [1.0, 2.0, 3.0].map(OutputValue::Number);
    assert_eq!(results(session, 3), spilled);
    assert_eq!(results(&fresh(&book), 3), spilled);
}
