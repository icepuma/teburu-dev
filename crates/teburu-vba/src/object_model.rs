//! Core V2/V3 Excel object-model bridge.
//!
//! The interpreter talks to a workbook exclusively through [`WorkbookHost`].
//! Two implementations are provided:
//!
//! - [`MemoryWorkbook`]: deterministic in-memory cells, names, tables, and
//!   minimal evaluation hooks for tests and headless scenarios.
//! - [`CoreWorkbookHost`]: operates on `teburu_core::Workbook` and
//!   [`DocumentWorkbookHost`]: operates on `teburu_core::WorkbookDocument`
//!   through its lossless `apply_a1_edit` API (never touching OOXML or
//!   `vbaProject.bin`).
//!
//! A later facade/runtime slice can provide a `WorkbookHost` implementation
//! that delegates reads/writes/recalculation/evaluation to `teburu-runtime` /
//! `teburu-calc`. Structural edits (adding/removing sheets or rows) fail closed
//! until F3; formatting/validation/comments/shapes metadata is not persisted by
//! this bridge and returns typed unsupported-member diagnostics.

use std::collections::BTreeMap;
use std::fmt;

use teburu_core::{
    Cell, CellAddr, CellEdit, CellValue, DefinedName, DefinedNameScope, ExcelError, Formula,
    RangeRef, SheetId, WorkbookDocument,
};

use crate::capability::FormSpec;
use crate::forms::{FormDefinition, validate_form_response};
use crate::value::{ArrayDim, ObjectRef, Value, VbaArray, VbaType, error_number};

/// Snapshot of one cell for object-model reads.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSnapshot {
    /// Cell value (formula cached value or literal value); `Empty` if blank or
    /// only a formula without cache.
    pub value: CellValue,
    /// Raw formula text (including leading `=`) when the cell contains a
    /// formula.
    pub formula: Option<String>,
}

impl CellSnapshot {
    /// Creates a snapshot with only a value.
    #[must_use]
    pub fn value(value: CellValue) -> Self {
        Self {
            value,
            formula: None,
        }
    }
}

/// Defined-name metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameInfo {
    /// Name text.
    pub name: String,
    /// Raw `RefersTo` formula/reference text.
    pub refers_to: String,
    /// Optional sheet scope.
    pub scope_sheet: Option<String>,
    /// Whether hidden.
    pub hidden: bool,
}

/// Table column metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumnInfo {
    /// Column name.
    pub name: String,
    /// 1-based column index.
    pub index: usize,
    /// Optional calculated column formula.
    pub calculated_formula: Option<String>,
    /// Optional totals row function.
    pub totals_function: Option<String>,
}

/// Table metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableInfo {
    /// Table name.
    pub name: String,
    /// Worksheet name.
    pub sheet: String,
    /// Full table reference.
    pub range: RangeRef,
    /// Whether the table has a header row.
    pub has_header: bool,
    /// Whether the table has a totals row.
    pub has_totals: bool,
    /// Columns in order.
    pub columns: Vec<TableColumnInfo>,
}

/// Typed host bridge error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// Unknown sheet name.
    UnknownSheet(String),
    /// Invalid address/reference.
    InvalidReference(String),
    /// Unsupported/structural operation.
    Unsupported(String),
    /// Invalid argument.
    InvalidArgument(String),
    /// Range exceeds configured cell limits.
    RangeTooLarge {
        /// Requested cell count.
        cells: u64,
        /// Limit.
        limit: u64,
    },
    /// Edits are blocked (for example fidelity/edit guardrails).
    EditBlocked(String),
    /// Evaluation/function failure.
    Evaluation(String),
}

impl HostError {
    /// Returns a stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnknownSheet(_) => "vba.object.unknown_sheet",
            Self::InvalidReference(_) => "vba.object.invalid_reference",
            Self::Unsupported(_) => "vba.object.unsupported_operation",
            Self::InvalidArgument(_) => "vba.object.invalid_argument",
            Self::RangeTooLarge { .. } => "vba.object.range_too_large",
            Self::EditBlocked(_) => "vba.object.edit_blocked",
            Self::Evaluation(_) => "vba.object.evaluation_failed",
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSheet(sheet) => write!(formatter, "unknown worksheet '{sheet}'"),
            Self::InvalidReference(detail) => write!(formatter, "invalid reference: {detail}"),
            Self::Unsupported(detail) => write!(formatter, "unsupported: {detail}"),
            Self::InvalidArgument(detail) => write!(formatter, "invalid argument: {detail}"),
            Self::RangeTooLarge { cells, limit } => {
                write!(
                    formatter,
                    "range has {cells} cells, exceeding limit {limit}"
                )
            }
            Self::EditBlocked(detail) => write!(formatter, "edit blocked: {detail}"),
            Self::Evaluation(detail) => write!(formatter, "evaluation failed: {detail}"),
        }
    }
}

impl std::error::Error for HostError {}

/// Maximum cells read or written through the object bridge in one operation.
pub const MAX_BRIDGE_RANGE_CELLS: u64 = 500_000;

/// Workbook host bridge consumed by the VBA object model and event dispatcher.
///
/// Implementations own all workbook state; the interpreter itself never edits
/// `vbaProject.bin` or anything outside this trait. `clone_box` provides the
/// deterministic snapshot used by resumable execution replay.
pub trait WorkbookHost: fmt::Debug {
    /// Deep-clones the bridge state for snapshot/replay.
    fn clone_box(&self) -> Box<dyn WorkbookHost>;
    /// Workbook display name.
    fn workbook_name(&self) -> String;
    /// Worksheet names in tab order.
    fn sheet_names(&self) -> Vec<String>;
    /// Visibility string: `visible`, `hidden`, or `very_hidden`.
    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        let _ = sheet;
        Ok("visible".to_string())
    }
    /// Active worksheet name.
    fn active_sheet(&self) -> String;
    /// Sets the active worksheet.
    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError>;
    /// Reads one cell.
    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError>;
    /// Reads a rectangular range as row-major values.
    fn range_values(&self, sheet: &str, range: RangeRef) -> Result<Vec<Vec<CellValue>>, HostError> {
        let cells = range.cell_count();
        if cells > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells,
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let mut rows = Vec::new();
        for row in range.top_left().row()..=range.bottom_right().row() {
            let mut values = Vec::new();
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                values.push(
                    self.cell(sheet, addr)?
                        .map_or(CellValue::Empty, |cell| cell.value),
                );
            }
            rows.push(values);
        }
        Ok(rows)
    }
    /// Reads a rectangular range as row-major formula text (or `None`).
    fn range_formulas(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Vec<Vec<Option<String>>>, HostError> {
        let cells = range.cell_count();
        if cells > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells,
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let mut rows = Vec::new();
        for row in range.top_left().row()..=range.bottom_right().row() {
            let mut values = Vec::new();
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                values.push(self.cell(sheet, addr)?.and_then(|cell| cell.formula));
            }
            rows.push(values);
        }
        Ok(rows)
    }
    /// Writes values starting at `start` (row-major matrix).
    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError>;
    /// Writes formulas starting at `start` (row-major matrix; entries empty
    /// mean clear).
    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError>;
    /// Clears cells (values/formulas; `clear_formats` reserved for hosts that
    /// model formatting metadata).
    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError>;
    /// Defined names.
    fn names(&self) -> Vec<NameInfo> {
        Vec::new()
    }
    /// Adds a workbook-scoped defined name.
    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        let _ = (name, refers_to);
        Err(HostError::Unsupported(
            "defined-name mutation is not supported by this bridge".to_string(),
        ))
    }
    /// Deletes a workbook-scoped defined name.
    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        let _ = name;
        Err(HostError::Unsupported(
            "defined-name deletion is not supported by this bridge".to_string(),
        ))
    }
    /// Tables in the workbook.
    fn tables(&self) -> Vec<TableInfo> {
        Vec::new()
    }
    /// Evaluates an Excel expression (`Evaluate` hook).
    fn evaluate(&mut self, expression: &str) -> Result<CellValue, HostError> {
        let _ = expression;
        Err(HostError::Unsupported(
            "Evaluate requires a calculation bridge".to_string(),
        ))
    }
    /// Calls a worksheet function (`WorksheetFunction.*` hook).
    fn worksheet_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        let _ = (name, args);
        Err(HostError::Unsupported(
            "worksheet-function bridge is not configured".to_string(),
        ))
    }
    /// Requests recalculation; returns the recalculation revision/generation.
    fn recalculate(&mut self) -> Result<u64, HostError> {
        Ok(self.revision())
    }
    /// Monotonic edit revision.
    fn revision(&self) -> u64;
    /// Whether events are enabled (Application.EnableEvents).
    fn enable_events(&self) -> bool {
        true
    }
    /// Sets events enabled.
    fn set_enable_events(&mut self, enabled: bool) {
        let _ = enabled;
    }
    /// Calculation mode (`automatic`, `manual`, `automatic_except_tables`).
    fn calculation_mode(&self) -> String {
        "automatic".to_string()
    }
    /// Sets the calculation mode.
    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        let _ = mode;
        Err(HostError::Unsupported(
            "calculation mode mutation is not supported by this bridge".to_string(),
        ))
    }
    /// Used-range bounds for `End`/`CurrentRegion` optimization (inclusive).
    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let _ = sheet;
        Ok(None)
    }
    /// Transaction checkpoint hook (host/calc integration).
    fn checkpoint(&self) -> Result<u64, HostError> {
        Ok(self.revision())
    }
    /// Rollback hint to a checkpoint (host/calc integration). Default is
    /// unsupported.
    fn rollback(&mut self, checkpoint: u64) -> Result<(), HostError> {
        let _ = checkpoint;
        Err(HostError::Unsupported(
            "rollback is not supported by this bridge".to_string(),
        ))
    }
}

/// Deterministic in-memory workbook bridge for tests and headless scenarios.
#[derive(Debug, Clone)]
pub struct MemoryWorkbook {
    name: String,
    sheets: Vec<MemorySheet>,
    active_sheet: String,
    names: Vec<NameInfo>,
    tables: Vec<TableInfo>,
    revision: u64,
    enable_events: bool,
    calculation_mode: String,
    evaluate_results: BTreeMap<String, CellValue>,
    function_results: BTreeMap<String, CellValue>,
}

#[derive(Debug, Clone)]
struct MemorySheet {
    name: String,
    visibility: String,
    cells: BTreeMap<(u32, u32), CellSnapshot>,
}

impl MemoryWorkbook {
    /// Creates a workbook with one visible sheet named `Sheet1`.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sheets: vec![MemorySheet {
                name: "Sheet1".to_string(),
                visibility: "visible".to_string(),
                cells: BTreeMap::new(),
            }],
            active_sheet: "Sheet1".to_string(),
            names: Vec::new(),
            tables: Vec::new(),
            revision: 0,
            enable_events: true,
            calculation_mode: "automatic".to_string(),
            evaluate_results: BTreeMap::new(),
            function_results: BTreeMap::new(),
        }
    }

    /// Adds a worksheet.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::InvalidArgument`] for duplicate names.
    pub fn with_sheet(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if !self.sheets.iter().any(|sheet| sheet.name == name) {
            self.sheets.push(MemorySheet {
                name: name.clone(),
                visibility: "visible".to_string(),
                cells: BTreeMap::new(),
            });
            if self.sheets.len() == 1 {
                self.active_sheet = name;
            }
        }
        self
    }

    /// Sets sheet visibility metadata.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::UnknownSheet`] for an unknown sheet.
    pub fn set_sheet_visibility(&mut self, sheet: &str, visibility: &str) -> Result<(), HostError> {
        let target = self
            .sheets
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(sheet))
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        target.visibility = match visibility {
            "hidden" => "hidden".to_string(),
            "very_hidden" => "very_hidden".to_string(),
            _ => "visible".to_string(),
        };
        Ok(())
    }

    /// Sets a single cell value (test helper).
    ///
    /// # Errors
    ///
    /// Returns [`HostError`] for unknown sheets or invalid addresses.
    pub fn set_cell(&mut self, sheet: &str, a1: &str, value: CellValue) -> Result<(), HostError> {
        let addr =
            CellAddr::parse_a1(a1).map_err(|err| HostError::InvalidReference(err.to_string()))?;
        self.set_range_values(sheet, addr, &[vec![value]])
    }

    /// Sets a single cell formula (test helper).
    ///
    /// # Errors
    ///
    /// Returns [`HostError`] for unknown sheets or invalid addresses.
    pub fn set_formula(&mut self, sheet: &str, a1: &str, formula: &str) -> Result<(), HostError> {
        let addr =
            CellAddr::parse_a1(a1).map_err(|err| HostError::InvalidReference(err.to_string()))?;
        self.set_range_formulas(sheet, addr, &[vec![formula.to_string()]])
    }

    /// Installs a deterministic `Evaluate` result.
    pub fn set_evaluate_result(&mut self, expression: &str, result: CellValue) {
        self.evaluate_results.insert(expression.to_string(), result);
    }

    /// Installs a deterministic worksheet-function result keyed by
    /// `UPPERNAME/argcount`.
    pub fn set_function_result(&mut self, name: &str, arg_count: usize, result: CellValue) {
        self.function_results.insert(
            format!("{}/{}", name.to_ascii_uppercase(), arg_count),
            result,
        );
    }

    /// Adds a defined name (test helper).
    pub fn add_name(&mut self, name: impl Into<String>, refers_to: impl Into<String>) {
        let name = name.into();
        self.names
            .retain(|existing| !existing.name.eq_ignore_ascii_case(&name));
        self.names.push(NameInfo {
            name,
            refers_to: refers_to.into(),
            scope_sheet: None,
            hidden: false,
        });
    }

    /// Adds a table definition (test helper); cells are not auto-populated.
    pub fn add_table(&mut self, info: TableInfo) {
        self.tables
            .retain(|existing| !existing.name.eq_ignore_ascii_case(&info.name));
        self.tables.push(info);
    }

    /// Returns the underlying workbook revision.
    #[must_use]
    pub const fn revision_value(&self) -> u64 {
        self.revision
    }

    fn sheet_index(&self, sheet: &str) -> Option<usize> {
        self.sheets
            .iter()
            .position(|candidate| candidate.name == sheet)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|candidate| candidate.name.eq_ignore_ascii_case(sheet))
            })
    }
}

impl Default for MemoryWorkbook {
    fn default() -> Self {
        Self::new("Book1")
    }
}

fn host_error_vba(error: HostError) -> ObjectError {
    ObjectError::Vba {
        number: 1004,
        description: error.to_string(),
    }
}

impl WorkbookHost for MemoryWorkbook {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(self.clone())
    }

    fn workbook_name(&self) -> String {
        self.name.clone()
    }

    fn sheet_names(&self) -> Vec<String> {
        self.sheets.iter().map(|sheet| sheet.name.clone()).collect()
    }

    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        self.sheet_index(sheet)
            .map(|index| self.sheets[index].visibility.clone())
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))
    }

    fn active_sheet(&self) -> String {
        self.active_sheet.clone()
    }

    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.active_sheet = self.sheets[index].name.clone();
        Ok(())
    }

    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.sheets[index]
            .cells
            .get(&(addr.row(), addr.col()))
            .cloned())
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let key = (addr.row(), addr.col());
                if matches!(value, CellValue::Empty) {
                    self.sheets[index].cells.remove(&key);
                } else {
                    self.sheets[index].cells.insert(
                        key,
                        CellSnapshot {
                            value: value.clone(),
                            formula: None,
                        },
                    );
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let key = (addr.row(), addr.col());
                if formula.trim().is_empty() {
                    self.sheets[index].cells.remove(&key);
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    self.sheets[index].cells.insert(
                        key,
                        CellSnapshot {
                            value: CellValue::Empty,
                            formula: Some(text),
                        },
                    );
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let _ = clear_formats;
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                self.sheets[index].cells.remove(&(row, col));
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn names(&self) -> Vec<NameInfo> {
        self.names.clone()
    }

    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        if name.is_empty() || refers_to.is_empty() {
            return Err(HostError::InvalidArgument(
                "name and RefersTo must be non-empty".to_string(),
            ));
        }
        self.add_name(name, refers_to);
        self.revision += 1;
        Ok(())
    }

    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        let before = self.names.len();
        self.names
            .retain(|existing| !existing.name.eq_ignore_ascii_case(name));
        if self.names.len() == before {
            return Err(HostError::InvalidArgument(format!(
                "defined name '{name}' not found"
            )));
        }
        self.revision += 1;
        Ok(())
    }

    fn tables(&self) -> Vec<TableInfo> {
        self.tables.clone()
    }

    fn evaluate(&mut self, expression: &str) -> Result<CellValue, HostError> {
        let trimmed = expression.trim();
        if let Some(result) = self.evaluate_results.get(trimmed) {
            return Ok(result.clone());
        }
        let body = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
        if let Some(result) = self.evaluate_results.get(body) {
            return Ok(result.clone());
        }
        Ok(simple_evaluate(self, body))
    }

    fn worksheet_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        let upper = name.to_ascii_uppercase();
        if let Some(result) = self
            .function_results
            .get(&format!("{upper}/{}", args.len()))
        {
            return Ok(result.clone());
        }
        simple_worksheet_function(&upper, args)
    }

    fn recalculate(&mut self) -> Result<u64, HostError> {
        self.revision += 1;
        Ok(self.revision)
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn enable_events(&self) -> bool {
        self.enable_events
    }

    fn set_enable_events(&mut self, enabled: bool) {
        self.enable_events = enabled;
    }

    fn calculation_mode(&self) -> String {
        self.calculation_mode.clone()
    }

    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        let lower = mode.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "automatic" | "manual" | "automatic_except_tables"
        ) {
            return Err(HostError::InvalidArgument(
                "calculation mode must be -4105 (automatic), -4135 (manual), or 2".to_string(),
            ));
        }
        self.calculation_mode = lower;
        Ok(())
    }

    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        let Some((&(r1, c1), _)) = self.sheets[index].cells.iter().next() else {
            return Ok(None);
        };
        let mut min_row = r1;
        let mut min_col = c1;
        let mut max_row = r1;
        let mut max_col = c1;
        for &(row, col) in self.sheets[index].cells.keys() {
            min_row = min_row.min(row);
            min_col = min_col.min(col);
            max_row = max_row.max(row);
            max_col = max_col.max(col);
        }
        let top_left = CellAddr::new(min_row, min_col)
            .map_err(|err| HostError::InvalidReference(err.to_string()))?;
        let bottom_right = CellAddr::new(max_row, max_col)
            .map_err(|err| HostError::InvalidReference(err.to_string()))?;
        Ok(Some((top_left, bottom_right)))
    }
}

fn simple_evaluate(workbook: &MemoryWorkbook, body: &str) -> CellValue {
    if body.is_empty() {
        return CellValue::Empty;
    }
    let trimmed = body.trim_start();
    if (trimmed.starts_with('"') || trimmed.starts_with('\''))
        && let Some(value) = parse_simple_literal(trimmed)
    {
        return value;
    }
    let mut parser = SimpleExprParser {
        chars: body.chars().collect(),
        position: 0,
        workbook,
    };
    match parser.parse_expr() {
        Some(value) => value,
        None => CellValue::Error(ExcelError::Name),
    }
}

fn parse_simple_literal(body: &str) -> Option<CellValue> {
    if let Ok(number) = body.parse::<f64>() {
        return CellValue::number(number).ok();
    }
    let upper = body.to_ascii_uppercase();
    if upper == "TRUE" {
        return Some(CellValue::Bool(true));
    }
    if upper == "FALSE" {
        return Some(CellValue::Bool(false));
    }
    if let Some(rest) = body.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return Some(CellValue::Text(rest.to_string()));
    }
    if let Ok(error) = ExcelError::parse(&upper) {
        return Some(CellValue::Error(error));
    }
    None
}

struct SimpleExprParser<'a> {
    chars: Vec<char>,
    position: usize,
    workbook: &'a MemoryWorkbook,
}

