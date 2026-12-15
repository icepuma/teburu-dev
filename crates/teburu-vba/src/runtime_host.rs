//! Calculation/document-backed [`WorkbookHost`] bridge for VBA macros.
//!
//! [`RuntimeWorkbookHost`] implements the VBA object-model host contract on
//! top of a lossless [`WorkbookDocument`] plus the deterministic
//! `teburu-calc` evaluator. Cell reads/writes, formulas, clears, names, and
//! tables flow through the document's normal mutation API (lossless edit
//! guardrails, revision tracking, atomic batches), while evaluation,
//! `Evaluate`, `WorksheetFunction`, and recalculation use `teburu-calc`.
//!
//! # Fail-closed boundaries
//!
//! V3 metadata that the core document cannot persist/emit losslessly
//! (formatting, validation, conditional formatting, comments, protection,
//! document properties, windows, shapes/charts, scoped/hidden names, table
//! mutations) returns [`HostError::Unrepresentable`] and surfaces as the typed
//! VBA diagnostic `vba.object.unrepresentable`; edits are never silently
//! dropped. Structural sheet/row/column edits remain unsupported until F3.
//! `vbaProject.bin` is never touched by this bridge.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use teburu_calc::{
    Evaluator, FunctionRegistry, MockEnvironment, Value as CalcValue, WorkbookEvaluation,
    WorkbookEvaluator,
};
use teburu_core::document::{DocumentError, WorkbookDocument};
use teburu_core::{
    CellAddr, CellEdit, CellValue, DocumentEdit, ExcelError, Formula, RangeRef, SheetId,
};

use crate::object_model::{
    BorderFormat, CellSnapshot, ChartInfo, CommentInfo, ConditionalFormatRule, FontFormat,
    HostError, InteriorFormat, MAX_BRIDGE_RANGE_CELLS, NameInfo, ObjectEffect, ShapeInfo,
    TableColumnInfo, TableInfo, ValidationRule, WindowInfo, WorkbookHost,
};

/// Snapshot saved by [`RuntimeWorkbookHost::checkpoint`].
#[derive(Debug, Clone)]
struct HostSnapshot {
    document: WorkbookDocument,
    effects_len: usize,
    revision: u64,
    overlays: BTreeMap<(SheetId, CellAddr), CalcValue>,
    cached_values: BTreeMap<(SheetId, CellAddr), CellValue>,
    evaluation: Option<WorkbookEvaluation>,
    recalc_generation: u64,
}

/// Lossless document and calculation backed VBA workbook host.
#[derive(Debug, Clone)]
pub struct RuntimeWorkbookHost {
    document: WorkbookDocument,
    active_sheet: String,
    enable_events: bool,
    calculation_mode: String,
    revision: u64,
    recalc_generation: u64,
    effects: Vec<ObjectEffect>,
    overlays: BTreeMap<(SheetId, CellAddr), CalcValue>,
    cached_values: BTreeMap<(SheetId, CellAddr), CellValue>,
    edited_cells: BTreeSet<(SheetId, CellAddr)>,
    evaluation: Option<WorkbookEvaluation>,
    snapshots: RefCell<BTreeMap<u64, HostSnapshot>>,
}

impl RuntimeWorkbookHost {
    /// Creates a host over `document` with automatic calculation, events
    /// enabled, and no runtime input overlays.
    #[must_use]
    pub fn new(document: WorkbookDocument) -> Self {
        let active_sheet = document
            .workbook()
            .sheets()
            .first()
            .map(|sheet| sheet.name().as_str().to_string())
            .unwrap_or_default();
        let calculation_mode = document
            .workbook()
            .calc_settings()
            .mode()
            .as_str()
            .to_string();
        let revision = document.revision().get();
        Self {
            document,
            active_sheet,
            enable_events: true,
            calculation_mode,
            revision,
            recalc_generation: 0,
            effects: Vec::new(),
            overlays: BTreeMap::new(),
            cached_values: BTreeMap::new(),
            edited_cells: BTreeSet::new(),
            evaluation: None,
            snapshots: RefCell::new(BTreeMap::new()),
        }
    }

    /// Replaces the cell overlays visible to macro reads and recalculation
    /// (normally the runtime's named/direct input overlays).
    #[must_use]
    pub fn with_overlays(mut self, overlays: BTreeMap<(SheetId, CellAddr), CalcValue>) -> Self {
        self.overlays = overlays;
        self
    }

