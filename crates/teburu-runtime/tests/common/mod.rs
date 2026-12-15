//! Shared test builders for the runtime integration tests.

#![allow(dead_code, unreachable_pub)]

use teburu_core::address::{CellAddr, RangeRef, SheetName};
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::{Revision, SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::Package;
use teburu_core::sheet::{Cell, Formula, FormulaKind, Sheet, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::{
    CalcSettings, DefinedName, DefinedNameScope, Table, TableColumn, Workbook,
};
use teburu_runtime::{BindingManifest, RuntimeOptions, WorkbookRuntime};

pub fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid test address")
}

pub fn date(year: i32, month: u8, day: u8) -> CivilDate {
    CivilDate::new(year, month, day).expect("valid test date")
}

pub fn time(hour: u8, minute: u8, second: u8) -> CivilTime {
    CivilTime::from_hms(hour, minute, second).expect("valid test time")
}

pub struct TestWorkbook {
    pub workbook_id: WorkbookId,
    pub workbook: Workbook,
}

impl TestWorkbook {
    pub fn new(tag: &str) -> Self {
        let workbook_id = WorkbookId::derive(&[tag.as_bytes()]);
        let mut workbook = Workbook::new(workbook_id.clone());
        workbook
            .add_sheet(Sheet::new(
                sheet_id(&workbook_id, "Sheet1"),
                SheetName::new("Sheet1").expect("sheet name"),
                SheetKind::Worksheet,
            ))
            .expect("add default sheet");
        Self {
            workbook_id,
            workbook,
        }
    }

    pub fn add_sheet(mut self, name: &str) -> Self {
        if self.workbook.sheet_by_name(name).is_none() {
            self.workbook
                .add_sheet(Sheet::new(
                    sheet_id(&self.workbook_id, name),
                    SheetName::new(name).expect("sheet name"),
                    SheetKind::Worksheet,
                ))
                .expect("add sheet");
        }
        self
    }

    pub fn calc_settings(mut self, settings: CalcSettings) -> Self {
        self.workbook.set_calc_settings(settings);
        self
    }

    pub fn date_system(mut self, system: DateSystem) -> Self {
        let settings = self
            .workbook
            .calc_settings()
            .clone()
            .with_date_system(system);
        self.workbook.set_calc_settings(settings);
        self
    }

    pub fn set(mut self, sheet: &str, a1: &str, value: CellValue) -> Self {
        let id = self.ensure_sheet(sheet);
        let sheet = self.workbook.sheet_mut(&id).expect("sheet exists");
        sheet.data_mut().set_value(addr(a1), value);
        self
    }

    pub fn number(self, sheet: &str, a1: &str, value: f64) -> Self {
        self.set(sheet, a1, CellValue::number(value).expect("finite"))
    }

    pub fn text(self, sheet: &str, a1: &str, value: &str) -> Self {
        self.set(sheet, a1, CellValue::text(value))
    }

    pub fn boolean(self, sheet: &str, a1: &str, value: bool) -> Self {
        self.set(sheet, a1, CellValue::boolean(value))
    }

    pub fn formula(mut self, sheet: &str, a1: &str, raw: &str) -> Self {
        let id = self.ensure_sheet(sheet);
        let sheet = self.workbook.sheet_mut(&id).expect("sheet exists");
        sheet
            .data_mut()
            .insert(addr(a1), Cell::from_formula(Formula::normal(raw)));
        self
    }

    pub fn formula_kind(mut self, sheet: &str, a1: &str, raw: &str, kind: FormulaKind) -> Self {
        let id = self.ensure_sheet(sheet);
        let sheet = self.workbook.sheet_mut(&id).expect("sheet exists");
        sheet
            .data_mut()
            .insert(addr(a1), Cell::from_formula(Formula::new(raw, kind)));
        self
    }

    pub fn defined_name(mut self, name: &str, refers_to: &str) -> Self {
        self.workbook
            .add_defined_name(
                DefinedName::new(name, DefinedNameScope::Workbook, refers_to)
                    .expect("defined name"),
            )
            .expect("add defined name");
        self
    }

    pub fn defined_name_on(mut self, sheet: &str, name: &str, refers_to: &str) -> Self {
        let id = self.ensure_sheet(sheet);
        self.workbook
            .add_defined_name(
                DefinedName::new(name, DefinedNameScope::Sheet(id), refers_to)
                    .expect("defined name"),
            )
            .expect("add defined name");
        self
    }

    pub fn table(
        mut self,
        table_name: &str,
        sheet: &str,
        range_a1: &str,
        columns: &[&str],
        header: bool,
        totals: bool,
    ) -> Self {
        let id = self.ensure_sheet(sheet);
        let range = RangeRef::parse_a1(range_a1).expect("range");
        let columns: Vec<TableColumn> = columns
            .iter()
            .enumerate()
            .map(|(index, name)| TableColumn::new(index as u32 + 1, *name).expect("column"))
            .collect();
        let table = Table::new(1, table_name, id, range, columns)
            .expect("table")
            .with_header_row(header)
            .with_totals_row(totals);
        self.workbook.add_table(table).expect("add table");
        self
    }

    pub fn external_link(mut self, target: &str) -> Self {
        let book = teburu_core::workbook::ExternalBookRef::new(target).expect("book");
        let link = teburu_core::workbook::ExternalLink::new(1, book).expect("link");
        self.workbook.add_external_link(link).expect("add link");
        self
    }

    fn ensure_sheet(&mut self, name: &str) -> SheetId {
        if let Some(sheet) = self.workbook.sheet_by_name(name) {
            return sheet.id().clone();
        }
        let id = sheet_id(&self.workbook_id, name);
        self.workbook
            .add_sheet(Sheet::new(
                id.clone(),
                SheetName::new(name).expect("sheet name"),
                SheetKind::Worksheet,
            ))
            .expect("add sheet");
        id
    }

    pub fn sheet_id(&self, name: &str) -> SheetId {
        self.workbook
            .sheet_by_name(name)
            .expect("sheet exists")
            .id()
            .clone()
    }

    pub fn build_workbook(self) -> Workbook {
        self.workbook
    }

    pub fn build_document(self) -> WorkbookDocument {
        let package = Package::from_parts(Vec::new(), None).expect("package");
        WorkbookDocument::new(package, self.workbook, Limits::default()).expect("document")
    }

    pub fn build_document_with_revision(self, revision: Revision) -> WorkbookDocument {
        let package = Package::from_parts(Vec::new(), None).expect("package");
        WorkbookDocument::new_with_revision(package, self.workbook, Limits::default(), revision)
            .expect("document")
    }
}

pub fn sheet_id(workbook_id: &WorkbookId, name: &str) -> SheetId {
    SheetId::derive_for_workbook(workbook_id, name)
}

pub fn runtime(document: WorkbookDocument, manifest: BindingManifest) -> WorkbookRuntime {
    WorkbookRuntime::new(document, manifest, RuntimeOptions::default()).expect("runtime")
}

pub fn runtime_with(
    document: WorkbookDocument,
    manifest: BindingManifest,
    options: RuntimeOptions,
) -> WorkbookRuntime {
    WorkbookRuntime::new(document, manifest, options).expect("runtime")
}

/// Simple quote workbook:
/// Sheet1!A1 quantity input, A2 price input, A3 =A1*A2 total output,
/// A4 =IF(A3>100,"high","low") label output.
pub fn quote_workbook() -> TestWorkbook {
    TestWorkbook::new("quote-runtime")
        .number("Sheet1", "A1", 2.0)
        .number("Sheet1", "A2", 9.5)
        .formula("Sheet1", "A3", "=A1*A2")
        .formula("Sheet1", "A4", "=IF(A3>100,\"high\",\"low\")")
}

pub fn quote_manifest() -> BindingManifest {
    use teburu_runtime::{BindingTarget, BindingType, InputBinding, OutputBinding};
    BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "label",
            BindingTarget::cell("Sheet1", "A4").expect("target"),
            BindingType::Text,
        ))
}