impl SimpleExprParser<'_> {
    fn skip_ws(&mut self) {
        while self
            .chars
            .get(self.position)
            .is_some_and(|ch| ch.is_whitespace())
        {
            self.position += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_ws();
        self.chars.get(self.position).copied()
    }

    fn consume(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn parse_expr(&mut self) -> Option<CellValue> {
        let mut left = self.parse_term()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.position += 1;
                    let right = self.parse_term()?;
                    left = numeric_binary(left, right, |a, b| a + b)?;
                }
                Some('-') => {
                    self.position += 1;
                    let right = self.parse_term()?;
                    left = numeric_binary(left, right, |a, b| a - b)?;
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_term(&mut self) -> Option<CellValue> {
        let mut left = self.parse_factor()?;
        loop {
            match self.peek() {
                Some('*') => {
                    self.position += 1;
                    let right = self.parse_factor()?;
                    left = numeric_binary(left, right, |a, b| a * b)?;
                }
                Some('/') => {
                    self.position += 1;
                    let right = self.parse_factor()?;
                    if matches!(right, CellValue::Number(value) if value == 0.0) {
                        left = CellValue::Error(ExcelError::Div0);
                    } else {
                        left = numeric_binary(left, right, |a, b| a / b)?;
                    }
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_factor(&mut self) -> Option<CellValue> {
        match self.peek()? {
            '-' => {
                self.position += 1;
                let value = self.parse_factor()?;
                match value {
                    CellValue::Number(number) => CellValue::number(-number).ok(),
                    _ => Some(CellValue::Error(ExcelError::Value)),
                }
            }
            '+' => {
                self.position += 1;
                self.parse_factor()
            }
            '(' => {
                self.position += 1;
                let value = self.parse_expr()?;
                if !self.consume(')') {
                    return None;
                }
                Some(value)
            }
            '"' => {
                self.position += 1;
                let mut text = String::new();
                while let Some(ch) = self.chars.get(self.position).copied() {
                    self.position += 1;
                    if ch == '"' {
                        break;
                    }
                    text.push(ch);
                }
                Some(CellValue::Text(text))
            }
            ch if ch.is_ascii_digit() || ch == '.' => {
                let start = self.position;
                while self
                    .chars
                    .get(self.position)
                    .is_some_and(|c| c.is_ascii_digit() || *c == '.')
                {
                    self.position += 1;
                }
                let text: String = self.chars[start..self.position].iter().collect();
                let number: f64 = text.parse().ok()?;
                CellValue::number(number).ok()
            }
            ch if ch.is_ascii_alphabetic() || ch == '$' => {
                let start = self.position;
                while self
                    .chars
                    .get(self.position)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '$' || *c == '_')
                {
                    self.position += 1;
                }
                let word: String = self.chars[start..self.position].iter().collect();
                let upper = word.to_ascii_uppercase();
                if upper == "TRUE" {
                    return Some(CellValue::Bool(true));
                }
                if upper == "FALSE" {
                    return Some(CellValue::Bool(false));
                }
                if let Ok(addr) = CellAddr::parse_a1(&word) {
                    return Some(
                        self.workbook
                            .active_sheet_name()
                            .and_then(|sheet| self.workbook.cell(&sheet, addr).ok().flatten())
                            .map_or(CellValue::Empty, |cell| cell.value),
                    );
                }
                Some(CellValue::Error(ExcelError::Name))
            }
            _ => None,
        }
    }
}

fn numeric_binary(
    left: CellValue,
    right: CellValue,
    operation: impl FnOnce(f64, f64) -> f64,
) -> Option<CellValue> {
    let (CellValue::Number(a), CellValue::Number(b)) = (left, right) else {
        return Some(CellValue::Error(ExcelError::Value));
    };
    CellValue::number(operation(a, b)).ok()
}

impl MemoryWorkbook {
    fn active_sheet_name(&self) -> Option<String> {
        Some(self.active_sheet.clone())
    }
}

fn simple_worksheet_function(name: &str, args: &[CellValue]) -> Result<CellValue, HostError> {
    let numbers = || -> Vec<f64> {
        args.iter()
            .filter_map(|value| match value {
                CellValue::Number(number) => Some(*number),
                CellValue::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
                _ => None,
            })
            .collect()
    };
    match name {
        "SUM" => {
            let total: f64 = numbers().iter().sum();
            Ok(CellValue::number(total).unwrap_or(CellValue::Error(ExcelError::Num)))
        }
        "AVERAGE" => {
            let values = numbers();
            if values.is_empty() {
                return Ok(CellValue::Error(ExcelError::Div0));
            }
            let total: f64 = values.iter().sum();
            Ok(CellValue::number(total / values.len() as f64)
                .unwrap_or(CellValue::Error(ExcelError::Num)))
        }
        "MIN" => {
            let values = numbers();
            Ok(
                CellValue::number(values.iter().copied().fold(f64::INFINITY, f64::min))
                    .unwrap_or(CellValue::Empty),
            )
        }
        "MAX" => {
            let values = numbers();
            Ok(
                CellValue::number(values.iter().copied().fold(f64::NEG_INFINITY, f64::max))
                    .unwrap_or(CellValue::Empty),
            )
        }
        "COUNT" => Ok(CellValue::Number(numbers().len() as f64)),
        "ABS" => match args.first() {
            Some(CellValue::Number(value)) => {
                Ok(CellValue::number(value.abs()).unwrap_or(CellValue::Error(ExcelError::Num)))
            }
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        "LEN" => match args.first() {
            Some(CellValue::Text(text)) => Ok(CellValue::Number(text.chars().count() as f64)),
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        "UPPER" => match args.first() {
            Some(CellValue::Text(text)) => Ok(CellValue::Text(text.to_uppercase())),
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        "LOWER" => match args.first() {
            Some(CellValue::Text(text)) => Ok(CellValue::Text(text.to_lowercase())),
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        _ => Err(HostError::Unsupported(format!(
            "worksheet function '{name}' is not available in the deterministic bridge"
        ))),
    }
}

/// Workbook host backed by `teburu_core::Workbook` (no OOXML/package involved).
///
/// Edits mutate the sparse core model directly; structural edits are rejected.
#[derive(Debug, Clone)]
pub struct CoreWorkbookHost {
    workbook: teburu_core::Workbook,
    active_sheet: String,
    revision: u64,
    enable_events: bool,
    calculation_mode: String,
}

impl CoreWorkbookHost {
    /// Wraps a core workbook.
    #[must_use]
    pub fn new(workbook: teburu_core::Workbook) -> Self {
        let active_sheet = workbook
            .sheets()
            .first()
            .map(|sheet| sheet.name().as_str().to_string())
            .unwrap_or_default();
        let calculation_mode = workbook.calc_settings().mode().as_str().to_string();
        Self {
            workbook,
            active_sheet,
            revision: 0,
            enable_events: true,
            calculation_mode,
        }
    }

    /// Returns the underlying workbook.
    #[must_use]
    pub const fn workbook(&self) -> &teburu_core::Workbook {
        &self.workbook
    }

    /// Consumes the host and returns the workbook.
    #[must_use]
    pub fn into_workbook(self) -> teburu_core::Workbook {
        self.workbook
    }

    fn sheet_index(&self, sheet: &str) -> Option<usize> {
        self.workbook
            .sheets()
            .iter()
            .position(|candidate| candidate.name().as_str() == sheet)
            .or_else(|| {
                self.workbook
                    .sheets()
                    .iter()
                    .position(|candidate| candidate.name().as_str().eq_ignore_ascii_case(sheet))
            })
    }
}

impl WorkbookHost for CoreWorkbookHost {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(self.clone())
    }

    fn workbook_name(&self) -> String {
        self.workbook
            .metadata()
            .title
            .clone()
            .unwrap_or_else(|| "Book1".to_string())
    }

    fn sheet_names(&self) -> Vec<String> {
        self.workbook
            .sheets()
            .iter()
            .map(|sheet| sheet.name().as_str().to_string())
            .collect()
    }

    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.workbook.sheets()[index]
            .visibility()
            .as_str()
            .to_string())
    }

    fn active_sheet(&self) -> String {
        self.active_sheet.clone()
    }

    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.active_sheet = self.workbook.sheets()[index].name().as_str().to_string();
        Ok(())
    }

    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        let cell = self.workbook.sheets()[index].cell(addr);
        Ok(cell.map(|cell| CellSnapshot {
            value: cell
                .cached_value()
                .cloned()
                .or_else(|| cell.value().cloned())
                .unwrap_or(CellValue::Empty),
            formula: cell.formula().map(|formula| formula.raw_text().to_string()),
        }))
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let sheet_ref = self
                    .workbook
                    .sheet_at_mut(index)
                    .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
                if matches!(value, CellValue::Empty) {
                    sheet_ref.data_mut().remove(addr);
                } else {
                    sheet_ref.data_mut().set_value(addr, value.clone());
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let sheet_ref = self
                    .workbook
                    .sheet_at_mut(index)
                    .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
                if formula.trim().is_empty() {
                    sheet_ref.data_mut().remove(addr);
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    let mut parsed = Formula::normal(text);
                    parsed.set_cached_value(None);
                    sheet_ref
                        .data_mut()
                        .insert(addr, Cell::from_formula(parsed));
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let _ = clear_formats;
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let sheet_ref = self
            .workbook
            .sheet_at_mut(index)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                if let Ok(addr) = CellAddr::new(row, col) {
                    sheet_ref.data_mut().remove(addr);
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn names(&self) -> Vec<NameInfo> {
        self.workbook
            .defined_names()
            .iter()
            .map(|name| NameInfo {
                name: name.name().to_string(),
                refers_to: name.refers_to().to_string(),
                scope_sheet: name.scope().sheet_id().and_then(|id| {
                    self.workbook
                        .sheet(id)
                        .map(|sheet| sheet.name().as_str().to_string())
                }),
                hidden: name.is_hidden(),
            })
            .collect()
    }

    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        let defined = DefinedName::new(name, DefinedNameScope::Workbook, refers_to)
            .map_err(|err| HostError::InvalidArgument(err.to_string()))?;
        self.workbook
            .add_defined_name(defined)
            .map_err(|err| HostError::EditBlocked(err.to_string()))?;
        self.revision += 1;
        Ok(())
    }

    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        let _ = name;
        Err(HostError::Unsupported(
            "defined-name deletion is not supported for core Workbook hosts".to_string(),
        ))
    }

    fn tables(&self) -> Vec<TableInfo> {
        self.workbook
            .tables()
            .iter()
            .map(|table| TableInfo {
                name: table.name().to_string(),
                sheet: self
                    .workbook
                    .sheet(table.sheet())
                    .map(|sheet| sheet.name().as_str().to_string())
                    .unwrap_or_default(),
                range: table.reference(),
                has_header: table.has_header_row(),
                has_totals: table.has_totals_row(),
                columns: table
                    .columns()
                    .iter()
                    .enumerate()
                    .map(|(index, column)| TableColumnInfo {
                        name: column.name().to_string(),
                        index: index + 1,
                        calculated_formula: column
                            .calculated_column_formula()
                            .map(|formula| formula.raw_text().to_string()),
                        totals_function: column.totals_row_function().map(str::to_string),
                    })
                    .collect(),
            })
            .collect()
    }

    fn recalculate(&mut self) -> Result<u64, HostError> {
        self.revision += 1;
        Ok(self.revision)
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn enable_events(&self) -> bool {
        self.enable_events
    }

    fn set_enable_events(&mut self, enabled: bool) {
        self.enable_events = enabled;
    }

    fn calculation_mode(&self) -> String {
        self.calculation_mode.clone()
    }

    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        let lower = mode.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "automatic" | "manual" | "automatic_except_tables"
        ) {
            return Err(HostError::InvalidArgument(format!(
                "unsupported calculation mode '{mode}'"
            )));
        }
        self.calculation_mode = lower;
        Ok(())
    }

    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.workbook.sheets()[index]
            .data()
            .bounds()
            .map(|bounds| (bounds.top_left(), bounds.bottom_right())))
    }
}

/// Workbook host backed by a `teburu_core::WorkbookDocument`.
///
/// Edits flow through `WorkbookDocument::apply_edit`/`apply_a1_edit`, honoring
/// lossless guardrails, edit blockers, and revision tracking. Structural
/// edits fail closed. `vbaProject.bin` is never touched by this bridge.
#[derive(Debug)]
pub struct DocumentWorkbookHost {
    document: WorkbookDocument,
    active_sheet: String,
}

impl DocumentWorkbookHost {
    /// Wraps a core workbook document.
    #[must_use]
    pub fn new(document: WorkbookDocument) -> Self {
        let active_sheet = document
            .workbook()
            .sheets()
            .first()
            .map(|sheet| sheet.name().as_str().to_string())
            .unwrap_or_default();
        Self {
            document,
            active_sheet,
        }
    }

    /// Returns the underlying document.
    #[must_use]
    pub const fn document(&self) -> &WorkbookDocument {
        &self.document
    }

    /// Consumes the host and returns the document.
    #[must_use]
    pub fn into_document(self) -> WorkbookDocument {
        self.document
    }

    fn sheet_id_and_name(&self, sheet: &str) -> Result<(SheetId, String), HostError> {
        let candidate = self
            .document
            .workbook()
            .sheets()
            .iter()
            .find(|candidate| candidate.name().as_str() == sheet)
            .or_else(|| {
                self.document
                    .workbook()
                    .sheets()
                    .iter()
                    .find(|candidate| candidate.name().as_str().eq_ignore_ascii_case(sheet))
            })
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok((
            candidate.id().clone(),
            candidate.name().as_str().to_string(),
        ))
    }
}

impl WorkbookHost for DocumentWorkbookHost {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(Self {
            document: self.document.clone(),
            active_sheet: self.active_sheet.clone(),
        })
    }

    fn workbook_name(&self) -> String {
        self.document
            .workbook()
            .metadata()
            .title
            .clone()
            .unwrap_or_else(|| "Book1".to_string())
    }

    fn sheet_names(&self) -> Vec<String> {
        self.document
            .workbook()
            .sheets()
            .iter()
            .map(|sheet| sheet.name().as_str().to_string())
            .collect()
    }

    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self
            .document
            .sheet(&id)
            .map(|sheet| sheet.visibility().as_str().to_string())
            .unwrap_or_else(|| "visible".to_string()))
    }

    fn active_sheet(&self) -> String {
        self.active_sheet.clone()
    }

    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        let (_, name) = self.sheet_id_and_name(sheet)?;
        self.active_sheet = name;
        Ok(())
    }

    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self.document.cell(&id, addr).map(|cell| CellSnapshot {
            value: cell
                .cached_value()
                .cloned()
                .or_else(|| cell.value().cloned())
                .unwrap_or(CellValue::Empty),
            formula: cell.formula().map(|formula| formula.raw_text().to_string()),
        }))
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let edit = if matches!(value, CellValue::Empty) {
                    CellEdit::Clear
                } else {
                    CellEdit::SetValue(value.clone())
                };
                self.document
                    .apply_edit(teburu_core::DocumentEdit {
                        sheet: id.clone(),
                        addr,
                        edit,
                    })
                    .map_err(|err| HostError::EditBlocked(err.to_string()))?;
            }
        }
        Ok(())
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let edit = if formula.trim().is_empty() {
                    CellEdit::Clear
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    CellEdit::SetFormula(Formula::normal(text))
                };
                self.document
                    .apply_edit(teburu_core::DocumentEdit {
                        sheet: id.clone(),
                        addr,
                        edit,
                    })
                    .map_err(|err| HostError::EditBlocked(err.to_string()))?;
            }
        }
        Ok(())
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let _ = clear_formats;
        let (id, _) = self.sheet_id_and_name(sheet)?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                self.document
                    .apply_edit(teburu_core::DocumentEdit {
                        sheet: id.clone(),
                        addr,
                        edit: CellEdit::Clear,
                    })
                    .map_err(|err| HostError::EditBlocked(err.to_string()))?;
            }
        }
        Ok(())
    }

    fn names(&self) -> Vec<NameInfo> {
        self.document
            .workbook()
            .defined_names()
            .iter()
            .map(|name| NameInfo {
                name: name.name().to_string(),
                refers_to: name.refers_to().to_string(),
                scope_sheet: name.scope().sheet_id().and_then(|id| {
                    self.document
                        .workbook()
                        .sheet(id)
                        .map(|sheet| sheet.name().as_str().to_string())
                }),
                hidden: name.is_hidden(),
            })
            .collect()
    }

    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        let defined = DefinedName::new(name, DefinedNameScope::Workbook, refers_to)
            .map_err(|err| HostError::InvalidArgument(err.to_string()))?;
        let _ = defined;
        Err(HostError::Unsupported(
            "defined-name mutation requires a document API that is not exposed in this slice"
                .to_string(),
        ))
    }

    fn tables(&self) -> Vec<TableInfo> {
        self.document
            .workbook()
            .tables()
            .iter()
            .map(|table| TableInfo {
                name: table.name().to_string(),
                sheet: self
                    .document
                    .workbook()
                    .sheet(table.sheet())
                    .map(|sheet| sheet.name().as_str().to_string())
                    .unwrap_or_default(),
                range: table.reference(),
                has_header: table.has_header_row(),
                has_totals: table.has_totals_row(),
                columns: table
                    .columns()
                    .iter()
                    .enumerate()
                    .map(|(index, column)| TableColumnInfo {
                        name: column.name().to_string(),
                        index: index + 1,
                        calculated_formula: column
                            .calculated_column_formula()
                            .map(|formula| formula.raw_text().to_string()),
                        totals_function: column.totals_row_function().map(str::to_string),
                    })
                    .collect(),
            })
            .collect()
    }

    fn recalculate(&mut self) -> Result<u64, HostError> {
        Ok(self.document.revision().get())
    }

    fn revision(&self) -> u64 {
        self.document.revision().get()
    }

    fn enable_events(&self) -> bool {
        true
    }

    fn set_enable_events(&mut self, enabled: bool) {
        let _ = enabled;
    }

    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self
            .document
            .workbook()
            .sheet(&id)
            .and_then(|sheet| sheet.data().bounds())
            .map(|bounds| (bounds.top_left(), bounds.bottom_right())))
    }
}

// ---------------------------------------------------------------------------
// Object model errors and conversion helpers
// ---------------------------------------------------------------------------

/// Object-model dispatch error.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectError {
    /// Catchable VBA runtime error.
    Vba {
        /// VBA error number.
        number: i32,
        /// Description.
        description: String,
    },
    /// Typed unsupported-member diagnostic (never catchable).
    Unsupported {
        /// Stable diagnostic code.
        code: &'static str,
        /// Member/feature name.
        feature: String,
        /// Explanation.
        detail: String,
    },
    /// Sandbox denial (never catchable).
    Denied {
        /// Stable diagnostic code.
        code: &'static str,
        /// Construct.
        construct: String,
        /// Explanation.
        detail: String,
    },
}

impl ObjectError {
    fn unsupported(feature: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::Unsupported {
            code: "vba.object.unsupported_member",
            feature: feature.into(),
            detail: detail.into(),
        }
    }

    /// Converts to a runtime error.
    #[must_use]
    pub fn into_runtime(self) -> crate::interpreter::RuntimeError {
        match self {
            Self::Vba {
                number,
                description,
            } => crate::interpreter::RuntimeError::vba(number, description),
            Self::Unsupported {
                code,
                feature,
                detail,
            } => crate::interpreter::RuntimeError::Unsupported {
                code,
                feature,
                detail,
            },
            Self::Denied {
                code,
                construct,
                detail,
            } => crate::interpreter::RuntimeError::Denied {
                code,
                construct,
                detail,
            },
        }
    }
}

/// Maps an Excel error to the VBA `CVErr` number used by `Value::Error`.
#[must_use]
pub const fn excel_error_to_vba(error: ExcelError) -> i32 {
    match error {
        ExcelError::Div0 => 2007,
        ExcelError::Value => 2015,
        ExcelError::Ref => 2023,
        ExcelError::Name => 2029,
        ExcelError::Num => 2036,
        ExcelError::Na => 2042,
        ExcelError::GettingData => 2045,
        ExcelError::Null
        | ExcelError::Spill
        | ExcelError::Calc
        | ExcelError::Connect
        | ExcelError::Blocked
        | ExcelError::Field
        | ExcelError::Unknown
        | ExcelError::Busy
        | ExcelError::Python => 2015,
    }
}

/// Maps a VBA `CVErr` number to an Excel error literal.
#[must_use]
pub const fn vba_error_to_excel(number: i32) -> Option<ExcelError> {
    match number {
        2007 => Some(ExcelError::Div0),
        2015 => Some(ExcelError::Value),
        2023 => Some(ExcelError::Ref),
        2029 => Some(ExcelError::Name),
        2036 => Some(ExcelError::Num),
        2042 => Some(ExcelError::Na),
        2045 => Some(ExcelError::GettingData),
        _ => None,
    }
}

/// Converts a VBA value into a core cell value for writes.
///
/// # Errors
///
/// Returns a catchable VBA type-mismatch error for values that cannot be
/// represented in a cell (arrays, UDTs, non-Nothing objects, Null).
pub fn value_to_cell(value: &Value) -> Result<CellValue, ObjectError> {
    match value {
        Value::Empty | Value::Missing => Ok(CellValue::Empty),
        Value::Null => Err(ObjectError::Vba {
            number: error_number::INVALID_USE_OF_NULL,
            description: "Null cannot be written to a cell".to_string(),
        }),
        Value::Bool(flag) => Ok(CellValue::Bool(*flag)),
        Value::Byte(number) => Ok(CellValue::Number(f64::from(*number))),
        Value::Integer(number) => Ok(CellValue::Number(f64::from(*number))),
        Value::Long(number) => Ok(CellValue::Number(f64::from(*number))),
        Value::LongLong(number) | Value::LongPtr(number) => number_to_cell(*number as f64),
        Value::Single(number) => number_to_cell(f64::from(*number)),
        Value::Double(number) => number_to_cell(*number),
        Value::Currency(scaled) => number_to_cell(*scaled as f64 / 10_000.0),
        Value::Decimal(decimal) => number_to_cell(decimal.to_f64()),
        Value::Date(serial) => number_to_cell(*serial),
        Value::String(text) => Ok(CellValue::Text(text.clone())),
        Value::Error(number) => Ok(CellValue::Error(
            vba_error_to_excel(*number).unwrap_or(ExcelError::Value),
        )),
        Value::Object(None) => Ok(CellValue::Empty),
        Value::Object(Some(_)) | Value::Array(_) | Value::Udt(_) => Err(ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: "value cannot be converted to a cell value".to_string(),
        }),
    }
}

fn number_to_cell(number: f64) -> Result<CellValue, ObjectError> {
    if number.is_finite() {
        Ok(CellValue::Number(number))
    } else {
        Ok(CellValue::Error(ExcelError::Num))
    }
}

