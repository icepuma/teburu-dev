//! Native checks for state that JavaScript reads through a workbook handle.

use super::{CellAddr, CellEdit, WorkbookHandle, WorkbookSession};
use crate::util::{WireOutputValue, scalar_cell_value_from_json};
use serde_json::{Value as JsonValue, json};
use teburu::teburu_calc::WorkbookSessionBuilder;
use teburu::teburu_core::date::DateSystem;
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

fn results(session: &WorkbookSession<'_>, count: usize) -> Vec<JsonValue> {
    let sheet = session.workbook().sheet_by_name(SHEET).expect("sheet").id();
    (1..=count)
        .map(|row| {
            let addr = CellAddr::parse_a1(&format!("K{row}")).expect("address");
            let wire = WireOutputValue::from_calc(
                session
                    .evaluation()
                    .cell_value(sheet, addr)
                    .expect("result"),
            )
            .expect("output");
            serde_json::to_value(wire).expect("json")
        })
        .collect()
}

fn read(book: &WorkbookHandle, range: &str, after: Option<&str>) -> Vec<JsonValue> {
    let rows = book
        .read_cells_rows(SHEET, range, after.map(str::to_owned))
        .expect("read");
    serde_json::to_value(rows)
        .expect("json")
        .as_array()
        .expect("rows")
        .clone()
}

fn effective(book: &WorkbookHandle, cell: &str) -> JsonValue {
    let wire = super::effective_cell_value(book, SHEET, cell).expect("value");
    serde_json::to_value(wire).expect("json")
}

/// Replaces a formula in the same way as `setFormula`.
fn set_formula(book: &mut WorkbookHandle, cell: &str, formula: &str) {
    book.set_formula_internal(SHEET, cell, formula)
        .expect("formula");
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
        book.clear_cell_internal(SHEET, cell).expect("clear");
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
    book.clear_cell_internal(SHEET, "K1").expect("clear");
    assert!(book.session.is_none());
}

#[test]
fn clearing_an_obstruction_releases_the_spill() {
    let mut book = open(&[("K2", CellValue::Number(9.0))], &["=SEQUENCE(3)"]);
    let blocked = results(book.session.as_ref().expect("session"), 1);
    assert_eq!(blocked[0]["kind"], "error", "{blocked:?}");
    book.clear_cell_internal(SHEET, "K2").expect("clear");
    let session = book.session.as_mut().expect("session is kept");
    session.recalculate_profiled(&|| 0.0).expect("recalculate");
    let spilled: Vec<JsonValue> = [1.0, 2.0, 3.0]
        .into_iter()
        .map(|n| json!({"kind": "number", "value": n}))
        .collect();
    assert_eq!(results(session, 3), spilled);
    assert_eq!(results(&fresh(&book), 3), spilled);
}

#[test]
fn a_failed_calculation_keeps_the_last_results_of_other_cells() {
    let mut book = open(
        &[("J1", CellValue::Number(4.0))],
        &["=J1*2", "=J1*3", "=K1+K2", "=SEQUENCE(3)"],
    );
    book.session = None;
    book.calculate_view(None, false, &|| 0.0)
        .expect("calculate");
    let number = |n: f64| json!({"kind": "number", "value": n});
    assert_eq!(effective(&book, "K6"), number(3.0));

    // The array limit stops the whole calculation.
    set_formula(&mut book, "K2", "=SUM(SEQUENCE(1048576,1000))");
    book.calculate_view(None, false, &|| 0.0)
        .expect_err("array limit");
    assert!(book.current_evaluation().is_none());
    assert_eq!(effective(&book, "K1"), number(8.0));
    assert_eq!(effective(&book, "K2"), json!({"kind": "empty"}));
    assert_eq!(effective(&book, "K3"), number(20.0));
    assert_eq!(effective(&book, "K6"), number(3.0));

    // A removed anchor takes its spilled cells with it.
    book.clear_cell_internal(SHEET, "K4").expect("clear");
    assert_eq!(effective(&book, "K6"), json!({"kind": "empty"}));
    assert_eq!(effective(&book, "K1"), number(8.0));

    set_formula(&mut book, "K2", "=J1*5");
    book.calculate_view(None, false, &|| 0.0)
        .expect("calculate");
    assert!(book.previous.is_none());
    assert_eq!(effective(&book, "K3"), number(28.0));
}

#[test]
fn an_edit_with_a_kept_session_shows_the_last_results() {
    let mut book = open(&[("J1", CellValue::Number(4.0))], &["=J1*2"]);
    book.clear_cell_internal(SHEET, "J1").expect("clear");
    assert!(book.session.is_some() && book.current_evaluation().is_none());
    assert_eq!(read(&book, "J1:K1", None)[0][1]["value"], 8.0);
}