    /// Replaces the runtime input overlays on this host.
    pub fn replace_overlays(&mut self, overlays: BTreeMap<(SheetId, CellAddr), CalcValue>) {
        self.overlays = overlays;
        self.edited_cells.clear();
        self.cached_values.clear();
        self.evaluation = None;
    }

    /// Replaces runtime-evaluated cell values visible to macro reads.
    pub fn replace_cached_values(&mut self, values: BTreeMap<(SheetId, CellAddr), CellValue>) {
        self.cached_values = values;
    }

    /// Returns the runtime-evaluated cell values currently installed.
    #[must_use]
    pub const fn cached_values(&self) -> &BTreeMap<(SheetId, CellAddr), CellValue> {
        &self.cached_values
    }

    /// Returns the working document.
    #[must_use]
    pub const fn document(&self) -> &WorkbookDocument {
        &self.document
    }

    /// Consumes the host and returns the working document.
    #[must_use]
    pub fn into_document(self) -> WorkbookDocument {
        self.document
    }

    /// Returns recorded deterministic edit effects.
    #[must_use]
    pub fn effect_log(&self) -> &[ObjectEffect] {
        &self.effects
    }

    /// Returns the recalculation generation counter.
    #[must_use]
    pub const fn recalc_generation(&self) -> u64 {
        self.recalc_generation
    }

    /// Returns the runtime input overlays currently installed on this host.
    #[must_use]
    pub const fn overlays(&self) -> &BTreeMap<(SheetId, CellAddr), CalcValue> {
        &self.overlays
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

    fn record_effect(&mut self, kind: &str, target: String, detail: String) {
        self.effects.push(ObjectEffect {
            kind: kind.to_string(),
            target,
            detail,
        });
    }

    fn document_error(error: DocumentError) -> HostError {
        match error {
            DocumentError::UnknownSheet { sheet } => HostError::UnknownSheet(sheet.to_string()),
            DocumentError::InvalidCellAddress { address, .. } => {
                HostError::InvalidReference(format!("cell address '{address}' is invalid"))
            }
            DocumentError::InvalidFormula { reason } => {
                HostError::InvalidArgument(reason.to_string())
            }
            DocumentError::UnsupportedEdit { reason } => HostError::EditBlocked(reason),
            DocumentError::UnsupportedStructuralChange { operation } => HostError::Unsupported(
                format!("structural change '{operation}' is unsupported until F3"),
            ),
            DocumentError::ResourceLimitExceeded {
                limit,
                actual,
                maximum,
            } => HostError::EditBlocked(format!(
                "resource limit '{limit}' exceeded: {actual} > {maximum}"
            )),
            DocumentError::RevisionOverflow => {
                HostError::EditBlocked("document revision overflowed".to_string())
            }
            DocumentError::Workbook(error) => {
                HostError::EditBlocked(format!("workbook invariant failed: {error}"))
            }
            DocumentError::Limit(error) => HostError::InvalidArgument(error.to_string()),
            DocumentError::FormulaTooLong { .. } => HostError::InvalidArgument(error.to_string()),
            DocumentError::WorkbookProtected { .. }
            | DocumentError::SpillOwnedCell { .. }
            | DocumentError::SharedFormulaConflict { .. } => {
                HostError::EditBlocked(error.to_string())
            }
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "used directly as a map_err adapter over owned error values"
    )]
    fn calc_error(error: teburu_calc::EvalError) -> HostError {
        HostError::Evaluation(error.to_string())
    }

    fn overlay_value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<CellValue> {
        if self.edited_cells.contains(&(sheet_id.clone(), addr)) {
            return None;
        }
        self.overlays
            .get(&(sheet_id.clone(), addr))
            .map(calc_value_to_cell_value)
    }

    fn evaluated_value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<CellValue> {
        self.evaluation
            .as_ref()
            .and_then(|evaluation| evaluation.cell_value(sheet_id, addr))
            .map(calc_value_to_cell_value)
            .or_else(|| self.cached_values.get(&(sheet_id.clone(), addr)).cloned())
    }

    fn mark_cells_edited<'a>(
        &mut self,
        sheet_id: &SheetId,
        cells: impl IntoIterator<Item = &'a CellAddr>,
    ) {
        for addr in cells {
            let key = (sheet_id.clone(), *addr);
            self.edited_cells.insert(key.clone());
            self.overlays.remove(&key);
            self.cached_values.remove(&key);
        }
    }

    fn maybe_auto_recalc(&mut self) -> Result<(), HostError> {
        if self.calculation_mode != "manual" {
            let _ = self.recalculate_internal()?;
        }
        Ok(())
    }