/// Converts a core cell value into a VBA value.
#[must_use]
pub fn cell_to_value(value: &CellValue) -> Value {
    match value {
        CellValue::Empty => Value::Empty,
        CellValue::Number(number) => Value::Double(*number),
        CellValue::Text(text) => Value::String(text.clone()),
        CellValue::Bool(flag) => Value::Bool(*flag),
        CellValue::Error(error) => Value::Error(excel_error_to_vba(*error)),
    }
}

/// Converts a core cell value into a string formula/display representation.
#[must_use]
pub fn cell_to_display_text(value: &CellValue) -> String {
    match value {
        CellValue::Empty => String::new(),
        CellValue::Number(number) => {
            if number.fract() == 0.0 && number.abs() < 1e15 {
                format!("{number:.0}")
            } else {
                format!("{number}")
            }
        }
        CellValue::Text(text) => text.clone(),
        CellValue::Bool(true) => "TRUE".to_string(),
        CellValue::Bool(false) => "FALSE".to_string(),
        CellValue::Error(error) => error.as_str().to_string(),
    }
}

/// Converts a VBA byte/numeric array into bytes (for Clipboard/XMLHTTP bodies).
///
/// # Errors
///
/// Returns a catchable type-mismatch error for non-array values or non-numeric
/// elements.
pub(crate) fn array_to_bytes(value: &Value) -> Result<Vec<u8>, ObjectError> {
    let cells = array_to_cells(value)?;
    let mut bytes = Vec::new();
    for row in cells {
        for cell in row {
            match cell {
                Value::Byte(byte) => bytes.push(byte),
                Value::Integer(number) => bytes.push((number & 0xFF) as u8),
                Value::Long(number) => bytes.push((number & 0xFF) as u8),
                other => {
                    let number = other.to_rounded_i64(0, 255).map_err(|_| ObjectError::Vba {
                        number: error_number::TYPE_MISMATCH,
                        description: "byte array element must be in 0..=255".to_string(),
                    })?;
                    bytes.push(number as u8);
                }
            }
        }
    }
    if bytes.len() > 1_048_576 {
        return Err(ObjectError::Vba {
            number: 7,
            description: "byte array exceeds 1 MiB".to_string(),
        });
    }
    Ok(bytes)
}

/// Converts a `Value::Array` (1- or 2-D) into a row-major cell matrix.
fn array_to_cells(value: &Value) -> Result<Vec<Vec<Value>>, ObjectError> {
    let Value::Array(array) = value else {
        return Err(ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: "expected an array".to_string(),
        });
    };
    let borrowed = array.borrow();
    if !borrowed.is_allocated() || borrowed.rank() == 0 || borrowed.rank() > 2 {
        return Err(ObjectError::Vba {
            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
            description: "array must be allocated with rank 1 or 2".to_string(),
        });
    }
    let rows = borrowed.upper_bound(1).unwrap_or(0) - borrowed.lower_bound(1).unwrap_or(0) + 1;
    let cols = if borrowed.rank() == 2 {
        borrowed.upper_bound(2).unwrap_or(0) - borrowed.lower_bound(2).unwrap_or(0) + 1
    } else {
        1
    };
    let row_lower = borrowed.lower_bound(1).unwrap_or(0);
    let col_lower = if borrowed.rank() == 2 {
        borrowed.lower_bound(2).unwrap_or(0)
    } else {
        0
    };
    let mut matrix = Vec::with_capacity(rows.max(0) as usize);
    for row in 0..rows {
        let mut cells = Vec::with_capacity(cols.max(0) as usize);
        for col in 0..cols {
            let indices = if borrowed.rank() == 2 {
                vec![row_lower + row, col_lower + col]
            } else {
                vec![row_lower + row]
            };
            cells.push(borrowed.get(&indices).map_err(|err| ObjectError::Vba {
                number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                description: err.to_string(),
            })?);
        }
        matrix.push(cells);
    }
    Ok(matrix)
}

/// Builds a 1-based 2-D VBA array from a value matrix.
fn cells_to_array(matrix: &[Vec<Value>]) -> Result<Value, ObjectError> {
    let rows = i32::try_from(matrix.len()).map_err(|_| ObjectError::Vba {
        number: error_number::OUT_OF_MEMORY,
        description: "array too large".to_string(),
    })?;
    let cols = matrix.first().map_or(0, Vec::len);
    let cols_i32 = i32::try_from(cols).map_err(|_| ObjectError::Vba {
        number: error_number::OUT_OF_MEMORY,
        description: "array too large".to_string(),
    })?;
    if rows == 0 || cols == 0 {
        return Err(ObjectError::Vba {
            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
            description: "empty range result".to_string(),
        });
    }
    let mut array = VbaArray::new(
        vec![
            ArrayDim {
                lower: 1,
                upper: rows,
            },
            ArrayDim {
                lower: 1,
                upper: cols_i32,
            },
        ],
        VbaType::Variant,
    )
    .map_err(|err| ObjectError::Vba {
        number: error_number::OUT_OF_MEMORY,
        description: err.to_string(),
    })?;
    for (row_index, row) in matrix.iter().enumerate() {
        for (col_index, value) in row.iter().enumerate() {
            array
                .set_raw(&[row_index as i32 + 1, col_index as i32 + 1], value.clone())
                .map_err(|err| ObjectError::Vba {
                    number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                    description: err.to_string(),
                })?;
        }
    }
    Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
        array,
    ))))
}

// ---------------------------------------------------------------------------
// Host objects and dispatch
// ---------------------------------------------------------------------------

/// Axis view for `Range.Rows` / `Range.Columns`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeAxis {
    /// The range itself.
    None,
    /// Rows of the range (`Range.Rows`).
    Rows,
    /// Columns of the range (`Range.Columns`).
    Columns,
}

/// Range object state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeObject {
    /// Worksheet name.
    pub sheet: String,
    /// Areas (`Range` with comma-separated areas or multiple areas).
    pub areas: Vec<RangeRef>,
    /// Axis view.
    pub axis: RangeAxis,
}

impl RangeObject {
    /// Creates a single-area range.
    #[must_use]
    pub fn new(sheet: impl Into<String>, range: RangeRef) -> Self {
        Self {
            sheet: sheet.into(),
            areas: vec![range],
            axis: RangeAxis::None,
        }
    }

    /// Primary (first) area.
    #[must_use]
    pub fn primary(&self) -> RangeRef {
        self.areas[0]
    }
}

/// Collection kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    /// `Application.Workbooks`.
    Workbooks,
    /// `Workbook.Worksheets`.
    Worksheets,
    /// `Workbook.Sheets` (all sheet kinds).
    Sheets,
    /// `Workbook.Names`.
    Names,
    /// `Worksheet.ListObjects`.
    ListObjects,
    /// `ListObject.ListColumns`.
    ListColumns,
    /// `ListObject.ListRows`.
    ListRows,
    /// `Range.Areas`.
    Areas,
}

/// Host object variants owned by [`ObjectModelState`].
#[derive(Debug, Clone, PartialEq)]
pub enum HostObject {
    /// `Application`.
    Application,
    /// Active/this workbook.
    Workbook,
    /// Collection.
    Collection {
        /// Collection kind.
        kind: CollectionKind,
        /// Optional sheet filter for `ListObjects`.
        sheet: Option<String>,
        /// Optional table name for `ListColumns`/`ListRows`.
        table: Option<String>,
        /// Optional areas for `Areas`.
        areas: Vec<RangeRef>,
        /// Sheet name for `Areas`.
        area_sheet: Option<String>,
    },
    /// `Worksheet`.
    Worksheet {
        /// Sheet name.
        name: String,
    },
    /// `Range`.
    Range(RangeObject),
    /// `Name` object.
    Name {
        /// Name text.
        name: String,
    },
    /// `ListObject`.
    ListObject {
        /// Table name.
        name: String,
    },
    /// `ListColumn`.
    ListColumn {
        /// Table name.
        table: String,
        /// 1-based column index.
        index: usize,
    },
    /// `ListRow`.
    ListRow {
        /// Table name.
        table: String,
        /// 1-based row index inside the data body.
        index: usize,
    },
    /// `WorksheetFunction`.
    WorksheetFunction,
    /// `Scripting.Dictionary`.
    Dictionary(DictionaryState),
    /// `Scripting.FileSystemObject`.
    FileSystemObject,
    /// `FileSystemObject` text stream handle.
    TextStream(TextStreamState),
    /// `ADODB.Stream`.
    AdoStream(AdoStreamState),
    /// `XMLHTTP` / `ServerXMLHTTP` / `WinHttpRequest` object.
    XmlHttp(XmlHttpState),
    /// `Clipboard` / `DataObject` host object.
    ClipboardObject,
    /// `UserForm` instance object.
    Form {
        /// Form name.
        name: String,
    },
    /// Host-provided external object capability (registered factory result).
    External {
        /// Registered ProgID.
        prog_id: String,
        /// Opaque host handle.
        handle: String,
        /// String properties exposed by the host.
        properties: BTreeMap<String, String>,
    },
}

/// Ordered key/value dictionary state (`Scripting.Dictionary`).
#[derive(Debug, Clone, PartialEq)]
pub struct DictionaryState {
    /// Your entries in insertion order: `(key, item)`.
    pub entries: Vec<(String, Value)>,
    /// Key comparison mode: `0` binary, `1` text (case-insensitive).
    pub compare_mode: i32,
    /// Maximum entries allowed.
    pub max_entries: usize,
}

impl Default for DictionaryState {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            compare_mode: 0,
            max_entries: 10_000,
        }
    }
}

impl DictionaryState {
    fn key_matches(&self, left: &str, right: &str) -> bool {
        if self.compare_mode == 1 {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|(existing, _)| self.key_matches(existing, key))
    }
}

/// `TextStream` state opened through `FileSystemObject` over the VFS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextStreamState {
    /// Virtual path.
    pub path: String,
    /// Buffered content.
    pub content: Vec<u8>,
    /// Read/write cursor.
    pub position: usize,
    /// Whether opened for reading (`ForReading = 1`) or writing (`2`/`8`).
    pub mode: i32,
    /// Whether modified content is flushed on close.
    pub dirty: bool,
    /// Whether the stream is closed.
    pub closed: bool,
}

/// `ADODB.Stream` state (blob-backed; optional VFS load/save).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoStreamState {
    /// Buffered bytes.
    pub data: Vec<u8>,
    /// Cursor position.
    pub position: usize,
    /// `Type`: 1 binary or 2 text.
    pub stream_type: i32,
    /// Charset name (only UTF-8/ASCII supported deterministically).
    pub charset: String,
    /// Whether open.
    pub open: bool,
}

impl Default for AdoStreamState {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            position: 0,
            stream_type: 1,
            charset: "utf-8".to_string(),
            open: true,
        }
    }
}

/// XMLHTTP/WinHttp host object state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlHttpState {
    /// Registered ProgID used to create the object.
    pub prog_id: String,
    /// HTTP method (default GET).
    pub method: String,
    /// Request URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Request body.
    pub body: Option<Vec<u8>>,
    /// Timeout override in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Last response status.
    pub status: u16,
    /// Last response status text.
    pub status_text: String,
    /// Last response headers.
    pub response_headers: BTreeMap<String, String>,
    /// Last response body.
    pub response_body: Vec<u8>,
}

impl XmlHttpState {
    /// Creates a new empty request object.
    #[must_use]
    pub fn new(prog_id: impl Into<String>) -> Self {
        Self {
            prog_id: prog_id.into(),
            method: "GET".to_string(),
            url: String::new(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            status: 0,
            status_text: String::new(),
            response_headers: BTreeMap::new(),
            response_body: Vec::new(),
        }
    }
}

/// Application-level mutable state.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationState {
    /// `EnableEvents` flag.
    pub enable_events: bool,
    /// `ScreenUpdating` flag (no rendering; stored for parity).
    pub screen_updating: bool,
    /// `DisplayAlerts` flag (no UI; stored for parity).
    pub display_alerts: bool,
    /// `Interactive` flag.
    pub interactive: bool,
    /// `StatusBar` text.
    pub status_bar: String,
    /// `Excel` version string reported by the deterministic host.
    pub version: String,
}

impl Default for ApplicationState {
    fn default() -> Self {
        Self {
            enable_events: true,
            screen_updating: true,
            display_alerts: true,
            interactive: true,
            status_bar: String::new(),
            version: "16.0".to_string(),
        }
    }
}

/// Form runtime state (loaded/visible/initialized/values).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormRuntimeState {
    /// Whether `Load`/first show initialized the form.
    pub initialized: bool,
    /// Whether currently shown.
    pub visible: bool,
    /// Last submitted values.
    pub values: BTreeMap<String, String>,
}

/// Object model runtime state owned by the interpreter.
pub struct ObjectModelState {
    enabled: bool,
    host: Box<dyn WorkbookHost>,
    app: ApplicationState,
    objects: Vec<HostObject>,
    forms: BTreeMap<String, FormDefinition>,
    form_state: BTreeMap<String, FormRuntimeState>,
    form_order: Vec<String>,
    creation_count: usize,
}

impl fmt::Debug for ObjectModelState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObjectModelState")
            .field("host", &self.host)
            .field("app", &self.app)
            .field("objects", &self.objects)
            .field("forms", &self.forms.keys().collect::<Vec<_>>())
            .field("form_state", &self.form_state)
            .finish()
    }
}

impl Clone for ObjectModelState {
    fn clone(&self) -> Self {
        Self {
            enabled: self.enabled,
            host: self.host.clone_box(),
            app: self.app.clone(),
            objects: self.objects.clone(),
            forms: self.forms.clone(),
            form_state: self.form_state.clone(),
            form_order: self.form_order.clone(),
            creation_count: self.creation_count,
        }
    }
}

impl Default for ObjectModelState {
    fn default() -> Self {
        Self::disabled()
    }
}

impl ObjectModelState {
    /// Creates object-model state over a workbook host.
    #[must_use]
    pub fn new(host: Box<dyn WorkbookHost>) -> Self {
        let enable_events = host.enable_events();
        Self {
            enabled: true,
            host,
            app: ApplicationState {
                enable_events,
                ..ApplicationState::default()
            },
            objects: Vec::new(),
            forms: BTreeMap::new(),
            form_state: BTreeMap::new(),
            form_order: Vec::new(),
            creation_count: 0,
        }
    }

    /// Creates an object-model state with the V2/V3 object model disabled
    /// (legacy placeholder behavior for host object names).
    #[must_use]
    pub fn disabled() -> Self {
        let host: Box<dyn WorkbookHost> = Box::new(MemoryWorkbook::default());
        let enable_events = host.enable_events();
        Self {
            enabled: false,
            host,
            app: ApplicationState {
                enable_events,
                ..ApplicationState::default()
            },
            objects: Vec::new(),
            forms: BTreeMap::new(),
            form_state: BTreeMap::new(),
            form_order: Vec::new(),
            creation_count: 0,
        }
    }

    /// Returns whether object-model host names are enabled.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Enables the object model with the deterministic in-memory workbook.
    pub fn enable_default(&mut self) {
        if !self.enabled {
            *self = Self::new(Box::new(MemoryWorkbook::default()));
        }
    }

    /// Returns the workbook host.
    #[must_use]
    pub fn host(&self) -> &dyn WorkbookHost {
        self.host.as_ref()
    }

    /// Returns mutable workbook host.
    pub fn host_mut(&mut self) -> &mut dyn WorkbookHost {
        self.host.as_mut()
    }

    /// Replaces the workbook host.
    pub fn set_host(&mut self, host: Box<dyn WorkbookHost>) {
        self.enabled = true;
        self.app.enable_events = host.enable_events();
        self.host = host;
    }

    /// Returns application state.
    #[must_use]
    pub const fn application_state(&self) -> &ApplicationState {
        &self.app
    }

    /// Returns whether events are enabled (`Application.EnableEvents`).
    #[must_use]
    pub fn events_enabled(&self) -> bool {
        self.app.enable_events
    }

    /// Sets events enabled in both application state and bridge.
    pub fn set_events_enabled(&mut self, enabled: bool) {
        self.app.enable_events = enabled;
        self.host.set_enable_events(enabled);
    }

    /// Installs parsed form definitions.
    pub fn set_forms(&mut self, forms: Vec<FormDefinition>) {
        self.forms.clear();
        self.form_state.clear();
        self.form_order.clear();
        for definition in forms {
            let key = definition.name.to_ascii_lowercase();
            if !self.forms.contains_key(&key) {
                self.form_order.push(key.clone());
            }
            self.forms.insert(key, definition);
        }
        self.form_order.sort();
    }

    /// Returns form definitions in deterministic order.
    #[must_use]
    pub fn forms(&self) -> Vec<&FormDefinition> {
        self.form_order
            .iter()
            .filter_map(|key| self.forms.get(key))
            .collect()
    }

    /// Returns a form definition by name (ASCII case-insensitive).
    #[must_use]
    pub fn form(&self, name: &str) -> Option<&FormDefinition> {
        self.forms.get(&name.to_ascii_lowercase())
    }

    /// Returns a clone of the form spec.
    #[must_use]
    pub fn form_spec(&self, name: &str) -> Option<FormSpec> {
        self.form(name).map(|definition| definition.spec.clone())
    }

    /// Returns runtime state for a form.
    #[must_use]
    pub fn form_state(&self, name: &str) -> Option<&FormRuntimeState> {
        self.form_state.get(&name.to_ascii_lowercase())
    }

    /// Returns mutable runtime state for a form, creating it if needed.
    pub fn form_state_mut(&mut self, name: &str) -> &mut FormRuntimeState {
        self.form_state
            .entry(name.to_ascii_lowercase())
            .or_default()
    }

    /// Validates and applies a form submission, returning normalized values
    /// and changed field names.
    ///
    /// # Errors
    ///
    /// Returns `(code, message)` for unknown forms or invalid responses.
    #[allow(clippy::type_complexity)]
    pub fn apply_form_response(
        &mut self,
        name: &str,
        response: &crate::capability::FormResponse,
    ) -> Result<(BTreeMap<String, String>, Vec<String>), (&'static str, String)> {
        let Some(definition) = self.forms.get(&name.to_ascii_lowercase()) else {
            return Err((
                "vba.forms.unknown_form",
                format!("form '{name}' is not defined"),
            ));
        };
        let validated = validate_form_response(&definition.spec, response)?;
        let state = self
            .form_state
            .entry(name.to_ascii_lowercase())
            .or_default();
        state.visible = false;
        if response.cancelled {
            // Cancelling preserves values set by Initialize/handlers.
            return Ok((state.values.clone(), Vec::new()));
        }
        state.values = validated.values.clone();
        Ok((validated.values, validated.changed_fields))
    }

    /// Allocates a new host-object slot.
    pub fn alloc(&mut self, object: HostObject) -> usize {
        let index = self.objects.len();
        self.objects.push(object);
        index
    }

    /// Bumps the host-object creation counter (limits enforced in interpreter).
    pub fn count_creation(&mut self) -> usize {
        self.creation_count += 1;
        self.creation_count
    }

    /// Returns a host object by slot.
    #[must_use]
    pub fn object(&self, index: usize) -> Option<&HostObject> {
        self.objects.get(index)
    }

    /// Returns a mutable host object by slot.
    pub fn object_mut(&mut self, index: usize) -> Option<&mut HostObject> {
        self.objects.get_mut(index)
    }

    /// Allocates a range object for a sheet/range.
    pub fn alloc_range(&mut self, sheet: &str, range: RangeRef) -> ObjectRef {
        let index = self.alloc(HostObject::Range(RangeObject::new(sheet, range)));
        ObjectRef::HostObject(index)
    }

    /// Allocates a worksheet object.
    pub fn alloc_worksheet(&mut self, sheet: &str) -> ObjectRef {
        let index = self.alloc(HostObject::Worksheet {
            name: sheet.to_string(),
        });
        ObjectRef::HostObject(index)
    }

    /// Allocates a collection object.
    pub fn alloc_collection(&mut self, kind: CollectionKind) -> ObjectRef {
        let index = self.alloc(HostObject::Collection {
            kind,
            sheet: None,
            table: None,
            areas: Vec::new(),
            area_sheet: None,
        });
        ObjectRef::HostObject(index)
    }

    /// Resolves the active sheet name, falling back to the first sheet.
    #[must_use]
    pub fn active_sheet_name(&self) -> String {
        let active = self.host.active_sheet();
        if !active.is_empty() && self.host.sheet_names().iter().any(|name| name == &active) {
            active
        } else {
            self.host
                .sheet_names()
                .into_iter()
                .next()
                .unwrap_or_else(|| "Sheet1".to_string())
        }
    }

    /// Resolves a sheet name (case-insensitive) or returns `None`.
    #[must_use]
    pub fn resolve_sheet(&self, name: &str) -> Option<String> {
        self.host
            .sheet_names()
            .into_iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(name))
    }
}

// ---------------------------------------------------------------------------
// Argument helper
// ---------------------------------------------------------------------------

/// One call argument supplied to host-object dispatch.
#[derive(Debug, Clone, PartialEq)]
pub struct CallArg {
    /// Optional named-argument identifier.
    pub name: Option<String>,
    /// Argument value (`None` = omitted).
    pub value: Option<Value>,
}

impl CallArg {
    /// Positional argument.
    #[must_use]
    pub fn positional(value: Value) -> Self {
        Self {
            name: None,
            value: Some(value),
        }
    }

    /// Omitted argument.
    #[must_use]
    pub fn omitted() -> Self {
        Self {
            name: None,
            value: None,
        }
    }