#[test]
fn a_value_typed_into_a_spill_shows_before_and_after_a_failed_calculation() {
    let mut book = open(&[], &["=SEQUENCE(3)"]);
    book.set_cell_value_internal(SHEET, "K2", CellValue::Number(99.0))
        .expect("value");
    assert!(book.session.is_some());
    let values = |book: &WorkbookHandle| {
        let rows = read(book, "K1:K3", None);
        rows.iter()
            .map(|r| r[1]["value"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(values(&book), [1.0, 99.0, 3.0]);
    assert_eq!(effective(&book, "K2")["value"], 99.0);

    // A failed calculation keeps the results of the session.
    book.previous = book.session.take().map(|session| session.into_evaluation());
    assert_eq!(values(&book), [1.0, 99.0, 3.0]);
}

#[test]
fn unchanged_edits_preserve_caches_evaluation_and_session() {
    let mut book = open(&[("J1", CellValue::Number(4.0))], &["=J1*2"]);
    let _ = book.ensure_graph();
    assert!(book.graph.is_some());
    assert!(book.session.is_some());
    assert!(book.current_evaluation().is_some());

    // No-op value, formula, and clear edits must not drop graph, session, or evaluated flag.
    let same_val = book
        .set_cell_value_internal(SHEET, "J1", CellValue::Number(4.0))
        .expect("same value");
    assert!(same_val.unchanged && !same_val.applied);
    assert!(book.graph.is_some());
    assert!(book.session.is_some());
    assert!(book.current_evaluation().is_some());

    let same_formula = book
        .set_formula_internal(SHEET, "K1", "=J1*2")
        .expect("same formula");
    assert!(same_formula.unchanged && !same_formula.applied);
    assert!(book.graph.is_some());
    assert!(book.session.is_some());
    assert!(book.current_evaluation().is_some());

    let empty_clear = book.clear_cell_internal(SHEET, "Z99").expect("clear empty");
    assert!(empty_clear.unchanged && !empty_clear.applied);
    assert!(book.graph.is_some());
    assert!(book.session.is_some());
    assert!(book.current_evaluation().is_some());
}

#[test]
fn empty_edit_incremental_recalc_reuses_warm_session() {
    let mut book = open(&[("J1", CellValue::Number(4.0))], &["=J1*2", "=K1+1"]);
    let inc = json!({"incremental": true});
    // First incremental call on a clean warm session reuses it without full rebind.
    let first = book
        .calculate_view(Some(&inc), true, &|| 0.0)
        .expect("incremental recalc");
    let profile = first.profile.expect("profile");
    assert!(profile.incremental);
    assert_eq!(profile.evaluated_formulas, 0);
    assert!(book.session.is_some());
    assert_eq!(
        effective(&book, "K2"),
        json!({"kind": "number", "value": 9.0})
    );

    // With a volatile formula, empty-edit incremental recalc still reuses the session
    // and evaluates only the volatile subgraph.
    set_formula(&mut book, "K3", "=RAND()");
    let cold = book
        .calculate_view(Some(&inc), true, &|| 0.0)
        .expect("cold build");
    assert!(!cold.profile.expect("cold profile").incremental);
    let warm = book
        .calculate_view(Some(&inc), true, &|| 0.0)
        .expect("warm volatile recalc");
    let warm_profile = warm.profile.expect("warm profile");
    assert!(warm_profile.incremental);
    assert_eq!(warm_profile.evaluated_formulas, 1);
    assert!(book.session.is_some());
}

#[test]
fn read_cells_merges_spilled_values_in_row_order() {
    let mut book = open(
        &[("M2", CellValue::Number(7.0))],
        &["=SEQUENCE(3,2)", "=SEQUENCE(1,1)"],
    );
    book.clear_cell_internal(SHEET, "K2").expect("clear");
    book.session = None;
    book.calculate_view(None, false, &|| 0.0)
        .expect("calculate");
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
    book.clear_cell_internal(SHEET, "M2").expect("clear");
    book.calculate_view(None, false, &|| 0.0)
        .expect("calculate");
    let first = read(&book, "K1:M2000", None);
    assert_eq!((first.len(), &first[1023][0]), (1024, &json!("K1024")));
    let rest = read(&book, "K1:M2000", Some("K1024"));
    assert_eq!((rest.len(), &rest[475][0]), (476, &json!("K1500")));
}

#[test]
fn shared_formula_followers_resolve_translated_text_and_cache_masters() {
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
    assert!(!book.shared_formulas.borrow().is_empty());
    let detail = serde_json::to_value(super::cell_view(&book, SHEET, "B2").expect("cell_view"))
        .expect("json");
    assert_eq!(detail["formula"], json!("A2+10"));
    assert_eq!(
        book.get_formula(SHEET, "B2").expect("get_formula"),
        Some("A2+10".to_owned())
    );
    // Committed edit clears the shared-formula master cache.
    book.set_cell_value_internal(SHEET, "A1", CellValue::Number(9.0))
        .expect("edit");
    assert!(book.shared_formulas.borrow().is_empty());
}

#[test]
fn scalar_cell_value_codec_accepts_scalars_and_rejects_complex_envelopes() {
    assert_eq!(
        scalar_cell_value_from_json(&json!(null), DateSystem::Date1900).expect("null"),
        CellValue::Empty
    );
    assert_eq!(
        scalar_cell_value_from_json(
            &json!({"kind": "integer", "value": 7}),
            DateSystem::Date1900
        )
        .expect("integer"),
        CellValue::Number(7.0)
    );
    assert_eq!(
        scalar_cell_value_from_json(
            &json!({"year": 2026, "month": 1, "day": 1}),
            DateSystem::Date1900
        )
        .expect("date"),
        CellValue::Number(46023.0)
    );
    assert_eq!(
        scalar_cell_value_from_json(
            &json!({"kind": "error", "value": "#DIV/0!"}),
            DateSystem::Date1900
        )
        .expect("error"),
        CellValue::Error(teburu::teburu_core::value::ExcelError::Div0)
    );
    for invalid in [
        json!([[1, 2]]),
        json!({"kind": "matrix", "rows": 1, "cols": 1, "values": []}),
        json!({"kind": "form", "fields": {}}),
        json!({"kind": "blob", "name": "a", "media_type": null, "data_base64": ""}),
        json!({"kind": "number", "value": 1, "extra": true}),
    ] {
        let err =
            scalar_cell_value_from_json(&invalid, DateSystem::Date1900).expect_err("must reject");
        assert_eq!(err.code, "teburu.invalid_argument");
    }
}