    fn recalculate_internal(&mut self) -> Result<u64, HostError> {
        let registry = FunctionRegistry::with_builtins();
        let mut environment = MockEnvironment::default();
        let limits = self.document.limits().clone();
        let evaluation = {
            let mut evaluator = WorkbookEvaluator::new(
                self.document.workbook(),
                &registry,
                &mut environment,
                &limits,
            );
            evaluator.set_overlays(self.overlays.clone());
            evaluator.evaluate_all().map_err(Self::calc_error)?
        };
        self.evaluation = Some(evaluation);
        self.cached_values.clear();
        self.recalc_generation = self.recalc_generation.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
        Ok(self.recalc_generation)
    }

    fn apply_atomic_edits(
        &mut self,
        sheet: &str,
        sheet_id: &SheetId,
        edits: &[(CellAddr, DocumentEdit)],
        effect_kind: &str,
        effect_target: String,
    ) -> Result<(), HostError> {
        if edits.is_empty() {
            return Ok(());
        }
        let document_edits: Vec<DocumentEdit> = edits
            .iter()
            .map(|(_, edit)| DocumentEdit {
                sheet: sheet_id.clone(),
                addr: edit.addr,
                edit: edit.edit.clone(),
            })
            .collect();
        let applied = self
            .document
            .apply_edits(document_edits)
            .map_err(Self::document_error)?;
        if applied.applied > 0 {
            let addresses: Vec<CellAddr> = edits.iter().map(|(addr, _)| *addr).collect();
            self.mark_cells_edited(sheet_id, addresses.iter());
            self.revision = self.revision.saturating_add(1);
            self.record_effect(
                effect_kind,
                effect_target,
                format!(
                    "applied={} unchanged={}",
                    applied.applied, applied.unchanged
                ),
            );
            self.maybe_auto_recalc()?;
        }
        let _ = sheet;
        Ok(())
    }

    fn evaluate_expression(&mut self, expression: &str) -> Result<CellValue, HostError> {
        let (sheet_id, _) = self.sheet_id_and_name(&self.active_sheet.clone())?;
        let trimmed = expression.trim();
        if trimmed.is_empty() {
            return Err(HostError::InvalidArgument(
                "Evaluate requires a non-empty expression".to_string(),
            ));
        }
        let raw = if trimmed.starts_with('=') {
            trimmed.to_string()
        } else {
            format!("={trimmed}")
        };
        let registry = FunctionRegistry::with_builtins();
        let mut environment = MockEnvironment::default();
        let limits = self.document.limits().clone();
        let mut evaluator = Evaluator::new(
            self.document.workbook(),
            &registry,
            &mut environment,
            &limits,
        );
        evaluator.set_overlays(self.overlays.clone());
        let evaluation = evaluator
            .evaluate_formula(&sheet_id, &raw)
            .map_err(Self::calc_error)?;
        Ok(calc_value_to_cell_value(&evaluation.value))
    }

    fn call_function(&mut self, name: &str, args: &[CellValue]) -> Result<CellValue, HostError> {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || !trimmed
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
            || !trimmed
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
        {
            return Err(HostError::InvalidArgument(format!(
                "invalid worksheet function name '{name}'"
            )));
        }
        let upper = trimmed.to_ascii_uppercase();
        if !FunctionRegistry::with_builtins().contains(&upper) {
            return Err(HostError::Unsupported(format!(
                "worksheet function '{name}' is not available in the deterministic bridge"
            )));
        }
        for arg in args {
            if let CellValue::Error(error) = arg {
                return Ok(CellValue::Error(*error));
            }
        }
        let mut formula = format!("={upper}(");
        for (index, arg) in args.iter().enumerate() {
            if index > 0 {
                formula.push(',');
            }
            formula.push_str(&formula_literal(arg)?);
        }
        formula.push(')');
        self.evaluate_expression(&formula)
    }
}

/// Converts a calculation value into a core cell scalar value (arrays use the
/// top-left element; non-scalar runtime-only values become `#VALUE!`).
#[must_use]
pub fn calc_value_to_cell_value(value: &CalcValue) -> CellValue {
    match value {
        CalcValue::Empty | CalcValue::Missing => CellValue::Empty,
        CalcValue::Number(number) => {
            CellValue::number(*number).unwrap_or(CellValue::Error(ExcelError::Num))
        }
        CalcValue::Text(text) => CellValue::Text(text.clone()),
        CalcValue::Bool(flag) => CellValue::Bool(*flag),
        CalcValue::Error(error) => CellValue::Error(*error),
        CalcValue::Array(array) => array
            .get(0, 0)
            .map_or(CellValue::Empty, calc_value_to_cell_value),
        CalcValue::Reference(_) | CalcValue::Lambda(_) => CellValue::Error(ExcelError::Value),
    }
}