    /// Named argument.
    #[must_use]
    pub fn named(name: impl Into<String>, value: Option<Value>) -> Self {
        Self {
            name: Some(name.into()),
            value,
        }
    }

    /// Returns the value if present.
    #[must_use]
    pub fn present(&self) -> Option<&Value> {
        self.value.as_ref()
    }
}

/// Binds positional/named/omitted arguments to a method parameter list.
///
/// # Errors
///
/// Returns a VBA error for unknown names, duplicate bindings, too many
/// arguments, or a missing required argument.
pub fn bind_args(
    method: &str,
    params: &[&str],
    required: usize,
    args: &[CallArg],
) -> Result<Vec<Option<Value>>, ObjectError> {
    let mut bound: Vec<Option<Value>> = vec![None; params.len()];
    let mut seen = vec![false; params.len()];
    let mut next_positional = 0usize;
    for arg in args {
        if let Some(name) = &arg.name {
            let Some(index) = params
                .iter()
                .position(|param| param.eq_ignore_ascii_case(name))
            else {
                return Err(ObjectError::Vba {
                    number: error_number::NAMED_ARGUMENT_NOT_FOUND,
                    description: format!("{method} has no named argument '{name}'"),
                });
            };
            if seen[index] {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: format!("argument '{name}' supplied more than once"),
                });
            }
            seen[index] = true;
            bound[index] = arg.value.clone();
        } else {
            while next_positional < params.len() && seen[next_positional] {
                next_positional += 1;
            }
            if arg.value.is_none() && next_positional >= params.len() {
                break;
            }
            if next_positional >= params.len() {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: format!("{method} accepts at most {} arguments", params.len()),
                });
            }
            seen[next_positional] = true;
            bound[next_positional] = arg.value.clone();
            next_positional += 1;
        }
    }
    if args.is_empty() {
        if required > 0 {
            return Err(ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: format!("{method} requires {required} argument(s)"),
            });
        }
        return Ok(bound);
    }
    for index in 0..required {
        if bound[index].is_none() && !seen[index] {
            return Err(ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: format!("{method} requires argument '{}'", params[index]),
            });
        }
    }
    Ok(bound)
}

/// Parses an A1 range string, supporting sheet prefixes and multiple areas.
///
/// # Errors
///
/// Returns a catchable VBA error for invalid references or unsupported
/// external-workbook references.
pub fn parse_range_reference(
    default_sheet: &str,
    text: &str,
) -> Result<Vec<(String, RangeRef)>, ObjectError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ObjectError::Vba {
            number: 1004,
            description: "Range reference cannot be empty".to_string(),
        });
    }
    if trimmed.contains('[') || trimmed.contains(']') {
        return Err(ObjectError::unsupported(
            "Range",
            "external workbook references are not supported by the object bridge",
        ));
    }
    let mut result = Vec::new();
    for area in trimmed.split(',') {
        let area = area.trim();
        if area.is_empty() {
            return Err(ObjectError::Vba {
                number: 1004,
                description: "invalid empty range area".to_string(),
            });
        }
        let (sheet, reference) = split_sheet_qualified(default_sheet, area)?;
        let range = parse_a1_area(&reference).map_err(|detail| ObjectError::Vba {
            number: 1004,
            description: format!("invalid Range reference '{area}': {detail}"),
        })?;
        result.push((sheet, range));
    }
    Ok(result)
}

fn split_sheet_qualified(default_sheet: &str, area: &str) -> Result<(String, String), ObjectError> {
    let Some(bang_index) = area.rfind('!') else {
        return Ok((default_sheet.to_string(), area.to_string()));
    };
    let sheet_part = &area[..bang_index];
    let reference = &area[bang_index + 1..];
    let sheet = if let Some(inner) = sheet_part.strip_prefix('\'') {
        let Some(stripped) = inner.strip_suffix('\'') else {
            return Err(ObjectError::Vba {
                number: 1004,
                description: "unterminated quoted sheet name in reference".to_string(),
            });
        };
        stripped.replace("''", "'")
    } else {
        if sheet_part.contains(':') {
            return Err(ObjectError::unsupported(
                "Range",
                "3-D sheet references are not supported by the V2 bridge",
            ));
        }
        sheet_part.to_string()
    };
    if reference.trim().is_empty() {
        return Err(ObjectError::Vba {
            number: 1004,
            description: "missing cell reference after sheet qualifier".to_string(),
        });
    }
    Ok((sheet, reference.to_string()))
}

fn parse_a1_area(reference: &str) -> Result<RangeRef, String> {
    let (start, end) = match reference.split_once(':') {
        Some((start, end)) => (start.trim(), Some(end.trim())),
        None => (reference.trim(), None),
    };
    let parse_cell = |text: &str| -> Result<(u32, u32, bool, bool), String> {
        let mut col_abs = false;
        let mut row_abs = false;
        let mut rest = text;
        if let Some(stripped) = rest.strip_prefix('$') {
            col_abs = true;
            rest = stripped;
        }
        let col_end = rest
            .bytes()
            .position(|byte| !byte.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let col_text = &rest[..col_end];
        let mut row_text = &rest[col_end..];
        if let Some(stripped) = row_text.strip_prefix('$') {
            row_abs = true;
            row_text = stripped;
        }
        if col_text.is_empty() || row_text.is_empty() {
            return Err(format!("malformed cell reference '{text}'"));
        }
        let col = teburu_core::column_from_letters(col_text).map_err(|err| err.to_string())?;
        let row: u32 = row_text
            .parse()
            .map_err(|_| format!("invalid row in '{text}'"))?;
        if row == 0 || row > teburu_core::MAX_ROWS || col > teburu_core::MAX_COLS {
            return Err(format!("cell reference '{text}' is out of bounds"));
        }
        Ok((row, col, col_abs, row_abs))
    };
    // Whole columns (`A:C` / `$A:$C`).
    let looks_whole_columns = start
        .trim_start_matches('$')
        .bytes()
        .all(|byte| byte.is_ascii_alphabetic())
        && end.is_none_or(|end| {
            end.trim_start_matches('$')
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic())
        });
    if looks_whole_columns {
        let parse_col = |text: &str| -> Result<(u32, bool), String> {
            let (abs, rest) = match text.strip_prefix('$') {
                Some(rest) => (true, rest),
                None => (false, text),
            };
            let col = teburu_core::column_from_letters(rest).map_err(|err| err.to_string())?;
            Ok((col, abs))
        };
        let (start_col, start_abs) = parse_col(start)?;
        let (end_col, end_abs) = match end {
            Some(end) => parse_col(end)?,
            None => (start_col, start_abs),
        };
        let (c1, a1, c2, a2) = if start_col <= end_col {
            (start_col, start_abs, end_col, end_abs)
        } else {
            (end_col, end_abs, start_col, start_abs)
        };
        let start_ref = teburu_core::ColumnRef::with_absolute(c1, a1).map_err(|e| e.to_string())?;
        let end_ref = teburu_core::ColumnRef::with_absolute(c2, a2).map_err(|e| e.to_string())?;
        return RangeRef::whole_columns(start_ref, end_ref).map_err(|err| err.to_string());
    }
    // Whole rows (`1:3`).
    let looks_whole_rows = start
        .trim_start_matches('$')
        .bytes()
        .all(|b| b.is_ascii_digit())
        && end.is_some_and(|end| {
            !end.is_empty()
                && end
                    .trim_start_matches('$')
                    .bytes()
                    .all(|b| b.is_ascii_digit())
        });
    if looks_whole_rows {
        let parse_row = |text: &str| -> Result<(u32, bool), String> {
            let (abs, rest) = match text.strip_prefix('$') {
                Some(rest) => (true, rest),
                None => (false, text),
            };
            let row: u32 = rest.parse().map_err(|_| format!("invalid row '{text}'"))?;
            if row == 0 || row > teburu_core::MAX_ROWS {
                return Err(format!("row {row} is out of bounds"));
            }
            Ok((row, abs))
        };
        let (start_row, start_abs) = parse_row(start)?;
        let (end_row, end_abs) = match end {
            Some(end) => parse_row(end)?,
            None => (start_row, start_abs),
        };
        let (r1, a1, r2, a2) = if start_row <= end_row {
            (start_row, start_abs, end_row, end_abs)
        } else {
            (end_row, end_abs, start_row, start_abs)
        };
        let start_ref = teburu_core::RowRef::with_absolute(r1, a1).map_err(|e| e.to_string())?;
        let end_ref = teburu_core::RowRef::with_absolute(r2, a2).map_err(|e| e.to_string())?;
        return RangeRef::whole_rows(start_ref, end_ref).map_err(|err| err.to_string());
    }
    let (start_row, start_col, start_col_abs, start_row_abs) = parse_cell(start)?;
    let (end_row, end_col, end_col_abs, end_row_abs) = match end {
        Some(end) => parse_cell(end)?,
        None => (start_row, start_col, start_col_abs, start_row_abs),
    };
    let (r1, c1, c1_abs, r1_abs, r2, c2, c2_abs, r2_abs) =
        if (start_row, start_col) <= (end_row, end_col) {
            (
                start_row,
                start_col,
                start_col_abs,
                start_row_abs,
                end_row,
                end_col,
                end_col_abs,
                end_row_abs,
            )
        } else {
            (
                end_row,
                end_col,
                end_col_abs,
                end_row_abs,
                start_row,
                start_col,
                start_col_abs,
                start_row_abs,
            )
        };
    let start_addr = CellAddr::new(r1, c1).map_err(|e| e.to_string())?;
    let end_addr = CellAddr::new(r2, c2).map_err(|e| e.to_string())?;
    let start_cell = teburu_core::CellRef::with_absolute(start_addr, c1_abs, r1_abs);
    let end_cell = teburu_core::CellRef::with_absolute(end_addr, c2_abs, r2_abs);
    RangeRef::cells(start_cell, end_cell).map_err(|err| err.to_string())
}

/// Converts a `Value` to a string using VBA string coercion rules.
fn value_to_string(value: &Value) -> Result<String, ObjectError> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Empty => Ok(String::new()),
        other => other.to_vba_string().map_err(|err| ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: err.to_string(),
        }),
    }
}

fn value_to_i64(value: &Value) -> Result<i64, ObjectError> {
    value
        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
        .map_err(|err| ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: err.to_string(),
        })
}

fn value_truthy(value: &Value) -> Result<bool, ObjectError> {
    value.to_bool().map_err(|err| ObjectError::Vba {
        number: error_number::TYPE_MISMATCH,
        description: err.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Dispatch functions
// ---------------------------------------------------------------------------

/// Reads a property member (`obj.Name`).
#[allow(clippy::too_many_lines)]
pub fn get_member(
    state: &mut ObjectModelState,
    object: &HostObject,
    name: &str,
) -> Result<Value, ObjectError> {
    let lower = name.to_ascii_lowercase();
    match object {
        HostObject::Application => get_application_member(state, &lower),
        HostObject::Workbook => get_workbook_member(state, &lower),
        HostObject::Worksheet { name: sheet } => get_worksheet_member(state, sheet, &lower),
        HostObject::Range(range) => get_range_member(state, range, &lower),
        HostObject::Collection { kind, .. } => get_collection_member(state, object, kind, &lower),
        HostObject::Name { name: name_text } => get_name_member(state, name_text, &lower),
        HostObject::ListObject { name: table } => get_list_object_member(state, table, &lower),
        HostObject::ListColumn { table, index } => {
            get_list_column_member(state, table, *index, &lower)
        }
        HostObject::ListRow { table, index } => get_list_row_member(state, table, *index, &lower),
        HostObject::WorksheetFunction => Err(ObjectError::unsupported(
            "WorksheetFunction",
            "WorksheetFunction is called as a method, not read as a property",
        )),
        HostObject::Dictionary(dictionary) => {
            if lower == "count" {
                return Ok(Value::Long(dictionary.entries.len() as i32));
            }
            if lower == "comparemode" {
                return Ok(Value::Long(dictionary.compare_mode));
            }
            if lower == "keys" {
                return Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                    VbaArray::from_elements(
                        dictionary
                            .entries
                            .iter()
                            .map(|(key, _)| Value::String(key.clone()))
                            .collect(),
                        VbaType::Variant,
                    ),
                ))));
            }
            if lower == "items" {
                return Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                    VbaArray::from_elements(
                        dictionary
                            .entries
                            .iter()
                            .map(|(_, value)| value.clone())
                            .collect(),
                        VbaType::Variant,
                    ),
                ))));
            }
            if let Some(index) = dictionary.position(name) {
                return Ok(dictionary.entries[index].1.clone());
            }
            Err(ObjectError::Vba {
                number: 5,
                description: format!("Dictionary key '{name}' not found"),
            })
        }
        HostObject::FileSystemObject => Err(ObjectError::unsupported(
            "FileSystemObject",
            "FileSystemObject members are called as methods",
        )),
        HostObject::TextStream(stream) => get_text_stream_member(stream, &lower),
        HostObject::AdoStream(stream) => get_ado_stream_member(stream, &lower),
        HostObject::XmlHttp(http) => get_xmlhttp_member(http, &lower),
        HostObject::ClipboardObject => Err(ObjectError::unsupported(
            "Clipboard",
            "Clipboard members are called as methods",
        )),
        HostObject::Form { name: form } => get_form_member(state, form, name, &lower),
        HostObject::External {
            prog_id,
            handle,
            properties,
        } => {
            let _ = (state, handle);
            if lower == "progid" {
                return Ok(Value::String(prog_id.clone()));
            }
            if lower == "handle" {
                return Ok(Value::String(handle.clone()));
            }
            properties
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| Value::String(value.clone()))
                .ok_or_else(|| {
                    ObjectError::unsupported(
                        format!("{prog_id}.{name}"),
                        "external host object has no such property",
                    )
                })
        }
    }
}

/// Sets a property member (`obj.Name = value`, `Set obj.Name = value`).
#[allow(clippy::too_many_lines)]
pub fn set_member(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    name: &str,
    value: Value,
) -> Result<(), ObjectError> {
    let lower = name.to_ascii_lowercase();
    match object {
        HostObject::Application => match lower.as_str() {
            "enableevents" => {
                let flag = value_truthy(&value)?;
                state.set_events_enabled(flag);
                Ok(())
            }
            "screenupdating" => {
                state.app.screen_updating = value_truthy(&value)?;
                Ok(())
            }
            "displayalerts" => {
                state.app.display_alerts = value_truthy(&value)?;
                Ok(())
            }
            "interactive" => {
                state.app.interactive = value_truthy(&value)?;
                Ok(())
            }
            "statusbar" => {
                state.app.status_bar = value_to_string(&value)?;
                Ok(())
            }
            "calculation" => {
                let mode = match value {
                    Value::String(text) => text.to_ascii_lowercase(),
                    other => match value_to_i64(&other)? {
                        -4105 | 0 => "automatic".to_string(),
                        -4135 | 1 => "manual".to_string(),
                        2 => "automatic_except_tables".to_string(),
                        _ => {
                            return Err(ObjectError::Vba {
                                number: 5,
                                description: "invalid Calculation mode".to_string(),
                            });
                        }
                    },
                };
                state
                    .host
                    .set_calculation_mode(&mode)
                    .map_err(host_error_vba)
            }
            _ => Err(ObjectError::unsupported(
                format!("Application.{name}"),
                "property is read-only or unsupported by the deterministic host",
            )),
        },
        HostObject::Workbook => Err(ObjectError::unsupported(
            format!("Workbook.{name}"),
            "workbook properties are read-only in this bridge",
        )),
        HostObject::Worksheet { name: sheet } => match lower.as_str() {
            "name" => {
                let new_name = value_to_string(&value)?;
                if new_name.trim().is_empty() {
                    return Err(ObjectError::Vba {
                        number: 1004,
                        description: "worksheet name cannot be empty".to_string(),
                    });
                }
                Err(ObjectError::unsupported(
                    "Worksheet.Name",
                    format!(
                        "renaming worksheet '{sheet}' is a structural edit unsupported until F3"
                    ),
                ))
            }
            "visible" => {
                let _ = value;
                Err(ObjectError::unsupported(
                    "Worksheet.Visible",
                    "worksheet visibility mutation requires a host document adapter",
                ))
            }
            _ => Err(ObjectError::unsupported(
                format!("Worksheet.{name}"),
                "worksheet property is read-only or unsupported",
            )),
        },
        HostObject::Range(range) => set_range_member(state, range, &lower, value),
        HostObject::Name { name: name_text } => match lower.as_str() {
            "refers_to" | "refersto" => {
                let refers_to = value_to_string(&value)?;
                let current = state
                    .host
                    .names()
                    .into_iter()
                    .find(|candidate| candidate.name.eq_ignore_ascii_case(name_text))
                    .ok_or_else(|| ObjectError::Vba {
                        number: 1004,
                        description: format!("defined name '{name_text}' not found"),
                    })?;
                let _ = state.host.delete_name(name_text);
                let _ = current;
                state
                    .host
                    .define_name(name_text, &refers_to)
                    .map_err(host_error_vba)
            }
            _ => Err(ObjectError::unsupported(
                format!("Name.{name}"),
                "name property is read-only or unsupported",
            )),
        },
        HostObject::ListObject { name: table } => match lower.as_str() {
            "name" => {
                let _ = value;
                Err(ObjectError::unsupported(
                    "ListObject.Name",
                    format!("renaming table '{table}' is not supported by this bridge"),
                ))
            }
            _ => Err(ObjectError::unsupported(
                format!("ListObject.{name}"),
                "table property is read-only or unsupported",
            )),
        },
        HostObject::Dictionary(dictionary) => {
            if lower == "comparemode" {
                let mode = value_to_i64(&value)?;
                if mode != 0 && mode != 1 {
                    return Err(ObjectError::Vba {
                        number: 5,
                        description: "Dictionary.CompareMode must be 0 (binary) or 1 (text)"
                            .to_string(),
                    });
                }
                dictionary.compare_mode = mode as i32;
                return Ok(());
            }
            let key = name.to_string();
            if let Some(index) = dictionary.position(&key) {
                dictionary.entries[index].1 = value;
            } else {
                if dictionary.entries.len() >= dictionary.max_entries {
                    return Err(ObjectError::Vba {
                        number: 7,
                        description: format!(
                            "Dictionary entry limit {} exceeded",
                            dictionary.max_entries
                        ),
                    });
                }
                dictionary.entries.push((key, value));
            }
            Ok(())
        }
        HostObject::AdoStream(stream) => set_ado_stream_member(stream, &lower, value),
        HostObject::XmlHttp(http) => set_xmlhttp_member(http, &lower, value),
        HostObject::TextStream(stream) => set_text_stream_member(stream, &lower, value),
        HostObject::Form { name: form } => {
            let form = form.clone();
            let control = name.to_string();
            set_form_member(state, &form, &control, &value)
        }
        HostObject::External {
            prog_id,
            properties,
            ..
        } => {
            let _ = prog_id;
            let text = value_to_string(&value)?;
            if let Some((_, slot)) = properties
                .iter_mut()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                *slot = text;
            } else {
                properties.insert(name.to_string(), text);
            }
            Ok(())
        }
        HostObject::FileSystemObject
        | HostObject::ClipboardObject
        | HostObject::WorksheetFunction => Err(ObjectError::unsupported(
            "object",
            "property assignment is not supported on this host object",
        )),
        HostObject::Collection { .. }
        | HostObject::ListColumn { .. }
        | HostObject::ListRow { .. } => Err(ObjectError::unsupported(
            "object",
            "property is read-only or unsupported",
        )),
    }
}

fn get_application_member(state: &mut ObjectModelState, lower: &str) -> Result<Value, ObjectError> {
    match lower {
        "enableevents" => Ok(Value::Bool(state.app.enable_events)),
        "screenupdating" => Ok(Value::Bool(state.app.screen_updating)),
        "displayalerts" => Ok(Value::Bool(state.app.display_alerts)),
        "interactive" => Ok(Value::Bool(state.app.interactive)),
        "statusbar" => Ok(Value::String(state.app.status_bar.clone())),
        "version" | "build" => Ok(Value::String(state.app.version.clone())),
        "calculation" => {
            let mode = state.host.calculation_mode();
            let code = match mode.as_str() {
                "manual" => -4135,
                "automatic_except_tables" => 2,
                _ => -4105,
            };
            Ok(Value::Long(code))
        }
        "activeworkbook" | "thisworkbook" => {
            let index = state.alloc(HostObject::Workbook);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "activesheet" => {
            let sheet = state.active_sheet_name();
            let object = state.alloc_worksheet(&sheet);
            Ok(Value::Object(Some(object)))
        }
        "sheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Sheets),
        ))),
        "worksheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Worksheets),
        ))),
        "workbooks" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Workbooks),
        ))),
        "names" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Names),
        ))),
        "worksheetfunction" => {
            let index = state.alloc(HostObject::WorksheetFunction);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "path" => Ok(Value::String(String::new())),
        "name" => Ok(Value::String("Microsoft Excel".to_string())),
        "operatingsystem" | "osversion" => Ok(Value::String("Teburu Sandbox".to_string())),
        "caption" => Ok(Value::String("Teburu".to_string())),
        "usercontrol" | "visible" | "windowstate" => Err(ObjectError::unsupported(
            format!("Application.{lower}"),
            "window/UI state is not modelled in the headless sandbox",
        )),
        _ => Err(ObjectError::unsupported(
            format!("Application.{lower}"),
            "Application member is not supported by the V2 bridge",
        )),
    }
}

