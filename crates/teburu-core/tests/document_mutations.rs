//! Transactional document mutation API, guardrails, spill ownership, shared
//! formula conversion, and deterministic edit tracking tests (M8-01..M8-04,
//! M8-08, M8-09 core behavior).

#[path = "document_mutations/formulas.rs"]
mod formulas;
#[path = "document_mutations/state.rs"]
mod state;
#[path = "document_mutations/transactions.rs"]
mod transactions;

use teburu_core::{
    Cell, CellAddr, CellEdit, CellValue, DocumentEdit, DocumentError, EditOutcome, EditProtection,
    FidelityReport, Formula, FormulaKind, Limits, OverlayKind, Package, PackagePart, PartName,
    PartRole, RangeRef, Revision, Sheet, SheetId, SheetKind, SheetName, SpillAnchorOutcome,
    TransactionOutcome, Workbook, WorkbookDocument, WorkbookId,
};

fn workbook_id() -> WorkbookId {
    WorkbookId::derive(&[b"document-mutation-tests"])
}

fn sheet_id(name: &str) -> SheetId {
    SheetId::derive_for_workbook(&workbook_id(), name)
}

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("address")
}

fn sheet(name: &str) -> Sheet {
    Sheet::new(
        sheet_id(name),
        SheetName::new(name).expect("sheet name"),
        SheetKind::Worksheet,
    )
}

fn package() -> Package {
    Package::from_parts(
        vec![
            PackagePart::new(
                PartName::new("[Content_Types].xml").expect("name"),
                b"<Types/>".to_vec(),
            )
            .with_role(PartRole::ContentTypes),
            PackagePart::new(
                PartName::new("xl/workbook.xml").expect("name"),
                b"<workbook/>".to_vec(),
            )
            .with_role(PartRole::Workbook),
        ],
        Some(b"PK-original".to_vec()),
    )
    .expect("package")
}

fn workbook() -> Workbook {
    let mut workbook = Workbook::new(workbook_id());
    workbook.add_sheet(sheet("Sheet1")).expect("sheet");
    workbook
}

fn document() -> WorkbookDocument {
    WorkbookDocument::new(package(), workbook(), Limits::default()).expect("document")
}

fn document_with_workbook(workbook: Workbook, limits: Limits) -> WorkbookDocument {
    WorkbookDocument::new(package(), workbook, limits).expect("document")
}

fn val(value: f64) -> CellValue {
    CellValue::number(value).expect("finite")
}
