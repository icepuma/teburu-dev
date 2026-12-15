#![no_main]

use libfuzzer_sys::fuzz_target;
use teburu_core::{CellAddr, CellValue, Limits, SheetKind};
use teburu_ooxml::validate::validate_package;
use teburu_ooxml::{EmitOptions, emit_document, import_document, read_package};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(package) = read_package(data, &limits) else {
        return;
    };
    let _ = validate_package(&package, &limits);
    if let Ok(document) = import_document(&package, &limits) {
        let _ = emit_document(&document, EmitOptions::default(), &limits);
    }
    if let Ok(mut document) = import_document(&package, &limits) {
        let sheet_id = document
            .workbook()
            .sheets()
            .iter()
            .find(|sheet| sheet.kind() == SheetKind::Worksheet)
            .map(|sheet| sheet.id().clone());
        let Some(sheet_id) = sheet_id else {
            return;
        };
        let Ok(addr) = CellAddr::parse_a1("A1") else {
            return;
        };
        let mut transaction = document.begin_transaction();
        transaction.set_value(&sheet_id, addr, CellValue::Number(1.0));
        if transaction.commit().is_ok() {
            let _ = emit_document(&document, EmitOptions::default(), &limits);
        }
    }
});