fn get_workbook_member(state: &mut ObjectModelState, lower: &str) -> Result<Value, ObjectError> {
    match lower {
        "name" | "fullname" => Ok(Value::String(state.host.workbook_name())),
        "path" => Ok(Value::String(String::new())),
        "sheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Sheets),
        ))),
        "worksheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Worksheets),
        ))),
        "activesheet" => {
            let sheet = state.active_sheet_name();
            let object = state.alloc_worksheet(&sheet);
            Ok(Value::Object(Some(object)))
        }
        "names" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Names),
        ))),
        "readonly" | "saved" => Ok(Value::Bool(true)),
        "revision" => Ok(Value::Double(state.host.revision() as f64)),
        "protected" | "hasvbproject" => Ok(Value::Bool(false)),
        _ => Err(ObjectError::unsupported(
            format!("Workbook.{lower}"),
            "Workbook member is not supported by the V2 bridge",
        )),
    }
}

fn get_worksheet_member(
    state: &mut ObjectModelState,
    sheet: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let resolved = state
        .resolve_sheet(sheet)
        .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet.to_string())))?;
    match lower {
        "name" | "codename" => Ok(Value::String(resolved)),
        "index" => {
            let position = state
                .host
                .sheet_names()
                .iter()
                .position(|name| name == &resolved)
                .map_or(1, |index| index + 1);
            Ok(Value::Long(position as i32))
        }
        "visible" => {
            let visibility = state
                .host
                .sheet_visibility(&resolved)
                .map_err(host_error_vba)?;
            let code = match visibility.as_str() {
                "visible" => -1,
                "hidden" => 0,
                _ => 2,
            };
            Ok(Value::Long(code))
        }
        "parent" | "application" => {
            let index = state.alloc(if lower == "application" {
                HostObject::Application
            } else {
                HostObject::Workbook
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            let full = RangeRef::from_addrs(
                CellAddr::new(1, 1)
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?,
                CellAddr::new(teburu_core::MAX_ROWS, teburu_core::MAX_COLS)
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?,
            )
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&resolved, full))))
        }
        "rows" | "columns" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::Areas,
                sheet: Some(resolved.clone()),
                table: None,
                areas: Vec::new(),
                area_sheet: Some(if lower == "rows" {
                    "rows".to_string()
                } else {
                    "columns".to_string()
                }),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "listobjects" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::ListObjects,
                sheet: Some(resolved),
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "usedrange" => {
            let range = state
                .host
                .used_bounds(&resolved)
                .map_err(host_error_vba)?
                .and_then(|(top_left, bottom_right)| {
                    RangeRef::from_addrs(top_left, bottom_right).ok()
                })
                .unwrap_or(
                    RangeRef::from_addrs(
                        CellAddr::new(1, 1).expect("valid A1"),
                        CellAddr::new(1, 1).expect("valid A1"),
                    )
                    .expect("valid range"),
                );
            Ok(Value::Object(Some(state.alloc_range(&resolved, range))))
        }
        "names" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Names),
        ))),
        _ => Err(ObjectError::unsupported(
            format!("Worksheet.{lower}"),
            "Worksheet member is not supported by the V2 bridge",
        )),
    }
}

fn get_collection_member(
    state: &mut ObjectModelState,
    _object: &HostObject,
    kind: &CollectionKind,
    lower: &str,
) -> Result<Value, ObjectError> {
    match (kind, lower) {
        (_, "count") => Ok(Value::Long(collection_len(state, _object)? as i32)),
        (CollectionKind::Workbooks, "parent" | "application") => {
            let index = state.alloc(HostObject::Application);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Collection.{lower}"),
            "collection member is not supported",
        )),
    }
}

fn collection_len(state: &ObjectModelState, object: &HostObject) -> Result<usize, ObjectError> {
    let HostObject::Collection {
        kind,
        sheet,
        table,
        areas,
        area_sheet,
    } = object
    else {
        return Err(ObjectError::Vba {
            number: error_number::OBJECT_REQUIRED,
            description: "not a collection".to_string(),
        });
    };
    Ok(match kind {
        CollectionKind::Workbooks => 1,
        CollectionKind::Worksheets | CollectionKind::Sheets => state.host.sheet_names().len(),
        CollectionKind::Names => state.host.names().len(),
        CollectionKind::ListObjects => {
            let filter = sheet.as_deref();
            state
                .host
                .tables()
                .into_iter()
                .filter(|table| filter.is_none_or(|sheet| table.sheet.eq_ignore_ascii_case(sheet)))
                .count()
        }
        CollectionKind::ListColumns => {
            let name = table.as_deref().unwrap_or("");
            state
                .host
                .tables()
                .into_iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
                .map_or(0, |table| table.columns.len())
        }
        CollectionKind::ListRows => {
            let name = table.as_deref().unwrap_or("");
            let Some(table) = state
                .host
                .tables()
                .into_iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
            else {
                return Ok(0);
            };
            let total_rows = table.range.row_count() as usize;
            let header = usize::from(table.has_header);
            let totals = usize::from(table.has_totals);
            total_rows.saturating_sub(header + totals)
        }
        CollectionKind::Areas => {
            let _ = area_sheet;
            areas.len()
        }
    })
}

fn get_name_member(
    state: &ObjectModelState,
    name_text: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let info = state
        .host
        .names()
        .into_iter()
        .find(|candidate| {
            candidate.name.eq_ignore_ascii_case(name_text) && candidate.scope_sheet.is_none()
        })
        .ok_or_else(|| ObjectError::Vba {
            number: 1004,
            description: format!("defined name '{name_text}' not found"),
        })?;
    match lower {
        "name" => Ok(Value::String(info.name)),
        "refersto" | "value" => Ok(Value::String(format!(
            "={}",
            info.refers_to.trim_start_matches('=')
        ))),
        "visible" => Ok(Value::Bool(!info.hidden)),
        "worksheetindex" => Ok(Value::Long(1)),
        _ => Err(ObjectError::unsupported(
            format!("Name.{lower}"),
            "Name member is not supported",
        )),
    }
}

fn find_table(state: &ObjectModelState, name: &str) -> Result<TableInfo, ObjectError> {
    state
        .host
        .tables()
        .into_iter()
        .find(|table| table.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| ObjectError::Vba {
            number: 9,
            description: format!("table '{name}' not found"),
        })
}

fn get_list_object_member(
    state: &mut ObjectModelState,
    table_name: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let table = find_table(state, table_name)?;
    match lower {
        "name" => Ok(Value::String(table.name)),
        "range" => Ok(Value::Object(Some(
            state.alloc_range(&table.sheet, table.range),
        ))),
        "headerrowrange" => {
            let header_rows = u32::from(table.has_header);
            if header_rows == 0 {
                return Err(ObjectError::Vba {
                    number: 1004,
                    description: format!("table '{}' has no header row", table.name),
                });
            }
            let top = table.range.top_left();
            let bottom = CellAddr::new(top.row(), table.range.bottom_right().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(top, bottom)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "databodyrange" => {
            let Some(range) = table_data_body_range(&table) else {
                return Ok(Value::Object(None));
            };
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "totalsrowrange" => {
            if !table.has_totals {
                return Ok(Value::Object(None));
            }
            let row = table.range.bottom_right().row();
            let left = CellAddr::new(row, table.range.top_left().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(left, table.range.bottom_right())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "listcolumns" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::ListColumns,
                sheet: None,
                table: Some(table.name),
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "listrows" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::ListRows,
                sheet: None,
                table: Some(table.name),
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "showheader" => Ok(Value::Bool(table.has_header)),
        "showtotals" => Ok(Value::Bool(table.has_totals)),
        _ => Err(ObjectError::unsupported(
            format!("ListObject.{lower}"),
            "ListObject member is not supported",
        )),
    }
}

fn table_data_body_range(table: &TableInfo) -> Option<RangeRef> {
    let top = table.range.top_left();
    let bottom = table.range.bottom_right();
    let start_row = top.row() + u32::from(table.has_header);
    let end_row = bottom.row().saturating_sub(u32::from(table.has_totals));
    if start_row > end_row {
        return None;
    }
    let start = CellAddr::new(start_row, top.col()).ok()?;
    let end = CellAddr::new(end_row, bottom.col()).ok()?;
    RangeRef::from_addrs(start, end).ok()
}

fn get_list_column_member(
    state: &mut ObjectModelState,
    table_name: &str,
    index: usize,
    lower: &str,
) -> Result<Value, ObjectError> {
    let table = find_table(state, table_name)?;
    let Some(column) = table.columns.get(index.saturating_sub(1)) else {
        return Err(ObjectError::Vba {
            number: 9,
            description: format!("column {index} not found in table '{}'", table.name),
        });
    };
    let col_addr = table.range.top_left().col() + (index as u32).saturating_sub(1);
    match lower {
        "name" => Ok(Value::String(column.name.clone())),
        "index" => Ok(Value::Long(index as i32)),
        "databodyrange" => {
            let Some(body) = table_data_body_range(&table) else {
                return Ok(Value::Object(None));
            };
            let start = CellAddr::new(body.top_left().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let end = CellAddr::new(body.bottom_right().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(start, end)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "range" => {
            let start = CellAddr::new(table.range.top_left().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let end = CellAddr::new(table.range.bottom_right().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(start, end)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        _ => Err(ObjectError::unsupported(
            format!("ListColumn.{lower}"),
            "ListColumn member is not supported",
        )),
    }
}

fn get_list_row_member(
    state: &mut ObjectModelState,
    table_name: &str,
    index: usize,
    lower: &str,
) -> Result<Value, ObjectError> {
    let table = find_table(state, table_name)?;
    let body = table_data_body_range(&table).ok_or_else(|| ObjectError::Vba {
        number: 9,
        description: format!("table '{}' has no data rows", table.name),
    })?;
    let row_count = body.row_count() as usize;
    if index == 0 || index > row_count {
        return Err(ObjectError::Vba {
            number: 9,
            description: format!("row index {index} out of range 1..={row_count}"),
        });
    }
    let row = body.top_left().row() + (index as u32 - 1);
    match lower {
        "index" => Ok(Value::Long(index as i32)),
        "range" => {
            let start = CellAddr::new(row, body.top_left().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let end = CellAddr::new(row, body.bottom_right().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(start, end)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        _ => Err(ObjectError::unsupported(
            format!("ListRow.{lower}"),
            "ListRow member is not supported",
        )),
    }
}

fn get_range_member(
    state: &mut ObjectModelState,
    range: &RangeObject,
    lower: &str,
) -> Result<Value, ObjectError> {
    let primary = range.primary();
    match lower {
        "value" | "value2" => {
            let host = state.host.as_ref();
            let rows = host
                .range_values(&range.sheet, primary)
                .map_err(host_error_vba)?;
            let converted: Vec<Vec<Value>> = rows
                .iter()
                .map(|row| row.iter().map(cell_to_value).collect())
                .collect();
            if primary.cell_count() == 1 {
                Ok(converted
                    .first()
                    .and_then(|row| row.first())
                    .cloned()
                    .unwrap_or(Value::Empty))
            } else {
                cells_to_array(&converted)
            }
        }
        "formula" | "formula2" => {
            let rows = state
                .host
                .range_formulas(&range.sheet, primary)
                .map_err(host_error_vba)?;
            let values = state
                .host
                .range_values(&range.sheet, primary)
                .map_err(host_error_vba)?;
            let mut converted: Vec<Vec<Value>> = Vec::new();
            for (row_index, row) in rows.iter().enumerate() {
                let mut out_row = Vec::new();
                for (col_index, formula) in row.iter().enumerate() {
                    let text = match formula {
                        Some(text) => text.clone(),
                        None => {
                            let value = values
                                .get(row_index)
                                .and_then(|r| r.get(col_index))
                                .cloned()
                                .unwrap_or(CellValue::Empty);
                            cell_to_display_text(&value)
                        }
                    };
                    out_row.push(Value::String(text));
                }
                converted.push(out_row);
            }
            if primary.cell_count() == 1 {
                Ok(converted
                    .first()
                    .and_then(|row| row.first())
                    .cloned()
                    .unwrap_or(Value::String(String::new())))
            } else {
                cells_to_array(&converted)
            }
        }
        "formular1c1" => Err(ObjectError::Unsupported {
            code: "vba.object.r1c1_unsupported",
            feature: "Range.FormulaR1C1".to_string(),
            detail: "R1C1 formula access is unsupported in the A1-scoped VBA bridge (ADR-0016)"
                .to_string(),
        }),
        "address" => Ok(Value::String(range_address(range, true, true, false))),
        "row" => Ok(Value::Long(primary.top_left().row() as i32)),
        "column" => Ok(Value::Long(primary.top_left().col() as i32)),
        "count" | "countlarge" => {
            let count = match range.axis {
                RangeAxis::None => primary.cell_count(),
                RangeAxis::Rows => u64::from(primary.row_count()),
                RangeAxis::Columns => u64::from(primary.col_count()),
            };
            Ok(Value::Long(i32::try_from(count).unwrap_or(i32::MAX)))
        }
        "rows" => {
            let mut areas = Vec::new();
            for area in &range.areas {
                let start = teburu_core::RowRef::new(area.top_left().row())
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
                let end = teburu_core::RowRef::new(area.bottom_right().row())
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
                areas.push(
                    RangeRef::whole_rows(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?,
                );
            }
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: vec![primary],
                axis: RangeAxis::Rows,
            }));
            let _ = areas;
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "columns" => {
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: vec![primary],
                axis: RangeAxis::Columns,
            }));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            let object = HostObject::Range(range.clone());
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "areas" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::Areas,
                sheet: None,
                table: None,
                areas: range.areas.clone(),
                area_sheet: Some(range.sheet.clone()),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "currentregion" => {
            let region = current_region(state, &range.sheet, primary)?;
            Ok(Value::Object(Some(state.alloc_range(&range.sheet, region))))
        }
        "interior" | "font" | "borders" | "validation" | "formatconditions" | "comment"
        | "numberformat" => Err(ObjectError::Unsupported {
            code: "vba.object.formatting_unsupported",
            feature: format!("Range.{lower}"),
            detail: "formatting/validation/comment metadata is not persisted by this object bridge slice"
                .to_string(),
        }),
        "worksheet" => {
            let object = state.alloc(HostObject::Worksheet {
                name: range.sheet.clone(),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        "parent" => {
            let object = state.alloc(HostObject::Worksheet {
                name: range.sheet.clone(),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Range.{lower}"),
            "Range member is not supported by the V2 bridge",
        )),
    }
}

fn range_address(range: &RangeObject, row_abs: bool, col_abs: bool, external: bool) -> String {
    let primary = range.primary();
    let start = primary.top_left();
    let end = primary.bottom_right();
    let format_cell = |addr: CellAddr| {
        let col = teburu_core::column_to_letters(addr.col()).unwrap_or_else(|_| "A".to_string());
        let col_marker = if col_abs { "$" } else { "" };
        let row_marker = if row_abs { "$" } else { "" };
        format!("{col_marker}{col}{row_marker}{}", addr.row())
    };
    let body = if primary.is_whole_columns() {
        let start_col =
            teburu_core::column_to_letters(start.col()).unwrap_or_else(|_| "A".to_string());
        let end_col = teburu_core::column_to_letters(end.col()).unwrap_or_else(|_| "A".to_string());
        let col_marker = if col_abs { "$" } else { "" };
        format!("{col_marker}{start_col}:{col_marker}{end_col}")
    } else if primary.is_whole_rows() {
        let row_marker = if row_abs { "$" } else { "" };
        format!("{row_marker}{}:{row_marker}{}", start.row(), end.row())
    } else if start == end {
        format_cell(start)
    } else {
        format!("{}:{}", format_cell(start), format_cell(end))
    };
    if external {
        let sheet = if range
            .sheet
            .chars()
            .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'))
        {
            format!("'{}'", range.sheet.replace('\'', "''"))
        } else {
            range.sheet.clone()
        };
        format!("{sheet}!{body}")
    } else {
        body
    }
}

fn set_range_member(
    state: &mut ObjectModelState,
    range: &mut RangeObject,
    lower: &str,
    value: Value,
) -> Result<(), ObjectError> {
    let primary = range.primary();
    match lower {
        "value" | "value2" => write_range_values(state, &range.sheet, primary, &value),
        "formula" | "formula2" => write_range_formulas(state, &range.sheet, primary, &value),
        "formular1c1" => Err(ObjectError::Unsupported {
            code: "vba.object.r1c1_unsupported",
            feature: "Range.FormulaR1C1".to_string(),
            detail: "R1C1 formula assignment is unsupported (ADR-0016)".to_string(),
        }),
        "numberformat" => Err(ObjectError::Unsupported {
            code: "vba.object.formatting_unsupported",
            feature: "Range.NumberFormat".to_string(),
            detail: "number format persistence is not modelled by this bridge slice".to_string(),
        }),
        _ => Err(ObjectError::unsupported(
            format!("Range.{lower}"),
            "Range property is read-only or unsupported",
        )),
    }
}

fn write_range_values(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    value: &Value,
) -> Result<(), ObjectError> {
    let rows = range.row_count() as usize;
    let cols = range.col_count() as usize;
    let matrix: Vec<Vec<CellValue>> = match value {
        Value::Empty => vec![vec![CellValue::Empty; cols]; rows],
        Value::Array(_) => {
            let cells = array_to_cells(value)?;
            let input_rows = cells.len();
            let input_cols = cells.first().map_or(0, Vec::len);
            let converted: Vec<Vec<CellValue>> = cells
                .iter()
                .map(|row| row.iter().map(value_to_cell).collect::<Result<Vec<_>, _>>())
                .collect::<Result<Vec<_>, _>>()?;
            if input_rows == rows && input_cols == cols {
                converted
            } else if input_rows == 1 && input_cols == 1 {
                vec![vec![converted[0][0].clone(); cols]; rows]
            } else if rows == 1 && input_rows == cols && input_cols == 1 {
                // 1-D array to single-row range.
                vec![converted.into_iter().map(|mut row| row.remove(0)).collect()]
            } else if cols == 1 && input_rows == 1 && input_cols == rows {
                // 1xN row matrix to single-column range.
                converted[0].iter().map(|v| vec![v.clone()]).collect()
            } else {
                return Err(ObjectError::Vba {
                    number: error_number::TYPE_MISMATCH,
                    description: format!(
                        "array shape {input_rows}x{input_cols} does not match range {rows}x{cols}"
                    ),
                });
            }
        }
        scalar => {
            let cell = value_to_cell(scalar)?;
            vec![vec![cell; cols]; rows]
        }
    };
    let _ = (rows, cols);
    state
        .host
        .set_range_values(sheet, range.top_left(), &matrix)
        .map_err(host_error_vba)
}

fn write_range_formulas(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    value: &Value,
) -> Result<(), ObjectError> {
    let rows = range.row_count();
    let cols = range.col_count();
    // Build a matrix of source Values matching the target range.
    let matrix: Vec<Vec<Value>> = match value {
        Value::Array(_) => {
            let cells = array_to_cells(value)?;
            let input_rows = cells.len();
            let input_cols = cells.first().map_or(0, Vec::len);
            if input_rows == rows as usize && input_cols == cols as usize {
                cells
            } else if input_rows == 1 && input_cols == 1 {
                vec![vec![cells[0][0].clone(); cols as usize]; rows as usize]
            } else if input_rows == 1 && input_cols == rows as usize && cols == 1 {
                cells[0].iter().map(|v| vec![v.clone()]).collect()
            } else if input_rows == cols as usize && input_cols == 1 && rows == 1 {
                vec![cells.into_iter().map(|mut row| row.remove(0)).collect()]
            } else {
                return Err(ObjectError::Vba {
                    number: error_number::TYPE_MISMATCH,
                    description: format!(
                        "formula array shape {input_rows}x{input_cols} does not match range {rows}x{cols}"
                    ),
                });
            }
        }
        scalar => vec![vec![scalar.clone(); cols as usize]; rows as usize],
    };
    for (row_offset, row) in matrix.iter().enumerate() {
        for (col_offset, cell_value) in row.iter().enumerate() {
            let addr = CellAddr::new(
                range.top_left().row() + row_offset as u32,
                range.top_left().col() + col_offset as u32,
            )
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
            if let Value::String(text) = cell_value {
                if text.trim_start().starts_with('=') {
                    state
                        .host
                        .set_range_formulas(sheet, addr, &[vec![text.clone()]])
                        .map_err(host_error_vba)?;
                } else {
                    // Excel treats a Formula assignment without '=' as a value.
                    let value = if text.is_empty() {
                        CellValue::Empty
                    } else if let Ok(number) = text.trim().parse::<f64>() {
                        CellValue::Number(number)
                    } else if text.eq_ignore_ascii_case("true") {
                        CellValue::Bool(true)
                    } else if text.eq_ignore_ascii_case("false") {
                        CellValue::Bool(false)
                    } else {
                        CellValue::Text(text.clone())
                    };
                    state
                        .host
                        .set_range_values(sheet, addr, &[vec![value]])
                        .map_err(host_error_vba)?;
                }
            } else {
                let cell = value_to_cell(cell_value)?;
                // Clear formula semantics: setting a non-formula value replaces
                // the cell content.
                state
                    .host
                    .set_range_values(sheet, addr, &[vec![cell]])
                    .map_err(host_error_vba)?;
            }
            let _ = cell_range;
        }
    }
    Ok(())
}

fn current_region(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
) -> Result<RangeRef, ObjectError> {
    let start = range.top_left();
    let host = state.host.as_ref();
    let cell_filled = |addr: CellAddr| -> bool {
        host.cell(sheet, addr)
            .ok()
            .flatten()
            .is_some_and(|cell| cell.formula.is_some() || !matches!(cell.value, CellValue::Empty))
    };
    if !cell_filled(start) {
        return Ok(range);
    }
    let max_row = teburu_core::MAX_ROWS;
    let max_col = teburu_core::MAX_COLS;
    let top = start.row();
    let mut bottom = start.row();
    let mut left = start.col();
    let mut right = start.col();
    // Expand horizontally within current top row.
    let bounds = host.used_bounds(sheet).map_err(host_error_vba)?;
    let (limit_top, limit_left, limit_bottom, limit_right) = match bounds {
        Some((tl, br)) => (
            tl.row().min(start.row()),
            tl.col().min(start.col()),
            br.row().max(start.row()),
            br.col().max(start.col()),
        ),
        None => (1, 1, max_row, max_col),
    };
    while left > limit_left && CellAddr::new(top, left - 1).ok().is_some_and(cell_filled) {
        left -= 1;
    }
    while right < limit_right && CellAddr::new(top, right + 1).ok().is_some_and(cell_filled) {
        right += 1;
    }
    loop {
        let mut grew = false;
        if bottom < limit_bottom {
            let next_row = bottom + 1;
            let mut any = false;
            let mut new_left = right + 1;
            let mut new_right = left.saturating_sub(1);
            for col in left..=right {
                if let Ok(addr) = CellAddr::new(next_row, col)
                    && cell_filled(addr)
                {
                    any = true;
                    new_left = new_left.min(col);
                    new_right = new_right.max(col);
                }
            }
            if any {
                bottom = next_row;
                left = left.min(new_left);
                right = right.max(new_right);
                grew = true;
                // Expand horizontally on the new row.
                while left > limit_left
                    && CellAddr::new(bottom, left - 1)
                        .ok()
                        .is_some_and(cell_filled)
                {
                    left -= 1;
                }
                while right < limit_right
                    && CellAddr::new(bottom, right + 1)
                        .ok()
                        .is_some_and(cell_filled)
                {
                    right += 1;
                }
            }
        }
        if !grew {
            break;
        }
    }
    let top_left = CellAddr::new(limit_top.min(top), limit_left.min(left))
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    let bottom_right = CellAddr::new(bottom, right)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    RangeRef::from_addrs(top_left, bottom_right)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))
}

// ---------------------------------------------------------------------------
// Host-object member methods
// ---------------------------------------------------------------------------

fn method_unsupported(object: &str, name: &str) -> ObjectError {
    ObjectError::unsupported(
        format!("{object}.{name}"),
        "host-object member is not supported by the sandboxed bridge",
    )
}

/// Dispatches a method call on a host object (`obj.Method(args)` or indexed
/// default member `obj(args)`).
#[allow(clippy::too_many_lines)]
pub fn call_method(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match object {
        HostObject::Application => match name {
            Some(method) => call_application_method(state, method, args),
            None => Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: "Application is not callable as a default member".to_string(),
            }),
        },
        HostObject::Workbook => match name {
            Some(method) => call_workbook_method(state, method, args),
            None => Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: "Workbook has no default member".to_string(),
            }),
        },
        HostObject::Worksheet { name: sheet } => {
            let sheet = sheet.clone();
            call_worksheet_method(state, &sheet, name, args)
        }
        HostObject::Range(range) => call_range_method(state, range, name, args),
        HostObject::Collection { kind, .. } => {
            let kind = *kind;
            let collection = object.clone();
            call_collection_method(state, &collection, kind, name, args)
        }
        HostObject::Name { name: name_text } => {
            let name_text = name_text.clone();
            match name {
                None => get_member(state, object, &name_text),
                Some(method) if method.eq_ignore_ascii_case("delete") => {
                    state.host.delete_name(&name_text).map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                Some(method) => Err(method_unsupported("Name", method)),
            }
        }
        HostObject::ListObject { name: table } => {
            let table = table.clone();
            match name {
                Some(method)
                    if method.eq_ignore_ascii_case("listcolumns")
                        || method.eq_ignore_ascii_case("listrows") =>
                {
                    let temp = HostObject::ListObject { name: table };
                    let collection = get_member(state, &temp, &method.to_ascii_lowercase())?;
                    if args.is_empty() {
                        return Ok(collection);
                    }
                    let Some(ObjectRef::HostObject(collection_id)) =
                        collection_value_id(&collection)
                    else {
                        return Err(ObjectError::Vba {
                            number: error_number::OBJECT_REQUIRED,
                            description: "table collection handle is invalid".to_string(),
                        });
                    };
                    let collection_object =
                        state
                            .object(collection_id)
                            .cloned()
                            .ok_or_else(|| ObjectError::Vba {
                                number: error_number::OBJECT_REQUIRED,
                                description: "table collection is missing".to_string(),
                            })?;
                    let HostObject::Collection { kind, .. } = &collection_object else {
                        return Err(ObjectError::Vba {
                            number: error_number::OBJECT_REQUIRED,
                            description: "table collection is invalid".to_string(),
                        });
                    };
                    let kind = *kind;
                    call_collection_method(state, &collection_object, kind, None, &args[..1])
                }
                Some(method) => Err(method_unsupported("ListObject", method)),
                None => Err(ObjectError::Vba {
                    number: error_number::OBJECT_REQUIRED,
                    description: format!("ListObject '{table}' has no default member"),
                }),
            }
        }
        HostObject::ListColumn { table, index } => match name {
            Some(method) => Err(method_unsupported("ListColumn", method)),
            None => {
                let table = table.clone();
                let index = *index;
                get_list_column_member(state, &table, index, "name")
            }
        },
        HostObject::ListRow { table, index } => match name {
            Some(method) => Err(method_unsupported("ListRow", method)),
            None => {
                let table = table.clone();
                let index = *index;
                get_list_row_member(state, &table, index, "index")
            }
        },
        HostObject::WorksheetFunction => call_worksheet_function(state, name, args),
        HostObject::Dictionary(dictionary) => call_dictionary(state, dictionary, name, args),
        HostObject::FileSystemObject => call_fso(state, name, args),
        HostObject::TextStream(stream) => call_text_stream(stream, name, args),
        HostObject::AdoStream(stream) => call_ado_stream(state, stream, name, args),
        HostObject::XmlHttp(http) => call_xmlhttp(state, http, name, args),
        HostObject::ClipboardObject => call_clipboard_object(state, name, args),
        HostObject::Form { name: form } => {
            let form = form.clone();
            call_form_method(state, &form, name, args)
        }
        HostObject::External { prog_id, .. } => Err(method_unsupported(
            "External",
            &format!("{prog_id}.{}", name.unwrap_or("default")),
        )),
    }
}

fn arg_string(
    args: &[CallArg],
    method: &str,
    params: &[&str],
    index: usize,
) -> Result<String, ObjectError> {
    let bound = bind_args(method, params, index + 1, args)?;
    match bound.get(index).and_then(|value| value.as_ref()) {
        Some(value) => value_to_string(value),
        None => Err(ObjectError::Vba {
            number: error_number::ARGUMENT_NOT_OPTIONAL,
            description: format!("{method} requires argument '{}'", params[index]),
        }),
    }
}

fn collection_member_with_args(
    state: &mut ObjectModelState,
    kind: CollectionKind,
    sheet: Option<String>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let collection = HostObject::Collection {
        kind,
        sheet,
        table: None,
        areas: Vec::new(),
        area_sheet: None,
    };
    if args.is_empty() || args[0].value.is_none() {
        let index = state.alloc(collection);
        return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
    }
    call_collection_method(state, &collection, kind, None, &args[..1])
}

fn call_application_method(
    state: &mut ObjectModelState,
    method: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match method.to_ascii_lowercase().as_str() {
        "worksheets" | "sheets" => {
            collection_member_with_args(state, CollectionKind::Sheets, None, args)
        }
        "workbooks" => collection_member_with_args(state, CollectionKind::Workbooks, None, args),
        "names" => collection_member_with_args(state, CollectionKind::Names, None, args),
        "run" => {
            // Handled by the interpreter (needs procedure invocation). This
            // path is reached only if called with an unsupported shape.
            Err(ObjectError::Unsupported {
                code: "vba.object.application_run_requires_interpreter",
                feature: "Application.Run".to_string(),
                detail: "Application.Run must be dispatched by the interpreter".to_string(),
            })
        }
        "evaluate" => {
            let expression = arg_string(args, "Evaluate", &["Name"], 0)?;
            state
                .host
                .evaluate(&expression)
                .map(|value| cell_to_value(&value))
                .map_err(host_error_vba)
        }
        "calculate" | "calculatefull" => {
            let generation = state.host.recalculate().map_err(host_error_vba)?;
            Ok(Value::Double(generation as f64))
        }
        "intersect" | "union" => {
            if args.len() != 2 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: format!("Application.{method} requires two range arguments"),
                });
            }
            Err(ObjectError::unsupported(
                format!("Application.{method}"),
                "Intersect/Union requires range argument extraction not exposed to host methods",
            ))
        }
        "getopenfilename" | "getsaveasfilename" => {
            // The interpreter intercepts these to raise capability requests.
            Err(ObjectError::Unsupported {
                code: "vba.object.picker_requires_interpreter",
                feature: format!("Application.{method}"),
                detail: "file pickers must be dispatched through the capability bridge".to_string(),
            })
        }
        "quit" => Err(ObjectError::unsupported(
            "Application.Quit",
            "quitting the host application is blocked by the sandbox",
        )),
        other => Err(method_unsupported("Application", other)),
    }
}

fn call_workbook_method(
    state: &mut ObjectModelState,
    method: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match method.to_ascii_lowercase().as_str() {
        "worksheets" | "sheets" | "workbooks" => {
            collection_member_with_args(state, CollectionKind::Sheets, None, args)
        }
        "names" => collection_member_with_args(state, CollectionKind::Names, None, args),
        "activate" => Ok(Value::Object(None)),
        "save" | "saveas" | "close" => Err(ObjectError::unsupported(
            format!("Workbook.{method}"),
            "workbook persistence/open-close operations are host-controlled; macros cannot save or close workbooks",
        )),
        other => Err(method_unsupported("Workbook", other)),
    }
}

fn call_worksheet_method(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let resolved = state
        .resolve_sheet(sheet)
        .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet.to_string())))?;
    let method = name.unwrap_or("range");
    match method.to_ascii_lowercase().as_str() {
        "range" => {
            let reference = arg_string(args, "Range", &["Cell1", "Cell2"], 0)?;
            let mut areas = parse_range_reference(&resolved, &reference)?;
            if let Some(second) = args.get(1).and_then(|arg| arg.value.as_ref()) {
                let second_ref = value_to_string(second)?;
                let second_areas = parse_range_reference(&resolved, &second_ref)?;
                if areas.len() == 1 && second_areas.len() == 1 {
                    let first_range = areas[0].1;
                    let other_range = second_areas[0].1;
                    let top = first_range
                        .top_left()
                        .row()
                        .min(other_range.top_left().row());
                    let left = first_range
                        .top_left()
                        .col()
                        .min(other_range.top_left().col());
                    let bottom = first_range
                        .bottom_right()
                        .row()
                        .max(other_range.bottom_right().row());
                    let right = first_range
                        .bottom_right()
                        .col()
                        .max(other_range.bottom_right().col());
                    let start = CellAddr::new(top, left).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(bottom, right).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let combined = RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    areas = vec![(resolved.clone(), combined)];
                }
            }
            let mut ranges = Vec::new();
            for (area_sheet, range) in areas {
                let sheet = state
                    .resolve_sheet(&area_sheet)
                    .ok_or_else(|| host_error_vba(HostError::UnknownSheet(area_sheet)))?;
                if sheet != resolved && state.host.sheet_names().iter().all(|s| s != &sheet) {
                    return Err(host_error_vba(HostError::UnknownSheet(sheet)));
                }
                ranges.push(range);
            }
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: resolved,
                areas: ranges,
                axis: RangeAxis::None,
            }));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            let bound = bind_args("Cells", &["Row", "Column"], 2, args)?;
            let row = value_to_i64(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Row".to_string(),
            })?)?;
            let col = value_to_i64(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Column".to_string(),
            })?)?;
            let addr = cell_from_row_col(row, col)?;
            let range = RangeRef::single(teburu_core::CellRef::new(addr));
            let index = state.alloc(HostObject::Range(RangeObject::new(&resolved, range)));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "calculate" => {
            let generation = state.host.recalculate().map_err(host_error_vba)?;
            Ok(Value::Double(generation as f64))
        }
        "activate" | "select" => {
            state
                .host
                .set_active_sheet(&resolved)
                .map_err(host_error_vba)?;
            Ok(Value::Bool(true))
        }
        "listobjects" => {
            collection_member_with_args(state, CollectionKind::ListObjects, Some(resolved), args)
        }
        "range_named" => Err(method_unsupported("Worksheet", "Range")),
        other => Err(method_unsupported("Worksheet", other)),
    }
}

