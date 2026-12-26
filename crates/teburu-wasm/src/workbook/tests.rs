//! Native checks for state that JavaScript reads through a workbook handle.

use super::{
    CellAddr, CellEdit, OutputValue, WorkbookHandle, WorkbookSession, raw_output_from_calc,
};
use serde_json::json;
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

fn read(book: &WorkbookHandle, range: &str, after: Option<&str>) -> Vec<serde_json::Value> {
    let rows = book.read_cells_json(SHEET, range, after.map(str::to_owned));
    rows.expect("read").as_array().expect("rows").clone()
}

/// Replaces a formula in the same way as `setFormula`.
fn set_formula(book: &mut WorkbookHandle, cell: &str, formula: &str) {
    let sheet = super::find_sheet(book, SHEET).expect("sheet").id().clone();
    book.document
        .apply_a1_edit(&sheet, cell, CellEdit::SetFormula(Formula::normal(formula)))
        .expect("formula");
    book.mirror_edit(&sheet, cell, |_, _| false);
}

#[test]
fn a_failed_calculation_keeps_the_last_results_of_other_cells() {
    let mut book = open(
        &[("J1", CellValue::Number(4.0))],
        &["=J1*2", "=J1*3", "=K1+K2", "=SEQUENCE(3)"],
    );
    book.session = None;
    book.calculate_json(None, false).expect("calculate");
    let number = |n: f64| json!({"kind": "number", "value": n});
    let value = |book: &WorkbookHandle, cell: &str| {
        super::effective_cell_value_json(book, SHEET, cell).expect("value")
    };
    assert_eq!(value(&book, "K6"), number(3.0));

    // The array limit stops the whole calculation.
    set_formula(&mut book, "K2", "=SUM(SEQUENCE(1048576,1000))");
    book.calculate_json(None, false).expect_err("array limit");
    assert!(book.current_evaluation().is_none());
    assert_eq!(value(&book, "K1"), number(8.0));
    assert_eq!(value(&book, "K2"), json!({"kind": "empty"}));
    assert_eq!(value(&book, "K3"), number(20.0));
    assert_eq!(value(&book, "K6"), number(3.0));

    // A removed anchor takes its spilled cells with it.
    book.clear_cell_json(SHEET, "K4").expect("clear");
    assert_eq!(value(&book, "K6"), json!({"kind": "empty"}));
    assert_eq!(value(&book, "K1"), number(8.0));

    set_formula(&mut book, "K2", "=J1*5");
    book.calculate_json(None, false).expect("calculate");
    assert!(book.previous.is_none());
    assert_eq!(value(&book, "K3"), number(28.0));
}

#[test]
fn an_edit_with_a_kept_session_shows_the_last_results() {
    let mut book = open(&[("J1", CellValue::Number(4.0))], &["=J1*2"]);
    book.clear_cell_json(SHEET, "J1").expect("clear");
    assert!(book.session.is_some() && book.current_evaluation().is_none());
    assert_eq!(read(&book, "J1:K1", None)[0][1]["value"], 8.0);
}

