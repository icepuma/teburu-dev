//! Shared test fixture helpers for teburu-calc integration tests.

#![allow(dead_code)]

use std::collections::BTreeMap;

use teburu_calc::value::Value;
use teburu_calc::{
    CalcEnvironment, Evaluation, FunctionRegistry, Limits, MockEnvironment, evaluate_formula_at,
};
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::sheet::{Cell, Formula as CoreFormula, FormulaKind, Sheet, SheetKind};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{DefinedName, DefinedNameScope, Table, TableColumn, Workbook};

pub(crate) struct Fixture {
    pub(crate) workbook: Workbook,
    pub(crate) sheets: BTreeMap<String, SheetId>,
}

impl Fixture {
    pub(crate) fn new(sheet_names: &[&str]) -> Self {
        let workbook_id = WorkbookId::derive(&[b"teburu-calc-engine-tests"]);
        let mut workbook = Workbook::new(workbook_id);
        let mut sheets = BTreeMap::new();
        for name in sheet_names {
            let sheet_id = SheetId::derive_for_workbook(workbook.id(), name);
            let sheet = Sheet::from_name(sheet_id.clone(), *name, SheetKind::Worksheet)
                .expect("valid sheet name");
            workbook.add_sheet(sheet).expect("sheet added");
            sheets.insert((*name).to_owned(), sheet_id);
        }
        Self { workbook, sheets }
    }

    pub(crate) fn sheet_id(&self, name: &str) -> SheetId {
        self.sheets
            .get(name)
            .cloned()
            .expect("fixture sheet exists")
    }

    pub(crate) fn set_value(&mut self, sheet: &str, a1: &str, value: CellValue) {
        let sheet_id = self.sheet_id(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid cell");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .set_value(addr, value);
    }

    pub(crate) fn set_number(&mut self, sheet: &str, a1: &str, value: f64) {
        self.set_value(sheet, a1, CellValue::Number(value));
    }

    pub(crate) fn set_text(&mut self, sheet: &str, a1: &str, value: &str) {
        self.set_value(sheet, a1, CellValue::Text(value.to_owned()));
    }

    pub(crate) fn set_bool(&mut self, sheet: &str, a1: &str, value: bool) {
        self.set_value(sheet, a1, CellValue::Bool(value));
    }

    pub(crate) fn set_formula(&mut self, sheet: &str, a1: &str, raw: &str) {
        let sheet_id = self.sheet_id(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid cell");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .insert(addr, Cell::from_formula(CoreFormula::normal(raw)));
    }

    pub(crate) fn set_array_formula(&mut self, sheet: &str, a1: &str, raw: &str, range: &str) {
        let sheet_id = self.sheet_id(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid cell");
        let range = RangeRef::parse_a1(range).expect("valid range");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .insert(
                addr,
                Cell::from_formula(CoreFormula::new(raw, FormulaKind::array(Some(range)))),
            );
    }

    pub(crate) fn add_name(&mut self, name: &str, refers_to: &str) {
        let defined = DefinedName::new(name, DefinedNameScope::Workbook, refers_to)
            .expect("defined name valid");
        self.workbook
            .add_defined_name(defined)
            .expect("defined name added");
    }

    pub(crate) fn add_scoped_name(&mut self, sheet: &str, name: &str, refers_to: &str) {
        let scope = DefinedNameScope::Sheet(self.sheet_id(sheet));
        let defined = DefinedName::new(name, scope, refers_to).expect("defined name valid");
        self.workbook
            .add_defined_name(defined)
            .expect("defined name added");
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    pub(crate) fn add_table(
        &mut self,
        id: u32,
        name: &str,
        sheet: &str,
        range: &str,
        columns: &[&str],
        header: bool,
        totals: bool,
    ) {
        let sheet_id = self.sheet_id(sheet);
        let columns = columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                TableColumn::new(u32::try_from(index).unwrap_or(0) + 1, *column)
                    .expect("valid column")
            })
            .collect();
        let table = Table::new(
            id,
            name,
            sheet_id,
            RangeRef::parse_a1(range).expect("table range"),
            columns,
        )
        .expect("valid table")
        .with_header_row(header)
        .with_totals_row(totals);
        self.workbook.add_table(table).expect("table added");
    }

    pub(crate) fn eval(&self, sheet: &str, raw: &str) -> Evaluation {
        let registry = teburu_functions::builtin_registry();
        let mut env = MockEnvironment::default();
        let limits = Limits::default();
        let sheet_id = self.sheet_id(sheet);
        evaluate_formula_at(
            &self.workbook,
            &registry,
            &mut env,
            &limits,
            &sheet_id,
            None,
            raw,
        )
        .expect("evaluation succeeds")
    }

    pub(crate) fn eval_at(&self, sheet: &str, anchor: &str, raw: &str) -> Evaluation {
        let registry = teburu_functions::builtin_registry();
        let mut env = MockEnvironment::default();
        let limits = Limits::default();
        let sheet_id = self.sheet_id(sheet);
        let anchor = CellAddr::parse_a1(anchor).expect("anchor");
        evaluate_formula_at(
            &self.workbook,
            &registry,
            &mut env,
            &limits,
            &sheet_id,
            Some(anchor),
            raw,
        )
        .expect("evaluation succeeds")
    }

    pub(crate) fn eval_with(
        &self,
        sheet: &str,
        raw: &str,
        env: &mut dyn CalcEnvironment,
        limits: &Limits,
        registry: &FunctionRegistry,
    ) -> Result<Evaluation, teburu_calc::EvalError> {
        let sheet_id = self.sheet_id(sheet);
        evaluate_formula_at(&self.workbook, registry, env, limits, &sheet_id, None, raw)
    }

    pub(crate) fn eval_number(&self, sheet: &str, raw: &str) -> f64 {
        match self.eval(sheet, raw).value {
            Value::Number(number) => number,
            other => panic!("expected number for {raw}, got {other:?}"),
        }
    }

    pub(crate) fn eval_text(&self, sheet: &str, raw: &str) -> String {
        match self.eval(sheet, raw).value {
            Value::Text(text) => text,
            other => panic!("expected text for {raw}, got {other:?}"),
        }
    }

    pub(crate) fn eval_bool(&self, sheet: &str, raw: &str) -> bool {
        match self.eval(sheet, raw).value {
            Value::Bool(boolean) => boolean,
            other => panic!("expected bool for {raw}, got {other:?}"),
        }
    }

    pub(crate) fn eval_error(&self, sheet: &str, raw: &str) -> ExcelError {
        match self.eval(sheet, raw).value {
            Value::Error(error) => error,
            other => panic!("expected error for {raw}, got {other:?}"),
        }
    }
}