fn cell_from_row_col(row: i64, col: i64) -> Result<CellAddr, ObjectError> {
    if row < 1 || col < 1 {
        return Err(ObjectError::Vba {
            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
            description: format!("cell index ({row}, {col}) must be positive"),
        });
    }
    let row = u32::try_from(row).map_err(|_| ObjectError::Vba {
        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
        description: "row out of range".to_string(),
    })?;
    let col = u32::try_from(col).map_err(|_| ObjectError::Vba {
        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
        description: "column out of range".to_string(),
    })?;
    CellAddr::new(row, col).map_err(|err| ObjectError::Vba {
        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
        description: err.to_string(),
    })
}

fn call_range_method(
    state: &mut ObjectModelState,
    range: &mut RangeObject,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    // Default member `range(args)`: `Range` default member is Value for a
    // single cell, or `Item(row, col)` indexing.
    let Some(method) = name else {
        if args.is_empty() {
            let temp = HostObject::Range(range.clone());
            return get_member(state, &temp, "value");
        }
        if range.axis != RangeAxis::None && args.len() == 1 {
            let primary = range.primary();
            let index = value_to_i64(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "missing axis index".to_string(),
            })?)?;
            let axis = range.axis;
            let sliced = match axis {
                RangeAxis::Rows => {
                    if index < 1 || index > i64::from(primary.row_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "row index out of range".to_string(),
                        });
                    }
                    let row = primary.top_left().row() + (index as u32 - 1);
                    let start = CellAddr::new(row, primary.top_left().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(row, primary.bottom_right().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                }
                RangeAxis::Columns => {
                    if index < 1 || index > i64::from(primary.col_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "column index out of range".to_string(),
                        });
                    }
                    let col = primary.top_left().col() + (index as u32 - 1);
                    let start = CellAddr::new(primary.top_left().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(primary.bottom_right().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                }
                RangeAxis::None => primary,
            };
            let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, sliced)));
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        if args.len() == 1
            && let Some(Value::String(text)) = args[0].value.as_ref()
        {
            // `Range("A1")` default member access on a range returns a cell.
            let areas = parse_range_reference(&range.sheet, text)?;
            let mut ranges = Vec::new();
            for (sheet, ref_range) in areas {
                let sheet = state
                    .resolve_sheet(&sheet)
                    .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet)))?;
                if sheet != range.sheet {
                    return Err(ObjectError::Vba {
                        number: 1004,
                        description: "multi-sheet range default indexing is unsupported"
                            .to_string(),
                    });
                }
                ranges.push(ref_range);
            }
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: ranges,
                axis: RangeAxis::None,
            }));
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        let primary = range.primary();
        let (row_offset, col_offset) = match args {
            [single] => {
                let index =
                    value_to_i64(single.value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing index".to_string(),
                    })?)?;
                let cols = i64::from(primary.col_count());
                let row = (index - 1) / cols;
                let col = (index - 1) % cols;
                if index < 1 || row >= i64::from(primary.row_count()) {
                    return Err(ObjectError::Vba {
                        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                        description: "range index out of bounds".to_string(),
                    });
                }
                (row, col)
            }
            [row_arg, col_arg] => {
                let row =
                    value_to_i64(row_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing row".to_string(),
                    })?)?;
                let col =
                    value_to_i64(col_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing column".to_string(),
                    })?)?;
                if row < 1
                    || col < 1
                    || row > i64::from(primary.row_count())
                    || col > i64::from(primary.col_count())
                {
                    return Err(ObjectError::Vba {
                        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                        description: "range index out of bounds".to_string(),
                    });
                }
                (row - 1, col - 1)
            }
            _ => {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "range index accepts 1 or 2 arguments".to_string(),
                });
            }
        };
        let sheet = range.sheet.clone();
        let row = primary.top_left().row() + row_offset as u32;
        let col = primary.top_left().col() + col_offset as u32;
        let addr = CellAddr::new(row, col)
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
        let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
        let temp = HostObject::Range(RangeObject::new(&sheet, cell_range));
        return get_member(state, &temp, "value");
    };
    let lower = method.to_ascii_lowercase();
    match lower.as_str() {
        "item" => {
            let primary = range.primary();
            let (row_offset, col_offset) = match args {
                [single] => {
                    let index =
                        value_to_i64(single.value.as_ref().ok_or_else(|| ObjectError::Vba {
                            number: error_number::INVALID_CALL,
                            description: "missing index".to_string(),
                        })?)?;
                    let cols = i64::from(primary.col_count());
                    let row = (index - 1) / cols;
                    let col = (index - 1) % cols;
                    if index < 1 || row >= i64::from(primary.row_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "range index out of bounds".to_string(),
                        });
                    }
                    (row, col)
                }
                [row_arg, col_arg] => {
                    let row =
                        value_to_i64(row_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                            number: error_number::INVALID_CALL,
                            description: "missing row".to_string(),
                        })?)?;
                    let col =
                        value_to_i64(col_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                            number: error_number::INVALID_CALL,
                            description: "missing column".to_string(),
                        })?)?;
                    if row < 1
                        || col < 1
                        || row > i64::from(primary.row_count())
                        || col > i64::from(primary.col_count())
                    {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "range index out of bounds".to_string(),
                        });
                    }
                    (row - 1, col - 1)
                }
                _ => {
                    return Err(ObjectError::Vba {
                        number: error_number::WRONG_ARGUMENT_COUNT,
                        description: "Range.Item accepts 1 or 2 arguments".to_string(),
                    });
                }
            };
            let addr = CellAddr::new(
                primary.top_left().row() + row_offset as u32,
                primary.top_left().col() + col_offset as u32,
            )
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
            let index = state.alloc(HostObject::Range(RangeObject::new(
                &range.sheet,
                cell_range,
            )));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "offset" => {
            let bound = bind_args("Offset", &["RowOffset", "ColumnOffset"], 1, args)?;
            let row_offset = bound[0].as_ref().map_or(Ok(0), value_to_i64)?;
            let col_offset = bound
                .get(1)
                .and_then(|v| v.as_ref())
                .map_or(Ok(0), value_to_i64)?;
            let primary = range.primary();
            let top_left = shift_cell(primary.top_left(), row_offset, col_offset)?;
            let bottom_right = shift_cell(primary.bottom_right(), row_offset, col_offset)?;
            let shifted = RangeRef::from_addrs(top_left, bottom_right)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, shifted)));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "resize" => {
            let bound = bind_args("Resize", &["RowSize", "ColumnSize"], 0, args)?;
            let primary = range.primary();
            let rows = match bound.first().and_then(|v| v.as_ref()) {
                Some(value) => {
                    let size = value_to_i64(value)?;
                    if size <= 0 {
                        return Err(ObjectError::Vba {
                            number: 1004,
                            description: "Resize row size must be positive".to_string(),
                        });
                    }
                    size as u32
                }
                None => primary.row_count(),
            };
            let cols = match bound.get(1).and_then(|v| v.as_ref()) {
                Some(value) => {
                    let size = value_to_i64(value)?;
                    if size <= 0 {
                        return Err(ObjectError::Vba {
                            number: 1004,
                            description: "Resize column size must be positive".to_string(),
                        });
                    }
                    size as u32
                }
                None => primary.col_count(),
            };
            let top_left = primary.top_left();
            let bottom_right = CellAddr::new(
                top_left.row().saturating_add(rows).saturating_sub(1),
                top_left.col().saturating_add(cols).saturating_sub(1),
            )
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let resized = RangeRef::from_addrs(top_left, bottom_right)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, resized)));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "end" => {
            let direction = value_to_i64(args.first().and_then(|arg| arg.value.as_ref()).ok_or_else(
                || ObjectError::Vba {
                    number: error_number::ARGUMENT_NOT_OPTIONAL,
                    description: "End requires a direction (-4162 up, -4121 down, -4159 left, -4161 right)".to_string(),
                },
            )?)?;
            let primary = range.primary();
            let target = range_end(state, &range.sheet, primary, direction)?;
            let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, target)));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "address" => {
            let bound = bind_args(
                "Address",
                &[
                    "RowAbsolute",
                    "ColumnAbsolute",
                    "ReferenceStyle",
                    "External",
                    "RelativeTo",
                ],
                0,
                args,
            )?;
            let row_abs = match bound[0].as_ref() {
                Some(value) => value_truthy(value)?,
                None => true,
            };
            let col_abs = match bound[1].as_ref() {
                Some(value) => value_truthy(value)?,
                None => true,
            };
            if let Some(style) = bound[2].as_ref() {
                let style = value_to_i64(style)?;
                if style == -4150 {
                    return Err(ObjectError::Unsupported {
                        code: "vba.object.r1c1_unsupported",
                        feature: "Range.Address(xlR1C1)".to_string(),
                        detail: "R1C1 address formatting is unsupported (ADR-0016)".to_string(),
                    });
                }
                if style != 1 {
                    return Err(ObjectError::Vba {
                        number: 5,
                        description: "ReferenceStyle must be xlA1 (1) or xlR1C1 (-4150)"
                            .to_string(),
                    });
                }
            }
            let external = match bound[3].as_ref() {
                Some(value) => value_truthy(value)?,
                None => false,
            };
            Ok(Value::String(range_address(
                range, row_abs, col_abs, external,
            )))
        }
        "rows" | "columns" => {
            let primary = range.primary();
            let axis = if lower == "rows" {
                RangeAxis::Rows
            } else {
                RangeAxis::Columns
            };
            let sliced = if args.is_empty() {
                primary
            } else {
                let index =
                    value_to_i64(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing axis index".to_string(),
                    })?)?;
                if lower == "rows" {
                    if index < 1 || index > i64::from(primary.row_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "row index out of range".to_string(),
                        });
                    }
                    let row = primary.top_left().row() + (index as u32 - 1);
                    let start = CellAddr::new(row, primary.top_left().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(row, primary.bottom_right().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                } else {
                    if index < 1 || index > i64::from(primary.col_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "column index out of range".to_string(),
                        });
                    }
                    let col = primary.top_left().col() + (index as u32 - 1);
                    let start = CellAddr::new(primary.top_left().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(primary.bottom_right().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                }
            };
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: vec![sliced],
                axis,
            }));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            if args.is_empty() {
                let index = state.alloc(HostObject::Range(range.clone()));
                return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
            }
            let bound = bind_args("Cells", &["Row", "Column"], 2, args)?;
            let row = value_to_i64(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Row".to_string(),
            })?)?;
            let col = value_to_i64(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Column".to_string(),
            })?)?;
            let primary = range.primary();
            let target_row = i64::from(primary.top_left().row()) + row - 1;
            let target_col = i64::from(primary.top_left().col()) + col - 1;
            if target_row < i64::from(primary.top_left().row())
                || target_col < i64::from(primary.top_left().col())
                || target_row > i64::from(primary.bottom_right().row())
                || target_col > i64::from(primary.bottom_right().col())
            {
                return Err(ObjectError::Vba {
                    number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                    description: "Cells index outside range".to_string(),
                });
            }
            let addr = cell_from_row_col(target_row, target_col)?;
            let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
            let index = state.alloc(HostObject::Range(RangeObject::new(
                &range.sheet,
                cell_range,
            )));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "clearcontents" => {
            let primary = range.primary();
            state
                .host
                .clear_range(&range.sheet, primary, false)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "clear" => {
            let primary = range.primary();
            state
                .host
                .clear_range(&range.sheet, primary, true)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "select" | "activate" => Ok(Value::Bool(true)),
        "copy" | "cut" => Err(ObjectError::unsupported(
            format!("Range.{method}"),
            "clipboard copy/cut of ranges requires an interactive host and is not modelled",
        )),
        "autofilter" | "sort" | "advancedfilter" | "find" | "replace" => {
            Err(ObjectError::unsupported(
                format!("Range.{method}"),
                "sorting/filtering/find operations are not implemented in this V2/V3 wave-A bridge",
            ))
        }
        "specialcells" => Err(ObjectError::unsupported(
            "Range.SpecialCells",
            "SpecialCells is not implemented in this bridge slice",
        )),
        other => Err(method_unsupported("Range", other)),
    }
}

