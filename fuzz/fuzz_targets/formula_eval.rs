#![no_main]

use libfuzzer_sys::fuzz_target;
use teburu_calc::{BindOptions, FunctionRegistry, MockEnvironment, bind_formula, evaluate_formula};
use teburu_core::{Limits, Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookId};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let workbook_id = WorkbookId::derive(&[b"teburu-fuzz-formula"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let Ok(sheet_name) = SheetName::new("Sheet1") else {
        return;
    };
    let mut workbook = Workbook::new(workbook_id);
    if workbook
        .add_sheet(Sheet::new(
            sheet_id.clone(),
            sheet_name,
            SheetKind::Worksheet,
        ))
        .is_err()
    {
        return;
    }
    let options = BindOptions::default();
    let _ = bind_formula(&workbook, &sheet_id, &text, &options);
    let registry = FunctionRegistry::with_builtins();
    let mut environment = MockEnvironment::default();
    let limits = Limits::default();
    let _ = evaluate_formula(
        &workbook,
        &registry,
        &mut environment,
        &limits,
        &sheet_id,
        &text,
    );
});
