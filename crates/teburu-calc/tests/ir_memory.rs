//! Dense-sheet bound-IR memory budget tests (M4-18).

use teburu_calc::BindOptions;
use teburu_calc::binder::bind_workbook;
use teburu_calc::ir::BoundFormula;
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::sheet::{Cell, Formula, Sheet, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::Workbook;

#[test]
fn dense_bound_formula_sheet_stays_within_memory_budget() {
    let workbook_id = WorkbookId::derive(&[b"teburu-ir-memory-budget"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::from_name(sheet_id, "Sheet1", SheetKind::Worksheet).expect("sheet");
    let formula_count = 2_000u32;
    for row in 1..=formula_count {
        let input = teburu_core::address::CellAddr::parse_a1(&format!("A{row}")).expect("A1");
        let output = teburu_core::address::CellAddr::parse_a1(&format!("B{row}")).expect("B1");
        sheet.data_mut().insert(
            input,
            Cell::from_value(CellValue::number(f64::from(row)).expect("finite")),
        );
        sheet.data_mut().insert(
            output,
            Cell::from_formula(Formula::normal(format!("=A{row}*2+1"))),
        );
    }
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet).expect("sheet added");
    let bound = bind_workbook(&workbook, &BindOptions::new());
    assert_eq!(bound.len(), formula_count as usize);
    assert!(!bound.has_opaque());
    let mut total = 0usize;
    let mut count = 0usize;
    for formula in bound.bound_formulas() {
        let estimate = formula.memory_estimate_bytes();
        assert!(estimate >= std::mem::size_of::<BoundFormula>());
        assert_eq!(estimate, formula.memory_estimate_bytes());
        total += estimate;
        count += 1;
    }
    assert_eq!(count, formula_count as usize);
    let average = total / count;
    assert!(
        average <= 2048,
        "average bound IR memory {average} B/formula exceeds 2048 B budget"
    );
}