fn shift_cell(addr: CellAddr, row_offset: i64, col_offset: i64) -> Result<CellAddr, ObjectError> {
    let row = i64::from(addr.row()) + row_offset;
    let col = i64::from(addr.col()) + col_offset;
    cell_from_row_col(row, col)
}

fn range_end(
    state: &mut ObjectModelState,
    sheet: &str,
    primary: RangeRef,
    direction: i64,
) -> Result<RangeRef, ObjectError> {
    const XL_UP: i64 = -4162;
    const XL_DOWN: i64 = -4121;
    const XL_TO_LEFT: i64 = -4159;
    const XL_TO_RIGHT: i64 = -4161;
    let host = state.host.as_ref();
    let bounds = host.used_bounds(sheet).map_err(host_error_vba)?;
    let (min_row, min_col, max_row, max_col) = match bounds {
        Some((tl, br)) => (
            tl.row().min(1),
            tl.col().min(1),
            br.row().max(1),
            br.col().max(1),
        ),
        None => (1, 1, 1, 1),
    };
    let filled = |addr: CellAddr| -> bool {
        host.cell(sheet, addr)
            .ok()
            .flatten()
            .is_some_and(|cell| cell.formula.is_some() || !matches!(cell.value, CellValue::Empty))
    };
    let start = primary.top_left();
    let target = match direction {
        XL_UP => {
            let destination = if filled(start) {
                let mut r = start.row();
                while r > min_row {
                    let above = r - 1;
                    if above < 1 || !filled(CellAddr::new(above, start.col()).unwrap_or(start)) {
                        break;
                    }
                    r = above;
                }
                r
            } else {
                let mut found = 1;
                let mut r = start.row().saturating_sub(1);
                while r >= min_row && r >= 1 {
                    if filled(CellAddr::new(r, start.col()).unwrap_or(start)) {
                        found = r;
                        break;
                    }
                    if r == 1 {
                        break;
                    }
                    r -= 1;
                }
                found
            };
            (destination, start.col())
        }
        XL_DOWN => {
            let destination = if filled(start) {
                let mut r = start.row();
                while r < max_row {
                    let below = r + 1;
                    if !filled(CellAddr::new(below, start.col()).unwrap_or(start)) {
                        break;
                    }
                    r = below;
                }
                r
            } else {
                let mut r = start.row().saturating_add(1);
                while r <= max_row {
                    if filled(CellAddr::new(r, start.col()).unwrap_or(start)) {
                        break;
                    }
                    r += 1;
                }
                r
            };
            (destination, start.col())
        }
        XL_TO_LEFT => {
            let destination = if filled(start) {
                let mut c = start.col();
                while c > min_col {
                    let left = c - 1;
                    if left < 1 || !filled(CellAddr::new(start.row(), left).unwrap_or(start)) {
                        break;
                    }
                    c = left;
                }
                c
            } else {
                let mut c = start.col().saturating_sub(1);
                let mut found = 1;
                while c >= min_col && c >= 1 {
                    if filled(CellAddr::new(start.row(), c).unwrap_or(start)) {
                        found = c;
                        break;
                    }
                    if c == 1 {
                        break;
                    }
                    c -= 1;
                }
                found
            };
            (start.row(), destination)
        }
        XL_TO_RIGHT => {
            let destination = if filled(start) {
                let mut c = start.col();
                while c < max_col {
                    let right = c + 1;
                    if !filled(CellAddr::new(start.row(), right).unwrap_or(start)) {
                        break;
                    }
                    c = right;
                }
                c
            } else {
                let mut c = start.col().saturating_add(1);
                let mut found = max_col.max(start.col());
                while c <= max_col {
                    if filled(CellAddr::new(start.row(), c).unwrap_or(start)) {
                        found = c;
                        break;
                    }
                    c += 1;
                }
                found
            };
            (start.row(), destination)
        }
        other => {
            return Err(ObjectError::Vba {
                number: 5,
                description: format!("invalid End direction {other}"),
            });
        }
    };
    let addr = CellAddr::new(target.0, target.1)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    Ok(RangeRef::single(teburu_core::CellRef::new(addr)))
}

fn call_collection_method(
    state: &mut ObjectModelState,
    collection: &HostObject,
    kind: CollectionKind,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("item") | None => {
            if args.is_empty() {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "collection Item requires an index or name".to_string(),
                });
            }
            let value = args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "collection index cannot be omitted".to_string(),
            })?;
            collection_item(state, collection, kind, value)
        }
        Some("add") => match kind {
            CollectionKind::Names => {
                let bound = bind_args("Names.Add", &["Name", "RefersTo"], 2, args)?;
                let name = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                    number: error_number::ARGUMENT_NOT_OPTIONAL,
                    description: "Names.Add requires Name".to_string(),
                })?)?;
                let refers_to =
                    value_to_string(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::ARGUMENT_NOT_OPTIONAL,
                        description: "Names.Add requires RefersTo".to_string(),
                    })?)?;
                state
                    .host
                    .define_name(&name, &refers_to)
                    .map_err(host_error_vba)?;
                let index = state.alloc(HostObject::Name { name });
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            _ => Err(method_unsupported("Collection", "Add")),
        },
        Some("delete") => match kind {
            CollectionKind::Names => {
                let value = args
                    .first()
                    .and_then(|arg| arg.value.as_ref())
                    .ok_or_else(|| ObjectError::Vba {
                        number: error_number::ARGUMENT_NOT_OPTIONAL,
                        description: "Names.Delete requires a name".to_string(),
                    })?;
                let name = value_to_string(value)?;
                state.host.delete_name(&name).map_err(host_error_vba)?;
                Ok(Value::Empty)
            }
            _ => Err(method_unsupported("Collection", "Delete")),
        },
        Some(other) => Err(method_unsupported("Collection", other)),
    }
}

fn collection_item(
    state: &mut ObjectModelState,
    collection: &HostObject,
    kind: CollectionKind,
    index: &Value,
) -> Result<Value, ObjectError> {
    let HostObject::Collection {
        sheet,
        table,
        areas,
        area_sheet,
        ..
    } = collection
    else {
        return Err(ObjectError::Vba {
            number: error_number::OBJECT_REQUIRED,
            description: "object is not a collection".to_string(),
        });
    };
    match kind {
        CollectionKind::Workbooks => {
            let position = value_to_i64(index)?;
            if position == 1 || matches!(index, Value::String(_)) {
                let object = state.alloc(HostObject::Workbook);
                Ok(Value::Object(Some(ObjectRef::HostObject(object))))
            } else {
                Err(ObjectError::Vba {
                    number: 9,
                    description: "Workbooks index out of range".to_string(),
                })
            }
        }
        CollectionKind::Worksheets | CollectionKind::Sheets => {
            let names = state.host.sheet_names();
            let selected = match index {
                Value::String(text) => names
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(text))
                    .cloned()
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("worksheet '{text}' not found"),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > names.len() {
                        return Err(ObjectError::Vba {
                            number: 9,
                            description: format!("worksheet index {position} out of range"),
                        });
                    }
                    names[position as usize - 1].clone()
                }
            };
            let object = state.alloc_worksheet(&selected);
            Ok(Value::Object(Some(object)))
        }
        CollectionKind::Names => {
            let names = state.host.names();
            let selected = match index {
                Value::String(text) => names
                    .iter()
                    .find(|name| name.name.eq_ignore_ascii_case(text) && name.scope_sheet.is_none())
                    .map(|name| name.name.clone())
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("defined name '{text}' not found"),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > names.len() {
                        return Err(ObjectError::Vba {
                            number: 9,
                            description: format!("Names index {position} out of range"),
                        });
                    }
                    names[position as usize - 1].name.clone()
                }
            };
            let object = state.alloc(HostObject::Name { name: selected });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::ListObjects => {
            let filter = sheet.clone();
            let tables: Vec<TableInfo> = state
                .host
                .tables()
                .into_iter()
                .filter(|table| {
                    filter
                        .as_deref()
                        .is_none_or(|sheet| table.sheet.eq_ignore_ascii_case(sheet))
                })
                .collect();
            let selected = match index {
                Value::String(text) => tables
                    .iter()
                    .find(|table| table.name.eq_ignore_ascii_case(text))
                    .map(|table| table.name.clone())
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("table '{text}' not found"),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > tables.len() {
                        return Err(ObjectError::Vba {
                            number: 9,
                            description: format!("table index {position} out of range"),
                        });
                    }
                    tables[position as usize - 1].name.clone()
                }
            };
            let object = state.alloc(HostObject::ListObject { name: selected });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::ListColumns => {
            let table = table.clone().unwrap_or_default();
            let info = find_table(state, &table)?;
            let index = match index {
                Value::String(name) => info
                    .columns
                    .iter()
                    .find(|column| column.name.eq_ignore_ascii_case(name))
                    .map(|column| column.index)
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("column '{name}' not found in table '{}'", info.name),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    collection_positive_index(position, info.columns.len(), other)?
                }
            };
            let object = state.alloc(HostObject::ListColumn {
                table: info.name,
                index,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::ListRows => {
            let table = table.clone().unwrap_or_default();
            let info = find_table(state, &table)?;
            let row_count = table_data_body_range(&info)
                .map(|range| range.row_count() as usize)
                .unwrap_or(0);
            let position = value_to_i64(index)?;
            let index = collection_positive_index(position, row_count, index)?;
            let object = state.alloc(HostObject::ListRow {
                table: info.name,
                index,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::Areas => {
            let position = value_to_i64(index)?;
            if position < 1 || position as usize > areas.len() {
                return Err(ObjectError::Vba {
                    number: 9,
                    description: format!("area index {position} out of range"),
                });
            }
            let sheet_name = area_sheet.clone().unwrap_or_default();
            let area = areas[position as usize - 1];
            let object = state.alloc_range(&sheet_name, area);
            Ok(Value::Object(Some(object)))
        }
    }
}

fn collection_value_id(value: &Value) -> Option<ObjectRef> {
    match value {
        Value::Object(Some(reference)) => Some(reference.clone()),
        _ => None,
    }
}

fn collection_positive_index(
    position: i64,
    max: usize,
    original: &Value,
) -> Result<usize, ObjectError> {
    if let Value::String(name) = original
        && max > 0
    {
        let _ = name;
    }
    if position < 1 || position as usize > max {
        return Err(ObjectError::Vba {
            number: 9,
            description: format!("collection index {position} out of range 1..={max}"),
        });
    }
    Ok(position as usize)
}

fn call_worksheet_function(
    state: &mut ObjectModelState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let Some(name) = name else {
        return Err(ObjectError::Vba {
            number: 5,
            description: "WorksheetFunction requires a function name".to_string(),
        });
    };
    let mut cell_args = Vec::new();
    for arg in args {
        let Some(value) = &arg.value else {
            continue;
        };
        match value {
            Value::Array(_) => {
                let cells = array_to_cells(value)?;
                for row in cells {
                    for item in row {
                        cell_args.push(value_to_cell(&item)?);
                    }
                }
            }
            scalar => cell_args.push(value_to_cell(scalar)?),
        }
    }
    let result = state
        .host
        .worksheet_function(name, &cell_args)
        .map_err(|error| match error {
            HostError::Unsupported(detail) => ObjectError::Unsupported {
                code: "vba.object.worksheet_function_unavailable",
                feature: format!("WorksheetFunction.{name}"),
                detail,
            },
            other => host_error_vba(other),
        })?;
    Ok(cell_to_value(&result))
}

// ---------------------------------------------------------------------------
// Dictionary / TextStream / ADODB.Stream / XMLHTTP / Clipboard / Form
// ---------------------------------------------------------------------------

fn call_fso(
    _state: &mut ObjectModelState,
    name: Option<&str>,
    _args: &[CallArg],
) -> Result<Value, ObjectError> {
    Err(ObjectError::Unsupported {
        code: "vba.object.fso_requires_interpreter",
        feature: format!("FileSystemObject.{}", name.unwrap_or("default")),
        detail: "FileSystemObject operations must be dispatched through the VFS capability bridge"
            .to_string(),
    })
}

fn call_dictionary(
    state: &mut ObjectModelState,
    dictionary: &mut DictionaryState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let key = arg_string(args, "Dictionary.Item", &["Key"], 0)?;
            let Some(index) = dictionary.position(&key) else {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: format!("Dictionary key '{key}' not found"),
                });
            };
            Ok(dictionary.entries[index].1.clone())
        }
        Some("add") => {
            let bound = bind_args("Dictionary.Add", &["Key", "Item"], 2, args)?;
            let key = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Dictionary.Add requires Key".to_string(),
            })?)?;
            let item = bound[1].clone().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Dictionary.Add requires Item".to_string(),
            })?;
            if dictionary.position(&key).is_some() {
                return Err(ObjectError::Vba {
                    number: 457,
                    description: format!("Dictionary key '{key}' already exists"),
                });
            }
            if dictionary.entries.len() >= dictionary.max_entries {
                return Err(ObjectError::Vba {
                    number: 7,
                    description: format!(
                        "Dictionary entry limit {} exceeded",
                        dictionary.max_entries
                    ),
                });
            }
            dictionary.entries.push((key, item));
            Ok(Value::Empty)
        }
        Some("exists") => {
            let key = arg_string(args, "Dictionary.Exists", &["Key"], 0)?;
            Ok(Value::Bool(dictionary.position(&key).is_some()))
        }
        Some("keys") => Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
            VbaArray::from_elements(
                dictionary
                    .entries
                    .iter()
                    .map(|(key, _)| Value::String(key.clone()))
                    .collect(),
                VbaType::Variant,
            ),
        )))),
        Some("items") => Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
            VbaArray::from_elements(
                dictionary
                    .entries
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect(),
                VbaType::Variant,
            ),
        )))),
        Some("remove") => {
            let key = arg_string(args, "Dictionary.Remove", &["Key"], 0)?;
            let Some(index) = dictionary.position(&key) else {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: format!("Dictionary key '{key}' not found"),
                });
            };
            dictionary.entries.remove(index);
            Ok(Value::Empty)
        }
        Some("removeall") => {
            dictionary.entries.clear();
            Ok(Value::Empty)
        }
        Some("hashkey") => {
            let key = arg_string(args, "Dictionary.HashKey", &["Key"], 0)?;
            let hash = key.bytes().fold(0u32, |accumulator, byte| {
                accumulator.wrapping_mul(31).wrapping_add(u32::from(byte))
            });
            Ok(Value::Long(hash as i32))
        }
        Some(other) => {
            let _ = state;
            Err(method_unsupported("Dictionary", other))
        }
    }
}

fn get_text_stream_member(stream: &TextStreamState, lower: &str) -> Result<Value, ObjectError> {
    match lower {
        "atendofstream" | "atendline" => {
            let content = String::from_utf8_lossy(&stream.content);
            let remaining = content.get(stream.position..).unwrap_or("");
            let at_end = if lower == "atendofstream" {
                remaining.is_empty()
            } else {
                remaining.is_empty() || remaining.starts_with('\n') || remaining.starts_with("\r\n")
            };
            Ok(Value::Bool(at_end))
        }
        "line" => {
            let content = String::from_utf8_lossy(&stream.content);
            let consumed = content
                .get(..stream.position.min(content.len()))
                .unwrap_or("")
                .matches('\n')
                .count();
            Ok(Value::Long(consumed as i32 + 1))
        }
        "column" => Ok(Value::Long(1)),
        _ => Err(method_unsupported("TextStream", lower)),
    }
}

fn set_text_stream_member(
    stream: &mut TextStreamState,
    lower: &str,
    value: Value,
) -> Result<(), ObjectError> {
    match lower {
        "line" => {
            let line = value_to_i64(&value)?;
            let _ = line;
            Err(method_unsupported("TextStream", "Line (write)"))
        }
        "column" => {
            let _ = value;
            Err(method_unsupported("TextStream", "Column"))
        }
        _ => {
            let _ = stream;
            Err(method_unsupported("TextStream", lower))
        }
    }
}

fn call_text_stream(
    stream: &mut TextStreamState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("readall") => {
            let content = String::from_utf8_lossy(&stream.content).into_owned();
            let remaining = content.get(stream.position..).unwrap_or("").to_string();
            stream.position = content.len();
            Ok(Value::String(remaining))
        }
        Some("readline") => {
            let content = String::from_utf8_lossy(&stream.content).into_owned();
            let remaining = content.get(stream.position..).unwrap_or("");
            if remaining.is_empty() {
                return Ok(Value::String(String::new()));
            }
            let (line, advance) = match remaining.find(['\r', '\n']) {
                Some(index) => {
                    let mut advance = index;
                    let bytes = remaining.as_bytes();
                    if bytes.get(index) == Some(&b'\r') && bytes.get(index + 1) == Some(&b'\n') {
                        advance += 2;
                    } else {
                        advance += 1;
                    }
                    (remaining[..index].to_string(), advance)
                }
                None => (remaining.to_string(), remaining.len()),
            };
            stream.position += advance;
            Ok(Value::String(line))
        }
        Some("read") => {
            let count = args
                .first()
                .and_then(|arg| arg.value.as_ref())
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(0)
                .max(0) as usize;
            let end = (stream.position + count).min(stream.content.len());
            let slice = stream.content[stream.position..end].to_vec();
            stream.position = end;
            Ok(Value::String(String::from_utf8_lossy(&slice).into_owned()))
        }
        Some("write") | Some("writeline") => {
            require_open_stream(stream)?;
            if stream.mode == 1 {
                return Err(ObjectError::Vba {
                    number: 54,
                    description: "TextStream is opened for reading".to_string(),
                });
            }
            let text = arg_string(args, "TextStream.Write", &["Text"], 0)?;
            stream.content.extend_from_slice(text.as_bytes());
            if name.is_some_and(|n| n.eq_ignore_ascii_case("writeline")) {
                stream.content.extend_from_slice(b"\r\n");
            }
            stream.dirty = true;
            Ok(Value::Empty)
        }
        Some("writeblanklines") => {
            require_open_stream(stream)?;
            let count = args
                .first()
                .and_then(|arg| arg.value.as_ref())
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(0)
                .max(0) as usize;
            if count > 1024 {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "too many blank lines".to_string(),
                });
            }
            for _ in 0..count {
                stream.content.extend_from_slice(b"\r\n");
            }
            stream.dirty = true;
            Ok(Value::Empty)
        }
        Some("skip") | Some("skipline") | Some("close") => {
            if name.is_some_and(|n| n.eq_ignore_ascii_case("close")) {
                stream.closed = true;
                Ok(Value::Empty)
            } else {
                let count = args
                    .first()
                    .and_then(|arg| arg.value.as_ref())
                    .map(value_to_i64)
                    .transpose()?
                    .unwrap_or(0)
                    .max(0) as usize;
                let content = String::from_utf8_lossy(&stream.content).into_owned();
                for _ in 0..count {
                    let remaining = content.get(stream.position..).unwrap_or("");
                    if remaining.is_empty() {
                        break;
                    }
                    if let Some(index) = remaining.find(['\r', '\n']) {
                        let advance = index
                            + if remaining.as_bytes().get(index) == Some(&b'\r')
                                && remaining.as_bytes().get(index + 1) == Some(&b'\n')
                            {
                                2
                            } else {
                                1
                            };
                        stream.position += advance;
                    } else {
                        stream.position = content.len();
                    }
                }
                Ok(Value::Empty)
            }
        }
        _ => Err(method_unsupported("TextStream", name.unwrap_or("default"))),
    }
}