fn formula_literal(value: &CellValue) -> Result<String, HostError> {
    match value {
        CellValue::Empty => Ok("".to_string()),
        CellValue::Number(number) => {
            if number.is_finite() {
                Ok(format!("{number}"))
            } else {
                Err(HostError::InvalidArgument(
                    "non-finite number in worksheet-function argument".to_string(),
                ))
            }
        }
        CellValue::Text(text) => Ok(format!("\"{}\"", text.replace('"', "\"\""))),
        CellValue::Bool(flag) => Ok(if *flag { "TRUE" } else { "FALSE" }.to_string()),
        CellValue::Error(error) => Err(HostError::Evaluation(format!(
            "cannot build a formula literal for error {error:?}"
        ))),
    }
}

impl WorkbookHost for RuntimeWorkbookHost {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(self.clone())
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
        Ok(self.document.workbook().sheet(&id).map_or_else(
            || "visible".to_string(),
            |sheet| sheet.visibility().as_str().to_string(),
        ))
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
        let (sheet_id, _) = self.sheet_id_and_name(sheet)?;
        if let Some(value) = self.overlay_value(&sheet_id, addr) {
            return Ok(Some(CellSnapshot {
                value,
                formula: None,
            }));
        }
        let stored = self.document.cell(&sheet_id, addr);
        if let Some(formula) = stored.and_then(|cell| cell.formula()) {
            let value = self
                .evaluated_value(&sheet_id, addr)
                .or_else(|| formula.cached_value().cloned())
                .unwrap_or(CellValue::Empty);
            return Ok(Some(CellSnapshot {
                value,
                formula: Some(formula.raw_text().to_string()),
            }));
        }
        if let Some(value) = self.evaluated_value(&sheet_id, addr) {
            return Ok(Some(CellSnapshot {
                value,
                formula: None,
            }));
        }
        Ok(stored.map(|cell| CellSnapshot {
            value: cell.value().cloned().unwrap_or(CellValue::Empty),
            formula: None,
        }))
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let (sheet_id, sheet_name) = self.sheet_id_and_name(sheet)?;
        let mut edits = Vec::new();
        let mut count: u64 = 0;
        let mut last = start;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let row = start
                    .row()
                    .checked_add(u32::try_from(row_offset).map_err(|_| {
                        HostError::InvalidReference("row offset overflow".to_string())
                    })?)
                    .ok_or_else(|| {
                        HostError::InvalidReference("row coordinate overflow".to_string())
                    })?;
                let col = start
                    .col()
                    .checked_add(u32::try_from(col_offset).map_err(|_| {
                        HostError::InvalidReference("column offset overflow".to_string())
                    })?)
                    .ok_or_else(|| {
                        HostError::InvalidReference("column coordinate overflow".to_string())
                    })?;
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                count = count.saturating_add(1);
                if count > MAX_BRIDGE_RANGE_CELLS {
                    return Err(HostError::RangeTooLarge {
                        cells: count,
                        limit: MAX_BRIDGE_RANGE_CELLS,
                    });
                }
                let edit = if matches!(value, CellValue::Empty) {
                    CellEdit::Clear
                } else {
                    CellEdit::SetValue(value.clone())
                };
                edits.push((
                    addr,
                    DocumentEdit {
                        sheet: sheet_id.clone(),
                        addr,
                        edit,
                    },
                ));
                last = addr;
            }
        }
        let target = format!("{sheet_name}!{}:{last}", start.to_a1());
        self.apply_atomic_edits(sheet, &sheet_id, &edits, "cells.set", target)
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let (sheet_id, sheet_name) = self.sheet_id_and_name(sheet)?;
        let mut edits = Vec::new();
        let mut count: u64 = 0;
        let mut last = start;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let row = start
                    .row()
                    .checked_add(u32::try_from(row_offset).map_err(|_| {
                        HostError::InvalidReference("row offset overflow".to_string())
                    })?)
                    .ok_or_else(|| {
                        HostError::InvalidReference("row coordinate overflow".to_string())
                    })?;
                let col = start
                    .col()
                    .checked_add(u32::try_from(col_offset).map_err(|_| {
                        HostError::InvalidReference("column offset overflow".to_string())
                    })?)
                    .ok_or_else(|| {
                        HostError::InvalidReference("column coordinate overflow".to_string())
                    })?;
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                count = count.saturating_add(1);
                if count > MAX_BRIDGE_RANGE_CELLS {
                    return Err(HostError::RangeTooLarge {
                        cells: count,
                        limit: MAX_BRIDGE_RANGE_CELLS,
                    });
                }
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
                edits.push((
                    addr,
                    DocumentEdit {
                        sheet: sheet_id.clone(),
                        addr,
                        edit,
                    },
                ));
                last = addr;
            }
        }
        let target = format!("{sheet_name}!{}:{last}", start.to_a1());
        self.apply_atomic_edits(sheet, &sheet_id, &edits, "cells.formula", target)
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        if clear_formats {
            // Formatting metadata is not persisted by the document host;
            // ClearContents-style content clearing is representable, full
            // Clear with format metadata fails closed.
            return Err(HostError::Unrepresentable(format!(
                "clearing formatting metadata on {sheet}!{range} is not represented by the document host"
            )));
        }
        let (sheet_id, sheet_name) = self.sheet_id_and_name(sheet)?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let mut edits = Vec::new();
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                edits.push((
                    addr,
                    DocumentEdit {
                        sheet: sheet_id.clone(),
                        addr,
                        edit: CellEdit::Clear,
                    },
                ));
            }
        }
        self.apply_atomic_edits(
            sheet,
            &sheet_id,
            &edits,
            "cells.clear",
            format!("{sheet_name}!{range}"),
        )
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
        let _ = (name, refers_to);
        Err(HostError::Unrepresentable(
            "defined-name mutation is not persistable through the lossless document bridge"
                .to_string(),
        ))
    }

    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        let _ = name;
        Err(HostError::Unrepresentable(
            "defined-name deletion is not persistable through the lossless document bridge"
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

    fn evaluate(&mut self, expression: &str) -> Result<CellValue, HostError> {
        self.evaluate_expression(expression)
    }

    fn worksheet_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        self.call_function(name, args)
    }

    fn recalculate(&mut self) -> Result<u64, HostError> {
        self.recalculate_internal()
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
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self
            .document
            .workbook()
            .sheet(&id)
            .and_then(|sheet| sheet.data().bounds())
            .map(|bounds| (bounds.top_left(), bounds.bottom_right())))
    }

    fn effects(&self) -> Vec<ObjectEffect> {
        self.effects.clone()
    }

    fn interior(&self, sheet: &str, range: RangeRef) -> Result<InteriorFormat, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "interior formatting is not persisted by the document host".to_string(),
        ))
    }

    fn set_interior(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &InteriorFormat,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, format);
        Err(HostError::Unrepresentable(
            "interior formatting is not persisted by the document host".to_string(),
        ))
    }

    fn font(&self, sheet: &str, range: RangeRef) -> Result<FontFormat, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "font formatting is not persisted by the document host".to_string(),
        ))
    }

    fn set_font(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &FontFormat,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, format);
        Err(HostError::Unrepresentable(
            "font formatting is not persisted by the document host".to_string(),
        ))
    }

    fn border(&self, sheet: &str, range: RangeRef, edge: i32) -> Result<BorderFormat, HostError> {
        let _ = (sheet, range, edge);
        Err(HostError::Unrepresentable(
            "border formatting is not persisted by the document host".to_string(),
        ))
    }

    fn set_border(
        &mut self,
        sheet: &str,
        range: RangeRef,
        edge: i32,
        format: &BorderFormat,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, edge, format);
        Err(HostError::Unrepresentable(
            "border formatting is not persisted by the document host".to_string(),
        ))
    }

    fn number_format(&self, sheet: &str, range: RangeRef) -> Result<String, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "number formats are not persisted by the document host".to_string(),
        ))
    }

    fn set_number_format(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &str,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, format);
        Err(HostError::Unrepresentable(
            "number formats are not persisted by the document host".to_string(),
        ))
    }

    fn validation(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Option<ValidationRule>, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "validation rules are not persisted by the document host".to_string(),
        ))
    }

    fn set_validation(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rule: &ValidationRule,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, rule);
        Err(HostError::Unrepresentable(
            "validation rules are not persisted by the document host".to_string(),
        ))
    }

    fn delete_validation(&mut self, sheet: &str, range: RangeRef) -> Result<(), HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "validation rules are not persisted by the document host".to_string(),
        ))
    }

    fn format_conditions(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Vec<ConditionalFormatRule>, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "conditional formatting is not persisted by the document host".to_string(),
        ))
    }

    fn set_format_conditions(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rules: &[ConditionalFormatRule],
    ) -> Result<(), HostError> {
        let _ = (sheet, range, rules);
        Err(HostError::Unrepresentable(
            "conditional formatting is not persisted by the document host".to_string(),
        ))
    }

    fn comment(&self, sheet: &str, addr: CellAddr) -> Result<Option<CommentInfo>, HostError> {
        let _ = (sheet, addr);
        Err(HostError::Unrepresentable(
            "comments/notes are not persisted by the document host".to_string(),
        ))
    }

    fn set_comment(
        &mut self,
        sheet: &str,
        addr: CellAddr,
        comment: &CommentInfo,
    ) -> Result<(), HostError> {
        let _ = (sheet, addr, comment);
        Err(HostError::Unrepresentable(
            "comments/notes are not persisted by the document host".to_string(),
        ))
    }

    fn delete_comment(&mut self, sheet: &str, addr: CellAddr) -> Result<(), HostError> {
        let _ = (sheet, addr);
        Err(HostError::Unrepresentable(
            "comments/notes are not persisted by the document host".to_string(),
        ))
    }

    fn shapes(&self, sheet: &str) -> Result<Vec<ShapeInfo>, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "shape metadata is not persisted by the document host".to_string(),
        ))
    }

    fn charts(&self, sheet: &str) -> Result<Vec<ChartInfo>, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "chart metadata is not persisted by the document host".to_string(),
        ))
    }

    fn windows(&self) -> Result<Vec<WindowInfo>, HostError> {
        Err(HostError::Unrepresentable(
            "window metadata is not persisted by the document host".to_string(),
        ))
    }

    fn checkpoint(&self) -> Result<u64, HostError> {
        let snapshot = HostSnapshot {
            document: self.document.clone(),
            effects_len: self.effects.len(),
            revision: self.revision,
            overlays: self.overlays.clone(),
            cached_values: self.cached_values.clone(),
            evaluation: self.evaluation.clone(),
            recalc_generation: self.recalc_generation,
        };
        self.snapshots.borrow_mut().insert(self.revision, snapshot);
        Ok(self.revision)
    }

    fn rollback(&mut self, checkpoint: u64) -> Result<(), HostError> {
        if checkpoint == self.revision {
            return Ok(());
        }
        let snapshot = self
            .snapshots
            .borrow()
            .get(&checkpoint)
            .cloned()
            .ok_or_else(|| {
                HostError::Unsupported(format!(
                    "checkpoint {checkpoint} is not available on the document host"
                ))
            })?;
        self.document = snapshot.document;
        self.effects.truncate(snapshot.effects_len);
        self.revision = snapshot.revision;
        self.overlays = snapshot.overlays;
        self.cached_values = snapshot.cached_values;
        self.evaluation = snapshot.evaluation;
        self.recalc_generation = snapshot.recalc_generation;
        self.edited_cells.clear();
        Ok(())
    }

    fn document_snapshot(&self) -> Option<WorkbookDocument> {
        Some(self.document.clone())
    }

    fn reload_document(&mut self, document: WorkbookDocument) -> Result<(), HostError> {
        let active_ok = document
            .workbook()
            .sheets()
            .iter()
            .any(|sheet| sheet.name().as_str() == self.active_sheet);
        if !active_ok {
            self.active_sheet = document
                .workbook()
                .sheets()
                .first()
                .map(|sheet| sheet.name().as_str().to_string())
                .unwrap_or_default();
        }
        let calculation_mode = document
            .workbook()
            .calc_settings()
            .mode()
            .as_str()
            .to_string();
        self.document = document;
        self.calculation_mode = calculation_mode;
        self.revision = self.document.revision().get();
        self.recalc_generation = 0;
        self.effects.clear();
        self.overlays.clear();
        self.cached_values.clear();
        self.edited_cells.clear();
        self.evaluation = None;
        self.snapshots.borrow_mut().clear();
        Ok(())
    }

    fn set_overlays(&mut self, overlays: BTreeMap<(SheetId, CellAddr), CalcValue>) {
        self.replace_overlays(overlays);
    }

    fn set_cached_values(&mut self, values: BTreeMap<(SheetId, CellAddr), CellValue>) {
        self.replace_cached_values(values);
    }
}