#[test]
fn a_value_typed_into_a_spill_shows_before_and_after_a_failed_calculation() {
    let mut book = open(&[], &["=SEQUENCE(3)"]);
    let sheet = super::find_sheet(&book, SHEET).expect("sheet").id().clone();
    let typed = CellValue::Number(99.0);
    book.document
        .apply_a1_edit(&sheet, "K2", CellEdit::SetValue(typed.clone()))
        .expect("value");
    book.mirror_edit(&sheet, "K2", |session, addr| {
        session.set_cell_value(&sheet, addr, typed).is_ok()
    });
    assert!(book.session.is_some());
    let values = |book: &WorkbookHandle| {
        let rows = read(book, "K1:K3", None);
        rows.iter()
            .map(|r| r[1]["value"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(values(&book), [1.0, 99.0, 3.0]);
    let shown = super::effective_cell_value_json(&book, SHEET, "K2").expect("value");
    assert_eq!(shown["value"], 99.0);

    // A failed calculation keeps the results of the session.
    book.previous = book.session.take().map(|session| session.into_evaluation());
    assert_eq!(values(&book), [1.0, 99.0, 3.0]);
}

#[test]
fn read_cells_merges_spilled_values_in_row_order() {
    let mut book = open(
        &[("M2", CellValue::Number(7.0))],
        &["=SEQUENCE(3,2)", "=SEQUENCE(1,1)"],
    );
    book.clear_cell_json(SHEET, "K2").expect("clear");
    book.session = None;
    book.calculate_json(None, false).expect("calculate");
    let rows = read(&book, "K1:M3", None);
    let cells: Vec<_> = rows
        .iter()
        .map(|r| (r[0].clone(), r[1]["value"].clone()))
        .collect();
    let expected = [
        ("K1", 1.0),
        ("L1", 2.0),
        ("K2", 3.0),
        ("L2", 4.0),
        ("M2", 7.0),
        ("K3", 5.0),
        ("L3", 6.0),
    ]
    .map(|(cell, value)| (json!(cell), json!(value)));
    assert_eq!(cells, expected);
    assert_eq!(rows[1][2], json!(null));
    assert_eq!(read(&book, "K1:M3", Some("K2")), rows[3..]);
    assert_eq!(read(&book, "L1:L3", None).len(), 3);

    set_formula(&mut book, "K1", "=SEQUENCE(1500)");
    book.clear_cell_json(SHEET, "M2").expect("clear");
    book.calculate_json(None, false).expect("calculate");
    let first = read(&book, "K1:M2000", None);
    assert_eq!((first.len(), &first[1023][0]), (1024, &json!("K1024")));
    let rest = read(&book, "K1:M2000", Some("K1024"));
    assert_eq!((rest.len(), &rest[475][0]), (476, &json!("K1500")));
}

#[test]
fn shared_formula_followers_resolve_translated_text() {
    use teburu::teburu_core::address::{CellAddr, RangeRef};
    use teburu::teburu_core::document::WorkbookDocument;
    use teburu::teburu_core::sheet::{Cell, Formula, FormulaKind};

    let mut book = open(
        &[
            ("A1", CellValue::Number(1.0)),
            ("A2", CellValue::Number(2.0)),
        ],
        &[],
    );
    let mut workbook = book.document.workbook().clone();
    let sheet_id = workbook.sheets()[0].id().clone();
    let range = RangeRef::parse_a1("B1:B2").expect("range");
    let master_addr = CellAddr::parse_a1("B1").expect("B1");
    let follower_addr = CellAddr::parse_a1("B2").expect("B2");
    let sheet = workbook.sheet_mut(&sheet_id).expect("sheet");
    sheet.data_mut().insert(
        master_addr,
        Cell::from_formula(Formula::new(
            "=A1+10",
            FormulaKind::Shared {
                index: 7,
                range: Some(range),
                master: Some(master_addr),
            },
        )),
    );
    sheet.data_mut().insert(
        follower_addr,
        Cell::from_formula(Formula::new(
            "",
            FormulaKind::Shared {
                index: 7,
                range: None,
                master: None,
            },
        )),
    );
    book.document = WorkbookDocument::new(
        book.document.package().clone(),
        workbook,
        book.document.limits().clone(),
    )
    .expect("document");
    let rows = read(&book, "B1:B2", None);
    assert_eq!(rows[0][2], json!("=A1+10"));
    assert_eq!(rows[1][2], json!("A2+10"));
    let detail = super::cell_json(&book, SHEET, "B2").expect("cell_json");
    assert_eq!(detail["formula"], json!("A2+10"));
    assert_eq!(
        book.get_formula(SHEET, "B2").expect("get_formula"),
        Some("A2+10".to_owned())
    );
}