fn require_open_stream(stream: &TextStreamState) -> Result<(), ObjectError> {
    if stream.closed {
        return Err(ObjectError::Vba {
            number: 55,
            description: "TextStream is closed".to_string(),
        });
    }
    Ok(())
}

fn get_ado_stream_member(stream: &AdoStreamState, lower: &str) -> Result<Value, ObjectError> {
    match lower {
        "size" => Ok(Value::Double(stream.data.len() as f64)),
        "position" => Ok(Value::Double(stream.position as f64)),
        "type" => Ok(Value::Long(stream.stream_type)),
        "charset" => Ok(Value::String(stream.charset.clone())),
        "state" => Ok(Value::Long(if stream.open { 1 } else { 0 })),
        _ => Err(method_unsupported("ADODB.Stream", lower)),
    }
}

fn set_ado_stream_member(
    stream: &mut AdoStreamState,
    lower: &str,
    value: Value,
) -> Result<(), ObjectError> {
    match lower {
        "position" => {
            let position = value_to_i64(&value)?;
            if position < 0 || position as usize > stream.data.len() {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream.Position out of range".to_string(),
                });
            }
            stream.position = position as usize;
            Ok(())
        }
        "type" => {
            let stream_type = value_to_i64(&value)?;
            if stream_type != 1 && stream_type != 2 {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream.Type must be 1 (binary) or 2 (text)".to_string(),
                });
            }
            stream.stream_type = stream_type as i32;
            Ok(())
        }
        "charset" => {
            let charset = value_to_string(&value)?.to_ascii_lowercase();
            if !matches!(
                charset.as_str(),
                "utf-8" | "utf8" | "us-ascii" | "ascii" | "unicode" | "utf-16"
            ) {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: format!("ADODB.Stream.Charset '{charset}' is not supported"),
                });
            }
            stream.charset = charset;
            Ok(())
        }
        _ => Err(method_unsupported("ADODB.Stream", lower)),
    }
}

fn call_ado_stream(
    state: &mut ObjectModelState,
    stream: &mut AdoStreamState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("open") => {
            stream.open = true;
            Ok(Value::Empty)
        }
        Some("close") => {
            stream.open = false;
            Ok(Value::Empty)
        }
        Some("writetext") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.WriteText", &["Data", "Options"], 1, args)?;
            let text = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "WriteText requires Data".to_string(),
            })?)?;
            if stream.stream_type == 2 {
                let bytes = encode_ado_text(&stream.charset, &text)?;
                stream.data.extend_from_slice(&bytes);
            } else {
                stream.data.extend_from_slice(text.as_bytes());
            }
            Ok(Value::Empty)
        }
        Some("readtext") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.ReadText", &["NumChars"], 0, args)?;
            let count = bound
                .first()
                .and_then(|value| value.as_ref())
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(-1);
            let decoded = decode_ado_text(&stream.charset, &stream.data);
            let remaining = decoded.get(stream.position..).unwrap_or("");
            let (text, advance) = if count < 0 || count as usize >= remaining.len() {
                (remaining.to_string(), remaining.len())
            } else {
                let count = count as usize;
                let boundary = remaining
                    .char_indices()
                    .map(|(index, _)| index)
                    .find(|index| *index >= count)
                    .unwrap_or(remaining.len());
                (remaining[..boundary].to_string(), boundary)
            };
            stream.position += advance;
            Ok(Value::String(text))
        }
        Some("write") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.Write", &["Buffer"], 1, args)?;
            let value = bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Write requires Buffer".to_string(),
            })?;
            let bytes = match value {
                Value::String(text) => text.as_bytes().to_vec(),
                Value::Array(_) => {
                    let cells = array_to_cells(value)?;
                    let mut bytes = Vec::new();
                    for row in cells {
                        for cell in row {
                            match cell {
                                Value::Byte(byte) => bytes.push(byte),
                                Value::Integer(number) => bytes.push(number as u8),
                                other => {
                                    bytes.push(value_to_i64(&other)? as u8);
                                }
                            }
                        }
                    }
                    bytes
                }
                _ => {
                    return Err(ObjectError::Vba {
                        number: error_number::TYPE_MISMATCH,
                        description: "Write requires a byte array or string".to_string(),
                    });
                }
            };
            if bytes.len() > 1_048_576 {
                return Err(ObjectError::Vba {
                    number: 7,
                    description: "ADODB.Stream payload exceeds 1 MiB".to_string(),
                });
            }
            stream.data.extend_from_slice(&bytes);
            Ok(Value::Empty)
        }
        Some("read") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.Read", &["NumBytes"], 1, args)?;
            let count = bound[0]
                .as_ref()
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(0)
                .max(0) as usize;
            let end = (stream.position + count).min(stream.data.len());
            let slice = stream.data[stream.position..end].to_vec();
            stream.position = end;
            let elements: Vec<Value> = slice.into_iter().map(Value::Byte).collect();
            Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                VbaArray::from_elements(elements, VbaType::Byte),
            ))))
        }
        Some("position" | "size" | "type" | "charset" | "state") => {
            get_ado_stream_member(stream, name.unwrap_or(""))
        }
        Some("savetofile") => {
            let path = arg_string(args, "ADODB.Stream.SaveToFile", &["FileName"], 0)?;
            state
                .write_vfs_file(&path, &stream.data, false)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        Some("loadfromfile") => {
            let path = arg_string(args, "ADODB.Stream.LoadFromFile", &["FileName"], 0)?;
            let data = state.read_vfs_file(&path).map_err(host_error_vba)?;
            stream.data = data;
            stream.position = 0;
            Ok(Value::Empty)
        }
        _ => Err(method_unsupported(
            "ADODB.Stream",
            name.unwrap_or("default"),
        )),
    }
}

fn encode_ado_text(charset: &str, text: &str) -> Result<Vec<u8>, ObjectError> {
    match charset {
        "utf-8" | "utf8" => Ok(text.as_bytes().to_vec()),
        "us-ascii" | "ascii" => {
            if text.is_ascii() {
                Ok(text.as_bytes().to_vec())
            } else {
                Err(ObjectError::Vba {
                    number: 5,
                    description: "text is not representable in US-ASCII".to_string(),
                })
            }
        }
        "unicode" | "utf-16" => {
            let mut bytes = Vec::new();
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            Ok(bytes)
        }
        _ => Err(ObjectError::Vba {
            number: 5,
            description: format!("unsupported charset '{charset}'"),
        }),
    }
}

fn decode_ado_text(charset: &str, data: &[u8]) -> String {
    match charset {
        "unicode" | "utf-16" => {
            let units: Vec<u16> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

fn get_xmlhttp_member(http: &XmlHttpState, lower: &str) -> Result<Value, ObjectError> {
    match lower {
        "readystate" => Ok(Value::Long(if http.status > 0 { 4 } else { 0 })),
        "status" => Ok(Value::Long(i32::from(http.status))),
        "statustext" => Ok(Value::String(if http.status == 0 {
            String::new()
        } else if http.status_text.is_empty() {
            default_status_text(http.status).to_string()
        } else {
            http.status_text.clone()
        })),
        "responsetext" => Ok(Value::String(
            String::from_utf8_lossy(&http.response_body).into_owned(),
        )),
        "responsebody" => Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
            VbaArray::from_elements(
                http.response_body
                    .iter()
                    .map(|byte| Value::Byte(*byte))
                    .collect(),
                VbaType::Byte,
            ),
        )))),
        "responsexml" => Err(ObjectError::unsupported(
            "XMLHTTP.responseXML",
            "XML DOM parsing is not modelled; use responseText",
        )),
        "timeout" => Ok(Value::Long(http.timeout_ms.unwrap_or(0) as i32)),
        _ => Err(method_unsupported("XMLHTTP", lower)),
    }
}

fn set_xmlhttp_member(
    http: &mut XmlHttpState,
    lower: &str,
    value: Value,
) -> Result<(), ObjectError> {
    match lower {
        "timeout" => {
            let timeout = value_to_i64(&value)?;
            if timeout < 0 {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "Timeout must be non-negative".to_string(),
                });
            }
            http.timeout_ms = if timeout == 0 {
                None
            } else {
                Some(timeout as u64)
            };
            Ok(())
        }
        _ => Err(method_unsupported("XMLHTTP", lower)),
    }
}

fn default_status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "",
    }
}

fn call_xmlhttp(
    _state: &mut ObjectModelState,
    http: &mut XmlHttpState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("open") => {
            let bound = bind_args(
                "XMLHTTP.Open",
                &["Method", "Url", "Async", "User", "Password"],
                2,
                args,
            )?;
            let method = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Open requires Method".to_string(),
            })?)?;
            let url = value_to_string(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Open requires Url".to_string(),
            })?)?;
            if let Some(async_flag) = bound[2].as_ref() {
                let _ = value_truthy(async_flag)?;
                // Synchronous execution is emulated by suspending capability
                // requests; async flag is accepted for parity.
            }
            if bound[3].is_some() || bound[4].is_some() {
                return Err(ObjectError::Denied {
                    code: "vba.sandbox.credentials_blocked",
                    construct: "XMLHTTP.Open User/Password".to_string(),
                    detail: "embedded credentials are blocked by the sandbox; host transport manages auth".to_string(),
                });
            }
            http.method = method.to_ascii_uppercase();
            http.url = url;
            Ok(Value::Empty)
        }
        Some("setrequestheader") => {
            let bound = bind_args("XMLHTTP.setRequestHeader", &["Header", "Value"], 2, args)?;
            let header = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "setRequestHeader requires Header".to_string(),
            })?)?;
            let value = value_to_string(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "setRequestHeader requires Value".to_string(),
            })?)?;
            if http.headers.len() >= crate::capability::MAX_HTTP_HEADERS
                && !http
                    .headers
                    .keys()
                    .any(|existing| existing.eq_ignore_ascii_case(&header))
            {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "too many request headers".to_string(),
                });
            }
            http.headers.insert(header, value);
            Ok(Value::Empty)
        }
        Some("send") => {
            // Intercepted by the interpreter so the request can suspend.
            Err(ObjectError::Unsupported {
                code: "vba.object.xmlhttp_requires_interpreter",
                feature: "XMLHTTP.send".to_string(),
                detail: "XMLHTTP.send must be dispatched through the network capability bridge"
                    .to_string(),
            })
        }
        Some("abort") => {
            http.response_body.clear();
            http.status = 0;
            Ok(Value::Empty)
        }
        Some("getresponseheader") => {
            let header = arg_string(args, "getResponseHeader", &["Header"], 0)?;
            let value = http
                .response_headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&header))
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            Ok(Value::String(value))
        }
        Some("getallresponseheaders") => {
            let mut text = String::new();
            for (name, value) in &http.response_headers {
                text.push_str(name);
                text.push_str(": ");
                text.push_str(value);
                text.push_str("\r\n");
            }
            Ok(Value::String(text))
        }
        Some("waitforsponse") => Ok(Value::Empty),
        Some("setoption") => Ok(Value::Empty),
        Some(other) => Err(method_unsupported("XMLHTTP", other)),
        None => Err(method_unsupported("XMLHTTP", "default")),
    }
}

fn call_clipboard_object(
    _state: &mut ObjectModelState,
    name: Option<&str>,
    _args: &[CallArg],
) -> Result<Value, ObjectError> {
    // Clipboard capability calls are dispatched by the interpreter (they may
    // suspend on host response). Direct host-object dispatch is unsupported.
    Err(ObjectError::Unsupported {
        code: "vba.object.clipboard_requires_interpreter",
        feature: format!("Clipboard.{}", name.unwrap_or("default")),
        detail: "clipboard operations must be dispatched through the capability bridge".to_string(),
    })
}

fn get_form_member(
    state: &mut ObjectModelState,
    form: &str,
    name: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let definition = state.form(form).cloned().ok_or_else(|| ObjectError::Vba {
        number: 9,
        description: format!("form '{form}' not found"),
    })?;
    match lower {
        "name" => Ok(Value::String(definition.name.clone())),
        "caption" => Ok(Value::String(definition.spec.title.clone())),
        "visible" => Ok(Value::Bool(
            state
                .form_state(form)
                .map(|state| state.visible)
                .unwrap_or(false),
        )),
        _ => {
            // Control value access: `Form.ControlName` or `Form.ControlName.Value`.
            if let Some(field) = definition.spec.field(name) {
                let value = state
                    .form_state(form)
                    .and_then(|state| state.values.get(&field.name).cloned())
                    .or_else(|| field.default_value.clone())
                    .unwrap_or_default();
                return Ok(Value::String(value));
            }
            if let Some(control) = definition
                .controls
                .iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
            {
                let value = control
                    .properties
                    .get("text")
                    .or_else(|| control.properties.get("caption"))
                    .cloned()
                    .unwrap_or_default();
                return Ok(Value::String(value));
            }
            Err(ObjectError::Vba {
                number: 9,
                description: format!("form '{form}' has no member '{name}'"),
            })
        }
    }
}

fn set_form_member(
    state: &mut ObjectModelState,
    form: &str,
    name: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let definition = state.form(form).cloned().ok_or_else(|| ObjectError::Vba {
        number: 9,
        description: format!("form '{form}' not found"),
    })?;
    let lower = name.to_ascii_lowercase();
    if lower == "visible" {
        let flag = value_truthy(value)?;
        state.form_state_mut(form).visible = flag;
        return Ok(());
    }
    if lower == "caption" {
        let _ = value;
        return Err(ObjectError::unsupported(
            "Form.caption",
            "form caption is read-only after the designer is parsed",
        ));
    }
    if let Some(field) = definition.spec.field(name) {
        let text = value_to_string(value)?;
        state
            .form_state_mut(form)
            .values
            .insert(field.name.clone(), text);
        return Ok(());
    }
    if definition
        .controls
        .iter()
        .any(|control| control.name.eq_ignore_ascii_case(name))
    {
        let text = value_to_string(value)?;
        state
            .form_state_mut(form)
            .values
            .insert(name.to_string(), text);
        return Ok(());
    }
    Err(ObjectError::Vba {
        number: 9,
        description: format!("form '{form}' has no control '{name}'"),
    })
}

fn call_form_method(
    state: &mut ObjectModelState,
    form: &str,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let method = name.unwrap_or("show");
    match method.to_ascii_lowercase().as_str() {
        "show" => Err(ObjectError::Unsupported {
            code: "vba.object.form_show_requires_interpreter",
            feature: format!("{form}.Show"),
            detail: "form Show must be dispatched through the capability bridge".to_string(),
        }),
        "hide" => {
            state.form_state_mut(form).visible = false;
            Ok(Value::Empty)
        }
        "controls" => {
            let definition = state.form(form).cloned().ok_or_else(|| ObjectError::Vba {
                number: 9,
                description: format!("form '{form}' not found"),
            })?;
            if args.is_empty() {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "Controls requires a control name".to_string(),
                });
            }
            let name = arg_string(args, "Controls", &["Name"], 0)?;
            let _ = definition;
            let value = state
                .form_state(form)
                .and_then(|state| {
                    state
                        .values
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(&name))
                        .map(|(_, value)| value.clone())
                })
                .unwrap_or_default();
            Ok(Value::String(value))
        }
        other => Err(method_unsupported("Form", other)),
    }
}

// ---------------------------------------------------------------------------
// Host object iteration (For Each) and default-member assignment support
// ---------------------------------------------------------------------------

/// Collects iterable items for `For Each` over host collections.
///
/// # Errors
///
/// Returns [`ObjectError`] when the host object is not iterable.
pub fn collect_items(
    state: &mut ObjectModelState,
    object: &HostObject,
) -> Result<Vec<Value>, ObjectError> {
    let HostObject::Collection { kind, .. } = object else {
        return Err(ObjectError::unsupported(
            "For Each",
            "object is not iterable; only collection objects are supported",
        ));
    };
    let length = collection_len(state, object)?;
    let mut items = Vec::with_capacity(length);
    for index in 1..=length {
        let value = collection_item(state, object, *kind, &Value::Long(index as i32))?;
        items.push(value);
    }
    Ok(items)
}

/// Writes to a default indexed member (`dict(key) = value`, `names(name).RefersTo = ...`).
///
/// # Errors
///
/// Returns [`ObjectError`] for unsupported indexed writes, including VBA
/// structural/collection writes that need missing host APIs.
pub fn set_default_indexed(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    args: &[CallArg],
    value: Value,
) -> Result<(), ObjectError> {
    match object {
        HostObject::Dictionary(dictionary) => {
            if args.len() != 1 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "Dictionary index assignment requires one key".to_string(),
                });
            }
            let key = value_to_string(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "Dictionary key omitted".to_string(),
            })?)?;
            if let Some(index) = dictionary.position(&key) {
                dictionary.entries[index].1 = value;
            } else {
                if dictionary.entries.len() >= dictionary.max_entries {
                    return Err(ObjectError::Vba {
                        number: 7,
                        description: format!(
                            "Dictionary entry limit {} exceeded",
                            dictionary.max_entries
                        ),
                    });
                }
                dictionary.entries.push((key, value));
            }
            Ok(())
        }
        HostObject::Range(range) => {
            if args.len() == 2 {
                let row =
                    value_to_i64(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "row omitted".to_string(),
                    })?)?;
                let col =
                    value_to_i64(args[1].value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "column omitted".to_string(),
                    })?)?;
                let primary = range.primary();
                let addr = cell_from_row_col(
                    i64::from(primary.top_left().row()) + row - 1,
                    i64::from(primary.top_left().col()) + col - 1,
                )?;
                let cell = RangeRef::single(teburu_core::CellRef::new(addr));
                return write_range_values(state, &range.sheet, cell, &value);
            }
            write_range_values(state, &range.sheet, range.primary(), &value)
        }
        HostObject::Worksheet { name } => {
            // `Sheets(name).Range(...) =` is not an indexed write; reject.
            Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: format!("worksheet '{name}' does not support indexed assignment"),
            })
        }
        HostObject::Name { name } => {
            let name = name.clone();
            if args.is_empty() {
                return Err(ObjectError::Vba {
                    number: error_number::OBJECT_REQUIRED,
                    description: format!("Name '{name}' does not support indexed assignment"),
                });
            }
            Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: format!("Name '{name}' does not support indexed assignment"),
            })
        }
        HostObject::Form { name } => {
            let form = name.clone();
            if args.len() != 1 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "form control assignment requires one control name".to_string(),
                });
            }
            let control =
                value_to_string(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                    number: error_number::INVALID_CALL,
                    description: "control name omitted".to_string(),
                })?)?;
            let text = value_to_string(&value)?;
            if state
                .form(&form)
                .and_then(|definition| definition.spec.field(&control))
                .is_none()
            {
                return Err(ObjectError::Vba {
                    number: 9,
                    description: format!("form '{form}' has no control '{control}'"),
                });
            }
            state.form_state_mut(&form).values.insert(control, text);
            Ok(())
        }
        _ => Err(ObjectError::unsupported(
            "indexed assignment",
            "indexed/default-member assignment is not supported on this object",
        )),
    }
}

impl ObjectModelState {
    /// Reads a VFS file through the optional embedded VFS hook used by
    /// `ADODB.Stream.LoadFromFile`.
    fn read_vfs_file(&mut self, path: &str) -> Result<Vec<u8>, HostError> {
        let _ = path;
        Err(HostError::Unsupported(
            "ADODB.Stream.LoadFromFile requires the VFS bridge".to_string(),
        ))
    }

    /// Writes a VFS file through the optional embedded VFS hook used by
    /// `ADODB.Stream.SaveToFile`.
    fn write_vfs_file(&mut self, path: &str, data: &[u8], append: bool) -> Result<(), HostError> {
        let _ = (path, data, append);
        Err(HostError::Unsupported(
            "ADODB.Stream.SaveToFile requires the VFS bridge".to_string(),
        ))
    }
}
