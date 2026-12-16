//! Bound-IR and formula evaluator.
//!
//! [`Evaluator`] evaluates [`BoundFormula`] IR in a cell context using a
//! metadata-driven [`FunctionRegistry`], injected [`CalcEnvironment`], and
//! shared [`Limits`]. It resolves worksheet references, defined names, tables,
//! and formula cells recursively with memoization and cycle detection.
//!
//! # Behavior summary
//!
//! - Formula cells are evaluated recursively on demand and memoized in
//!   deterministic order. Circular cell/name dependencies return `#REF!` plus a
//!   `TB-CALC-CYCLE` diagnostic (documented best-effort; Excel's non-iterative
//!   display behavior is not used as an oracle).
//! - Unknown functions return `#NAME?` plus `TB-CALC-FUNCTION-UNKNOWN`.
//!   Wrong arity returns `#VALUE!` plus `TB-CALC-FUNCTION-ARITY`.
//! - Opaque bound formulas (parse error, data table, untranslatable shared
//!   formula) return `#VALUE!` with the binder diagnostics preserved.
//! - Fuel exhaustion, array-size overruns, and recursion limits return typed
//!   [`EvalError`] values rather than Excel errors.
//! - External references are never followed and evaluate to `#REF!` with an
//!   unsupported diagnostic. Links to a missing/unresolved sheet, range, table,
//!   or name evaluate to `#REF!` / `#NAME?` as appropriate.
//! - `LET`/`LAMBDA` are evaluated as lexical closures over the binder's
//!   numeric [`LocalId`]s. `MAP`/`REDUCE`/`SCAN`/`BYROW`/`BYCOL`/`MAKEARRAY`
//!   invoke closures through the shared function context.
//! - Array results are produced as bounded [`crate::value::Array`] values but
//!   are **not** spilled into neighbouring cells in this slice; `A1#` spill
//!   references evaluate the anchor cell value (spill range materialization is
//!   a documented follow-up).

mod index;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use teburu_core::address::{CellAddr, CellRef, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::sheet::CellContent;
use teburu_core::value::ExcelError;
use teburu_core::workbook::{DefinedNameScope, Workbook};
use teburu_formula::{BinaryOp, Expr};

use crate::binder::{
    BindOptions, BindResult, BoundWorkbook, DIAG_FUNCTION_UNKNOWN, DIAG_NAME_OPAQUE,
    DIAG_SPILL_INVALID, ModelIndex, bind_formula_ast, bind_formula_in_index,
};
use crate::coerce::Locale;
use crate::env::{CalcEnvironment, Fuel};
use crate::error::{
    DIAG_CYCLE, DIAG_FUNCTION_ARITY, DIAG_SPILL_LIMIT, DIAG_SPILL_NOT_SPILLED,
    DIAG_SPILL_OBSTRUCTED, DIAG_UNSUPPORTED, EvalError, FunctionError,
};
use crate::ir::{
    BoundExpr, BoundExprKind, BoundFormula, BoundName, BoundReference, BoundStructuredReference,
    CallTarget, DefinedNameDefinition, DefinedNameTarget, FormulaContext, FunctionSymbol, LocalId,
    LocalRef, NameResolution, ReferenceResolution, SheetTarget, StructuredStatus,
};
use crate::operators::{apply_binary, apply_percent, apply_unary};
use crate::registry::{CallArg, FunctionContext, FunctionRegistry};
use crate::spill::{SpillInfo, SpillState, SpillStatus};
use crate::trace::{CellTrace, DynamicReferenceTrace, PrecedentTrace};
use crate::value::{
    Array, ArrayError, LambdaClosure, Reference, Value, excel_error_from_literal, normalize_range,
};

/// Key identifying one cell in a workbook.
pub type CellKey = (SheetId, CellAddr);

/// Pre-bound formula cached by a workbook evaluation pass.
#[derive(Debug, Clone)]
pub(crate) enum PreboundCell {
    /// Index into the paired [`BoundWorkbook::formulas`] vector.
    Bound(usize),
    /// Binder classified the formula as opaque.
    Opaque,
}

/// Result of evaluating one formula or cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    /// Evaluated value (references dereferenced to scalars/arrays).
    pub value: Value,
    /// Deterministically sorted, deduplicated runtime/binding diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl Evaluation {
    /// Consumes the evaluation and returns its value.
    #[must_use]
    pub fn into_value(self) -> Value {
        self.value
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NameKey {
    scope: DefinedNameScope,
    name: String,
}

struct SavedContext {
    sheet_id: Option<SheetId>,
    sheet_name: Option<String>,
    anchor: Option<CellAddr>,
    context: FormulaContext,
    frames: Vec<BTreeMap<LocalId, Value>>,
    expr_depth: u32,
}

/// Stateful bound-IR evaluator with memoization, cycle detection, fuel, and
/// injected environment.
pub struct Evaluator<'a> {
    workbook: &'a Workbook,
    registry: &'a FunctionRegistry,
    environment: &'a mut dyn CalcEnvironment,
    limits: &'a Limits,
    fuel: Fuel,
    frames: Vec<BTreeMap<LocalId, Value>>,
    current_sheet_id: SheetId,
    current_sheet_name: String,
    current_anchor: Option<CellAddr>,
    current_context: FormulaContext,
    expr_depth: u32,
    lambda_depth: u32,
    cell_stack: Vec<CellKey>,
    cell_stack_set: BTreeSet<CellKey>,
    name_stack: Vec<NameKey>,
    // Also serves as the full pass output. Never retain these results across passes.
    pub(crate) scheduled_values: BTreeMap<CellKey, Value>,
    cell_cache: BTreeMap<CellKey, Value>,
    overlays: BTreeMap<CellKey, Value>,
    pub(crate) profile: Option<(
        &'a dyn Fn() -> f64,
        &'a mut crate::workbook_eval::CalculationProfile,
    )>,
    indexes: index::Indexes,
    child_ms: f64,
    arrays: Vec<(crate::value::Area, Array)>,
    sums: Vec<(crate::value::Area, f64, u64)>,
    prebound: Option<&'a BTreeMap<CellKey, PreboundCell>>,
    bound_workbook: Option<&'a BoundWorkbook>,
    diagnostics: Vec<Diagnostic>,
    spill_enabled: bool,
    spill_budget: u64,
    spill_anchors: BTreeMap<CellKey, SpillInfo>,
    spill_child_values: BTreeMap<CellKey, Value>,
    spill_child_owner: BTreeMap<CellKey, CellKey>,
    known_spill_owner: BTreeMap<CellKey, CellKey>,
    cycle_overrides: BTreeMap<CellKey, Value>,
    trace_enabled: bool,
    max_trace_entries: usize,
    trace_cells: BTreeMap<CellKey, CellTrace>,
    trace_truncated: bool,
    trace_stack: Vec<CellKey>,
    runtime_bindings: Option<Box<(ModelIndex<'a>, BindOptions)>>,
    dynamic_edge_count: usize,
    dynamic_references: BTreeMap<CellKey, BTreeSet<DynamicReferenceTrace>>,
    max_dynamic_edges: usize,
    dynamic_truncated: bool,
    evaluated_formula_cells: BTreeSet<CellKey>,
    track_evaluated: bool,
    reference_resolution_depth: u32,
}

impl std::fmt::Debug for Evaluator<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Evaluator")
            .field("fuel", &self.fuel)
            .field("current_sheet_name", &self.current_sheet_name)
            .field("current_anchor", &self.current_anchor)
            .field("cell_cache_len", &self.cell_cache.len())
            .finish()
    }
}

impl<'a> Evaluator<'a> {
    /// Creates an evaluator with fresh caches and fuel from
    /// `limits.max_eval_steps`.
    #[must_use]
    pub fn new(
        workbook: &'a Workbook,
        registry: &'a FunctionRegistry,
        environment: &'a mut dyn CalcEnvironment,
        limits: &'a Limits,
    ) -> Self {
        let (sheet_id, sheet_name) = workbook.sheets().first().map_or_else(
            || {
                (
                    SheetId::derive(&[b"teburu-calc-empty-workbook"]),
                    String::new(),
                )
            },
            |sheet| (sheet.id().clone(), sheet.name().as_str().to_owned()),
        );
        Self {
            workbook,
            registry,
            environment,
            limits,
            fuel: Fuel::new(limits.max_eval_steps),
            frames: Vec::new(),
            current_sheet_id: sheet_id,
            current_sheet_name: sheet_name,
            current_anchor: None,
            current_context: FormulaContext::DynamicArray,
            expr_depth: 0,
            lambda_depth: 0,
            cell_stack: Vec::new(),
            cell_stack_set: BTreeSet::new(),
            name_stack: Vec::new(),
            scheduled_values: BTreeMap::new(),
            cell_cache: BTreeMap::new(),
            overlays: BTreeMap::new(),
            profile: None,
            indexes: index::Indexes::new(limits.max_eval_steps),
            child_ms: 0.,
            arrays: Vec::new(),
            sums: Vec::new(),
            prebound: None,
            bound_workbook: None,
            diagnostics: Vec::new(),
            spill_enabled: false,
            spill_budget: limits.max_array_cells,
            spill_anchors: BTreeMap::new(),
            spill_child_values: BTreeMap::new(),
            spill_child_owner: BTreeMap::new(),
            known_spill_owner: BTreeMap::new(),
            cycle_overrides: BTreeMap::new(),
            trace_enabled: false,
            max_trace_entries: 256,
            trace_cells: BTreeMap::new(),
            trace_truncated: false,
            trace_stack: Vec::new(),
            runtime_bindings: None,
            dynamic_edge_count: 0,
            dynamic_references: BTreeMap::new(),
            max_dynamic_edges: 1024,
            dynamic_truncated: false,
            evaluated_formula_cells: BTreeSet::new(),
            track_evaluated: true,
            reference_resolution_depth: 0,
        }
    }

    pub(crate) fn set_spill_enabled(&mut self, enabled: bool) {
        self.spill_enabled = enabled;
    }

    pub(crate) fn set_spill_budget(&mut self, budget: u64) {
        self.spill_budget = budget;
    }

    pub(crate) fn set_tracing(&mut self, enabled: bool, max_entries: usize) {
        self.trace_enabled = enabled;
        self.max_trace_entries = max_entries;
    }

    pub(crate) fn set_max_dynamic_edges(&mut self, max_edges: usize) {
        self.max_dynamic_edges = max_edges;
    }

    pub(crate) fn seed_cache(&mut self, values: BTreeMap<CellKey, Value>) {
        self.cell_cache.extend(values);
    }

    pub(crate) fn set_known_spill_owners(&mut self, owners: BTreeMap<CellKey, CellKey>) {
        self.known_spill_owner = owners;
    }

    pub(crate) fn seed_spill_state(&mut self, state: SpillState) {
        self.spill_anchors = state.anchors;
        self.spill_child_values = state.child_values;
        self.spill_child_owner = state.child_owner;
    }

    pub(crate) fn set_cycle_overrides(&mut self, overrides: BTreeMap<CellKey, Value>) {
        self.cycle_overrides = overrides;
    }

    pub(crate) fn set_cycle_override_value(&mut self, key: CellKey, value: Value) {
        self.cycle_overrides.insert(key, value);
    }

    pub(crate) fn seed_cycle_value(&mut self, key: CellKey, value: Value) {
        self.cycle_overrides.insert(key.clone(), value.clone());
        self.cell_cache.insert(key, value);
    }

    pub(crate) fn spill_anchors(&self) -> &BTreeMap<CellKey, SpillInfo> {
        &self.spill_anchors
    }

    pub(crate) fn spill_child_values(&self) -> &BTreeMap<CellKey, Value> {
        &self.spill_child_values
    }

    pub(crate) fn spill_child_owner(&self) -> &BTreeMap<CellKey, CellKey> {
        &self.spill_child_owner
    }

    pub(crate) fn dynamic_references(&self) -> &BTreeMap<CellKey, BTreeSet<DynamicReferenceTrace>> {
        &self.dynamic_references
    }

    pub(crate) fn dynamic_truncated(&self) -> bool {
        self.dynamic_truncated
    }

    pub(crate) fn take_trace_cells(&mut self) -> BTreeMap<CellKey, CellTrace> {
        std::mem::take(&mut self.trace_cells)
    }

    pub(crate) fn trace_truncated(&self) -> bool {
        self.trace_truncated
    }

    pub(crate) fn evaluated_formula_cells(&self) -> &BTreeSet<CellKey> {
        &self.evaluated_formula_cells
    }

    pub(crate) fn set_track_evaluated(&mut self, enabled: bool) {
        self.track_evaluated = enabled;
    }

    pub(crate) fn add_diagnostic_at(
        &mut self,
        code: &str,
        severity: Severity,
        sheet_name: String,
        anchor: Option<CellAddr>,
        message: impl Into<String>,
    ) {
        let location = match anchor {
            Some(addr) => DiagnosticLocation::sheet_cell(sheet_name, addr),
            None => DiagnosticLocation::sheet(sheet_name),
        };
        self.diagnostics.push(Diagnostic::new(
            code,
            severity,
            DiagnosticCategory::Calculation,
            message,
            location,
        ));
    }

    /// Installs pre-bound formulas for cell evaluation (used by workbook
    /// evaluation to avoid rebinding on demand).
    #[must_use]
    pub(crate) fn with_prebound(
        mut self,
        prebound: &'a BTreeMap<CellKey, PreboundCell>,
        bound_workbook: &'a BoundWorkbook,
    ) -> Self {
        self.prebound = Some(prebound);
        self.bound_workbook = Some(bound_workbook);
        self
    }

    /// Replaces the runtime cell overlay map (inputs/what-if values).
    pub fn set_overlays(&mut self, overlays: BTreeMap<CellKey, Value>) {
        self.overlays = overlays;
    }

    /// Sets one runtime overlay value.
    pub fn set_overlay(&mut self, sheet_id: SheetId, addr: CellAddr, value: Value) {
        self.overlays.insert((sheet_id, addr), value);
    }

    /// Removes all runtime overlays.
    pub fn clear_overlays(&mut self) {
        self.overlays.clear();
    }

    /// Returns the remaining evaluation fuel.
    #[must_use]
    pub const fn remaining_fuel(&self) -> u64 {
        self.fuel.remaining()
    }

    /// Evaluates one bound formula in its recorded cell context.
    ///
    /// Diagnostics are returned for this evaluation and cleared for subsequent
    /// top-level calls; the cell cache and fuel counter persist for the
    /// evaluator lifetime.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_bound(&mut self, bound: &BoundFormula) -> Result<Evaluation, EvalError> {
        self.diagnostics.clear();
        self.frames.clear();
        self.expr_depth = 0;
        self.current_sheet_id = bound.sheet_id.clone();
        self.current_sheet_name = bound.sheet_name.clone();
        self.current_anchor = bound.anchor;
        self.current_context = bound.context;
        let value = self.eval_bound_root(bound)?;
        let value = self.deref_final(value)?;
        Ok(Evaluation {
            value,
            diagnostics: self.take_diagnostics(),
        })
    }

    /// Evaluates a cell (value, overlay, or formula with recursive dependency
    /// resolution).
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_cell(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Evaluation, EvalError> {
        self.diagnostics.clear();
        let value = self.eval_cell_inner(sheet_id, addr)?;
        let value = self.deref_final(value)?;
        Ok(Evaluation {
            value,
            diagnostics: self.take_diagnostics(),
        })
    }

    /// Binds and evaluates raw formula text in a sheet context (no cell
    /// anchor).
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_formula(
        &mut self,
        sheet_id: &SheetId,
        raw_formula: &str,
    ) -> Result<Evaluation, EvalError> {
        self.evaluate_formula_at(sheet_id, None, raw_formula)
    }

    /// Binds and evaluates raw formula text with an explicit cell anchor.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_formula_at(
        &mut self,
        sheet_id: &SheetId,
        anchor: Option<CellAddr>,
        raw_formula: &str,
    ) -> Result<Evaluation, EvalError> {
        let result = self.bind_runtime(sheet_id, raw_formula, anchor);
        self.evaluate_bind_result(result, sheet_id, anchor)
    }

    /// Binds a pre-parsed AST and evaluates it in a sheet/cell context.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_ast(
        &mut self,
        sheet_id: &SheetId,
        anchor: Option<CellAddr>,
        raw_formula: &str,
        root: &Expr,
    ) -> Result<Evaluation, EvalError> {
        let options = bind_options_for(self.registry, self.limits, anchor);
        let result = bind_formula_ast(self.workbook, sheet_id, raw_formula, root, &options);
        self.evaluate_bind_result(result, sheet_id, anchor)
    }

    fn evaluate_bind_result(
        &mut self,
        result: BindResult,
        sheet_id: &SheetId,
        anchor: Option<CellAddr>,
    ) -> Result<Evaluation, EvalError> {
        self.diagnostics.clear();
        self.frames.clear();
        self.expr_depth = 0;
        let BindResult {
            bound, diagnostics, ..
        } = result;
        self.diagnostics.extend(diagnostics);
        let Some(bound) = bound else {
            return Ok(Evaluation {
                value: Value::Error(ExcelError::Value),
                diagnostics: self.take_diagnostics(),
            });
        };
        if bound.sheet_name.is_empty() {
            if let Some(sheet) = self.workbook.sheet(sheet_id) {
                self.current_sheet_name = sheet.name().as_str().to_owned();
            }
        } else {
            self.current_sheet_name = bound.sheet_name.clone();
        }
        self.current_sheet_id = sheet_id.clone();
        self.current_anchor = bound.anchor.or(anchor);
        self.current_context = bound.context;
        let raw = self.eval_bound_root(&bound)?;
        let value = self.deref_final(raw)?;
        Ok(Evaluation {
            value,
            diagnostics: self.take_diagnostics(),
        })
    }

    // INDIRECT and defined names use the same immutable workbook and registry for this pass.
    fn bind_runtime(&mut self, sheet: &SheetId, raw: &str, anchor: Option<CellAddr>) -> BindResult {
        let bindings = self.runtime_bindings.get_or_insert_with(|| {
            Box::new((
                ModelIndex::new(self.workbook),
                bind_options_for(self.registry, self.limits, None),
            ))
        });
        bindings.1.anchor = anchor;
        bind_formula_in_index(&bindings.0, sheet, raw, &bindings.1)
    }

    pub(crate) fn take_diagnostics(&mut self) -> Vec<Diagnostic> {
        let mut diagnostics = std::mem::take(&mut self.diagnostics);
        diagnostics.sort();
        diagnostics.dedup();
        diagnostics
    }

    pub(crate) fn take_all_diagnostics(&mut self) -> Vec<Diagnostic> {
        self.take_diagnostics()
    }

    pub(crate) fn evaluate_cell_value(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let value = self.eval_cell_inner(sheet_id, addr)?;
        self.deref_final(value)
    }

    fn push_diag(&mut self, code: &str, severity: Severity, message: impl Into<String>) {
        let location = match self.current_anchor {
            Some(addr) => DiagnosticLocation::sheet_cell(self.current_sheet_name.clone(), addr),
            None => DiagnosticLocation::sheet(self.current_sheet_name.clone()),
        };
        self.diagnostics.push(Diagnostic::new(
            code,
            severity,
            DiagnosticCategory::Calculation,
            message,
            location,
        ));
    }

    fn replace_context(
        &mut self,
        sheet_id: &SheetId,
        sheet_name: &str,
        anchor: Option<CellAddr>,
        context: FormulaContext,
        frames: Vec<BTreeMap<LocalId, Value>>,
    ) -> SavedContext {
        let old_sheet_id = if self.current_sheet_id == *sheet_id {
            None
        } else {
            Some(std::mem::replace(
                &mut self.current_sheet_id,
                sheet_id.clone(),
            ))
        };
        let old_sheet_name = if self.current_sheet_name == sheet_name {
            None
        } else {
            Some(std::mem::replace(
                &mut self.current_sheet_name,
                sheet_name.to_owned(),
            ))
        };
        SavedContext {
            sheet_id: old_sheet_id,
            sheet_name: old_sheet_name,
            anchor: std::mem::replace(&mut self.current_anchor, anchor),
            context: std::mem::replace(&mut self.current_context, context),
            frames: std::mem::replace(&mut self.frames, frames),
            expr_depth: std::mem::replace(&mut self.expr_depth, 0),
        }
    }

    fn restore_context(&mut self, saved: SavedContext) {
        if let Some(sheet_id) = saved.sheet_id {
            self.current_sheet_id = sheet_id;
        }
        if let Some(sheet_name) = saved.sheet_name {
            self.current_sheet_name = sheet_name;
        }
        self.current_anchor = saved.anchor;
        self.current_context = saved.context;
        self.frames = saved.frames;
        self.expr_depth = saved.expr_depth;
    }

    fn eval_bound_root(&mut self, bound: &BoundFormula) -> Result<Value, EvalError> {
        self.eval_expr(&bound.root)
    }

    fn eval_formula_cell(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
        raw: &str,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        let prebound_entry: Option<&'a PreboundCell> =
            self.prebound.and_then(|prebound| prebound.get(&key));
        if let Some(entry) = prebound_entry {
            return match entry {
                PreboundCell::Bound(index) => {
                    let Some(bound) = self
                        .bound_workbook
                        .and_then(|workbook| workbook.formulas.get(*index))
                        .and_then(|entry| entry.result.bound.as_ref())
                    else {
                        if self.track_evaluated {
                            self.evaluated_formula_cells.insert(key);
                        }
                        return Ok(Value::Error(ExcelError::Value));
                    };
                    if self.track_evaluated {
                        self.evaluated_formula_cells.insert(key.clone());
                    }
                    if self.spill_enabled {
                        self.clear_spill_for_anchor(&key);
                    }
                    let saved = self.replace_context(
                        &bound.sheet_id,
                        &bound.sheet_name,
                        bound.anchor.or(Some(addr)),
                        bound.context,
                        Vec::new(),
                    );
                    if self.trace_enabled {
                        self.trace_stack.push(key.clone());
                    }
                    let raw_result = self.eval_bound_root(bound);
                    let processed = self.finish_formula_value(
                        &key,
                        bound.context,
                        bound.sheet_name.as_str(),
                        raw_result,
                    );
                    if self.trace_enabled {
                        self.trace_stack.pop();
                    }
                    self.restore_context(saved);
                    processed
                }
                PreboundCell::Opaque => {
                    if self.track_evaluated {
                        self.evaluated_formula_cells.insert(key);
                    }
                    Ok(Value::Error(ExcelError::Value))
                }
            };
        }
        let result = self.bind_runtime(sheet_id, raw, Some(addr));
        let BindResult {
            bound, diagnostics, ..
        } = result;
        self.diagnostics.extend(diagnostics);
        let Some(bound) = bound else {
            if self.track_evaluated {
                self.evaluated_formula_cells.insert(key);
            }
            return Ok(Value::Error(ExcelError::Value));
        };
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        if self.spill_enabled {
            self.clear_spill_for_anchor(&key);
        }
        let saved = self.replace_context(
            &bound.sheet_id,
            &bound.sheet_name,
            bound.anchor.or(Some(addr)),
            bound.context,
            Vec::new(),
        );
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        let raw_result = self.eval_bound_root(&bound);
        let processed =
            self.finish_formula_value(&key, bound.context, bound.sheet_name.as_str(), raw_result);
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    fn finish_formula_value(
        &mut self,
        key: &CellKey,
        context: FormulaContext,
        sheet_name: &str,
        raw_result: Result<Value, EvalError>,
    ) -> Result<Value, EvalError> {
        let value = raw_result?;
        let value = self.deref_final(value)?;
        if self.spill_enabled && context == FormulaContext::DynamicArray {
            self.materialize_spill(key, sheet_name, value)
        } else {
            Ok(value)
        }
    }

    fn current_trace_key(&self) -> Option<CellKey> {
        if let Some(key) = self.trace_stack.last() {
            return Some(key.clone());
        }
        self.current_anchor
            .map(|anchor| (self.current_sheet_id.clone(), anchor))
    }

    fn trace_push_precedent(&mut self, precedent: PrecedentTrace) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        let trace = self.trace_cells.entry(key).or_default();
        if trace.precedents.len() >= limit {
            trace.truncated = true;
            self.trace_truncated = true;
            return;
        }
        if !trace.precedents.contains(&precedent) {
            trace.precedents.push(precedent);
        }
    }

    fn trace_push_dynamic(&mut self, reference: DynamicReferenceTrace) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        let trace = self.trace_cells.entry(key).or_default();
        if trace.dynamic_references.len() >= limit {
            trace.truncated = true;
            self.trace_truncated = true;
            return;
        }
        if !trace.dynamic_references.contains(&reference) {
            trace.dynamic_references.push(reference);
        }
    }

    fn trace_push_spill_reference(&mut self, anchor: CellKey) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        let trace = self.trace_cells.entry(key).or_default();
        if trace.spill_references.len() >= limit {
            trace.truncated = true;
            self.trace_truncated = true;
            return;
        }
        if !trace.spill_references.contains(&anchor) {
            trace.spill_references.push(anchor);
        }
    }

    fn trace_set_spill_owner(&mut self, owner: CellKey) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        if key == owner {
            return;
        }
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        if let Some(trace) = self.trace_cells.get_mut(&key) {
            trace.spill_owner = Some(owner);
        }
    }

    fn record_precedent_of_reference(&mut self, reference: &Reference) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        for area in reference.areas() {
            self.trace_push_precedent(PrecedentTrace {
                sheet_id: area.sheet_id.clone(),
                sheet_name: area.sheet_name.clone(),
                bounds: area.bounds,
            });
        }
    }

    fn record_precedent_cell(&mut self, sheet_id: &SheetId, addr: CellAddr) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(caller) = self.trace_stack.last() else {
            return;
        };
        if let Some(trace) = self.trace_cells.get(caller) {
            if trace.precedents.len() >= self.max_trace_entries {
                self.trace_truncated = true;
                return;
            }
            if trace
                .precedents
                .iter()
                .any(|p| p.sheet_id == *sheet_id && p.bounds.contains(addr))
            {
                return;
            }
        }
        let key = (sheet_id.clone(), addr);
        if caller == &key {
            return;
        }
        let Some(sheet_name) = self
            .workbook
            .sheet(sheet_id)
            .map(|sheet| sheet.name().as_str().to_owned())
        else {
            return;
        };
        let bounds = RangeRef::single(CellRef::new(addr));
        self.trace_push_precedent(PrecedentTrace {
            sheet_id: sheet_id.clone(),
            sheet_name,
            bounds,
        });
    }

    fn clear_spill_for_anchor(&mut self, anchor: &CellKey) {
        if self.spill_anchors.is_empty() && self.spill_child_owner.is_empty() {
            return;
        }
        let had_info = self.spill_anchors.remove(anchor).is_some();
        let children: Vec<CellKey> = self
            .spill_child_owner
            .iter()
            .filter(|(_, owner)| *owner == anchor)
            .map(|(child, _)| child.clone())
            .collect();
        if had_info || !children.is_empty() {
            for child in children {
                self.spill_child_owner.remove(&child);
                self.spill_child_values.remove(&child);
            }
        }
    }

    fn spill_obstruction(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<CellAddr> {
        let key = (sheet_id.clone(), addr);
        if self.overlays.contains_key(&key) {
            return Some(addr);
        }
        if self.spill_child_owner.contains_key(&key) {
            return Some(addr);
        }
        if let Some(cell) = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
        {
            match cell.content() {
                CellContent::Formula(_) => return Some(addr),
                CellContent::Value(value)
                    if !matches!(value, teburu_core::value::CellValue::Empty) =>
                {
                    return Some(addr);
                }
                _ => {}
            }
        }
        None
    }

    fn materialize_spill(
        &mut self,
        key: &CellKey,
        sheet_name: &str,
        value: Value,
    ) -> Result<Value, EvalError> {
        let Value::Array(array) = value else {
            return Ok(value);
        };
        let anchor = key.1;
        let rows = u32::try_from(array.rows()).unwrap_or(u32::MAX);
        let cols = u32::try_from(array.cols()).unwrap_or(u32::MAX);
        let anchor_bounds = RangeRef::single(CellRef::new(anchor));
        let end_row_u64 = u64::from(anchor.row())
            .saturating_add(u64::from(rows))
            .saturating_sub(1);
        let end_col_u64 = u64::from(anchor.col())
            .saturating_add(u64::from(cols))
            .saturating_sub(1);
        if end_row_u64 > u64::from(MAX_ROWS) || end_col_u64 > u64::from(MAX_COLS) {
            let info = SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds: anchor_bounds,
                rows,
                cols,
                status: SpillStatus::Obstructed,
                obstructed_by: None,
            };
            self.spill_anchors.insert(key.clone(), info);
            self.push_diag(
                DIAG_SPILL_OBSTRUCTED,
                Severity::Error,
                format!("spill range at {anchor} ({rows}x{cols}) extends beyond worksheet bounds"),
            );
            return Ok(Value::Error(ExcelError::Spill));
        }
        let end_row = u32::try_from(end_row_u64).unwrap_or(MAX_ROWS);
        let end_col = u32::try_from(end_col_u64).unwrap_or(MAX_COLS);
        let Some(end_addr) = CellAddr::new(end_row, end_col).ok() else {
            return Ok(Value::Error(ExcelError::Spill));
        };
        let bounds = if rows == 1 && cols == 1 {
            anchor_bounds
        } else {
            match RangeRef::from_addrs(anchor, end_addr) {
                Ok(bounds) => bounds,
                Err(_) => anchor_bounds,
            }
        };
        let mut obstruction: Option<CellAddr> = None;
        'outer: for row in anchor.row()..=end_row {
            for col in anchor.col()..=end_col {
                if row == anchor.row() && col == anchor.col() {
                    continue;
                }
                let Ok(addr) = CellAddr::new(row, col) else {
                    obstruction = Some(anchor);
                    break 'outer;
                };
                if let Some(obs) = self.spill_obstruction(&key.0, addr) {
                    obstruction = Some(obs);
                    break 'outer;
                }
            }
        }
        if let Some(obstructed_by) = obstruction {
            let info = SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds,
                rows,
                cols,
                status: SpillStatus::Obstructed,
                obstructed_by: Some(obstructed_by),
            };
            self.spill_anchors.insert(key.clone(), info);
            self.push_diag(
                DIAG_SPILL_OBSTRUCTED,
                Severity::Error,
                format!("spill range at {anchor} is obstructed by cell {obstructed_by}"),
            );
            return Ok(Value::Error(ExcelError::Spill));
        }
        let children = u64::from(rows)
            .saturating_mul(u64::from(cols))
            .saturating_sub(1);
        if (self.spill_child_owner.len() as u64).saturating_add(children) > self.spill_budget {
            let info = SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds,
                rows,
                cols,
                status: SpillStatus::LimitExceeded,
                obstructed_by: None,
            };
            self.spill_anchors.insert(key.clone(), info);
            self.push_diag(
                DIAG_SPILL_LIMIT,
                Severity::Error,
                format!(
                    "spill at {anchor} requires {children} child cells beyond the configured spill budget"
                ),
            );
            return Ok(Value::Error(ExcelError::Spill));
        }
        let anchor_value = array.get(0, 0).cloned().unwrap_or(Value::Empty);
        for row in 0..array.rows() {
            for col in 0..array.cols() {
                if row == 0 && col == 0 {
                    continue;
                }
                let Ok(row_delta) = u32::try_from(row) else {
                    continue;
                };
                let Ok(col_delta) = u32::try_from(col) else {
                    continue;
                };
                let Some(child_row) = anchor.row().checked_add(row_delta) else {
                    continue;
                };
                let Some(child_col) = anchor.col().checked_add(col_delta) else {
                    continue;
                };
                let Ok(child_addr) = CellAddr::new(child_row, child_col) else {
                    continue;
                };
                let child_key = (key.0.clone(), child_addr);
                let child_value = array.get(row, col).cloned().unwrap_or(Value::Empty);
                self.cache_remove(&child_key);
                self.spill_child_owner
                    .insert(child_key.clone(), key.clone());
                self.spill_child_values.insert(child_key, child_value);
            }
        }
        self.spill_anchors.insert(
            key.clone(),
            SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds,
                rows,
                cols,
                status: SpillStatus::Spilled,
                obstructed_by: None,
            },
        );
        Ok(anchor_value)
    }

    fn cache_remove(&mut self, key: &CellKey) {
        self.cell_cache.remove(key);
    }

    fn eval_cell_inner(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<Value, EvalError> {
        if self.overlays.is_empty()
            && self.cycle_overrides.is_empty()
            && self.spill_child_values.is_empty()
            && self.known_spill_owner.is_empty()
        {
            let cell = self
                .workbook
                .sheet(sheet_id)
                .and_then(|sheet| sheet.data().get_compact(addr));
            match cell.as_deref().map(teburu_core::Cell::content) {
                None => {
                    self.fuel.consume(1)?;
                    return Ok(Value::Empty);
                }
                Some(CellContent::Value(value)) => {
                    self.fuel.consume(1)?;
                    return Ok(Value::from(value.clone()));
                }
                Some(CellContent::Formula(_)) => {}
            }
        }
        let key = (sheet_id.clone(), addr);
        if let Some(value) = self.overlays.get(&key) {
            return Ok(value.clone());
        }
        if let Some(value) = self.cycle_overrides.get(&key) {
            self.fuel.consume(1)?;
            return Ok(value.clone());
        }
        if let Some(value) = self.spill_child_values.get(&key).cloned() {
            self.fuel.consume(1)?;
            self.record_precedent_cell(sheet_id, addr);
            if let Some(owner) = self.spill_child_owner.get(&key).cloned() {
                self.trace_set_spill_owner(owner);
            }
            return Ok(value);
        }
        if let Some(value) = self
            .scheduled_values
            .get(&key)
            .or_else(|| self.cell_cache.get(&key))
            .cloned()
        {
            self.fuel.consume(1)?;
            if self.cycle_overrides.contains_key(&key) {
                return Ok(value);
            }
            self.record_precedent_cell(sheet_id, addr);
            return Ok(value);
        }
        if let Some(owner) = self.known_spill_owner.get(&key).cloned()
            && owner != key
            && !self.cell_stack_set.contains(&owner)
        {
            let _ = self.eval_cell_inner(&owner.0, owner.1)?;
            if let Some(value) = self.spill_child_values.get(&key).cloned() {
                self.fuel.consume(1)?;
                self.record_precedent_cell(sheet_id, addr);
                self.trace_set_spill_owner(owner);
                return Ok(value);
            }
            if let Some(value) = self.cell_cache.get(&key).cloned() {
                self.fuel.consume(1)?;
                self.record_precedent_cell(sheet_id, addr);
                return Ok(value);
            }
        }
        if self.cell_stack_set.contains(&key) {
            let message = format!(
                "circular reference detected at {} on sheet {}",
                addr,
                self.workbook
                    .sheet(sheet_id)
                    .map_or("<unknown>", |sheet| sheet.name().as_str())
            );
            self.push_diag(DIAG_CYCLE, Severity::Error, message);
            return Ok(Value::Error(ExcelError::Ref));
        }
        if self.cell_stack.len() >= self.limits.max_formula_depth as usize {
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        self.fuel.consume(1)?;
        self.record_precedent_cell(sheet_id, addr);
        let cell = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr));
        let value = match cell.as_deref().map(teburu_core::Cell::content) {
            None => Value::Empty,
            Some(CellContent::Value(value)) => Value::from(value.clone()),
            Some(CellContent::Formula(formula)) => {
                self.cell_stack.push(key.clone());
                self.cell_stack_set.insert(key.clone());
                let result = self.eval_formula_cell(sheet_id, addr, formula.raw_text());
                self.cell_stack.pop();
                self.cell_stack_set.remove(&key);
                result?
            }
        };
        if !self.cycle_overrides.contains_key(&key) {
            self.cell_cache.insert(key, value.clone());
        }
        Ok(value)
    }

    fn deref_final(&mut self, value: Value) -> Result<Value, EvalError> {
        match value {
            Value::Reference(reference) => self.deref_reference(&reference),
            other => Ok(other),
        }
    }

    fn deref_reference(&mut self, reference: &Reference) -> Result<Value, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(Value::Error(ExcelError::Value));
        };
        if area.is_single_cell() {
            let addr = area.top_left();
            return self.eval_cell_inner(&area.sheet_id, addr);
        }
        let array = self.reference_to_array_inner(reference)?;
        Ok(Value::Array(array))
    }

    fn trace_covers(&self, area: &crate::value::Area) -> bool {
        !self.trace_enabled
            || self.max_trace_entries == 0
            || self
                .trace_stack
                .last()
                .is_none_or(|caller| match self.trace_cells.get(caller) {
                    None => {
                        self.trace_truncated && self.trace_cells.len() >= self.max_trace_entries
                    }
                    Some(trace) => {
                        trace.precedents.len() < self.max_trace_entries
                            && trace
                                .precedents
                                .iter()
                                .any(|p| p.sheet_id == area.sheet_id && p.bounds == area.bounds)
                    }
                })
    }

    fn reference_to_array_inner(&mut self, reference: &Reference) -> Result<Array, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(Array::single(Value::Error(ExcelError::Value)));
        };
        let cell_count = area.bounds.cell_count();
        if cell_count > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells: cell_count,
                limit: self.limits.max_array_cells,
            });
        }
        let rows = area.bounds.row_count() as usize;
        let cols = area.bounds.col_count() as usize;
        let capacity = usize::try_from(cell_count).map_err(|_| EvalError::ArrayLimitExceeded {
            cells: cell_count,
            limit: self.limits.max_array_cells,
        })?;
        let top = area.bounds.top_left();
        let bottom = area.bounds.bottom_right();
        let can_fast_path = self.overlays.is_empty()
            && self.cycle_overrides.is_empty()
            && self.spill_child_values.is_empty()
            && self.known_spill_owner.is_empty();
        if can_fast_path {
            if let Some((_, array)) = self.arrays.iter().find(|(cached, _)| cached == area) {
                self.fuel.consume(cell_count)?;
                return Ok(array.clone());
            }
            let sheet = self.workbook.sheet(&area.sheet_id);
            let has_formula = sheet.is_some_and(|sheet| {
                sheet
                    .data()
                    .iter_range_compact(area.bounds)
                    .any(|(_, cell)| matches!(cell.content(), CellContent::Formula(_)))
            });
            if !has_formula {
                self.fuel.consume(cell_count)?;
                if let Some((_, p)) = &mut self.profile {
                    p.array_cells += cell_count;
                }
                let mut values = vec![Value::Empty; capacity];
                if let Some(sheet) = sheet {
                    for (addr, cell) in sheet.data().iter_range_compact(area.bounds) {
                        let Some(row) = addr.row().checked_sub(top.row()) else {
                            continue;
                        };
                        let Some(col) = addr.col().checked_sub(top.col()) else {
                            continue;
                        };
                        let Some(index) = (row as usize)
                            .checked_mul(cols)
                            .and_then(|base| base.checked_add(col as usize))
                        else {
                            continue;
                        };
                        if let Some(slot) = values.get_mut(index)
                            && let CellContent::Value(value) = cell.content()
                        {
                            *slot = Value::from(value.clone());
                        }
                    }
                }
                return match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
                    Ok(array) => {
                        if cell_count >= 16 {
                            // Bound retained range storage, even with alternating SUMPRODUCT arguments.
                            while self.arrays.len() >= 8
                                || self.arrays.iter().map(|(_, a)| a.len()).sum::<usize>()
                                    + capacity
                                    > 65536
                            {
                                if self.arrays.is_empty() {
                                    break;
                                }
                                self.arrays.remove(0);
                            }
                            if capacity <= 65536 {
                                self.arrays.push((area.clone(), array.clone()));
                            }
                        }
                        Ok(array)
                    }
                    Err(ArrayError::LimitExceeded { cells, limit }) => {
                        Err(EvalError::ArrayLimitExceeded { cells, limit })
                    }
                    Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
                };
            }
        }
        if let Some((_, p)) = &mut self.profile {
            p.array_cells += cell_count;
        }
        let mut values = Vec::with_capacity(capacity);
        for row in top.row()..=bottom.row() {
            for col in top.col()..=bottom.col() {
                let Some(addr) = CellAddr::new(row, col).ok() else {
                    return Ok(Array::single(Value::Error(ExcelError::Ref)));
                };
                self.fuel.consume(1)?;
                let value = self.eval_cell_inner(&area.sheet_id, addr)?;
                values.push(value);
            }
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(array),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }

    fn eval_expr(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        self.fuel.consume(1)?;
        self.expr_depth = self.expr_depth.saturating_add(1);
        if self.expr_depth > self.limits.max_formula_depth {
            self.expr_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let result = self.eval_expr_inner(expr);
        self.expr_depth -= 1;
        result
    }

    fn eval_scalar_expr(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        if let BoundExprKind::Reference(reference) = &expr.kind
            && let ReferenceResolution::Local(SheetTarget::Single {
                sheet_id,
                sheet_name,
            }) = &reference.resolution
        {
            let bounds = normalize_range(reference.bounds);
            if bounds.top_left() == bounds.bottom_right() {
                self.fuel.consume(1)?;
                if self.trace_enabled && self.max_trace_entries > 0 {
                    self.trace_push_precedent(PrecedentTrace {
                        sheet_id: sheet_id.clone(),
                        sheet_name: sheet_name.clone(),
                        bounds,
                    });
                }
                return self.eval_cell_inner(sheet_id, bounds.top_left());
            }
        }
        match &expr.kind {
            BoundExprKind::Number(value) => {
                if self.expr_depth.saturating_add(1) > self.limits.max_formula_depth {
                    return Err(EvalError::RecursionLimitExceeded {
                        limit: self.limits.max_formula_depth,
                    });
                }
                self.fuel.consume(1)?;
                return Ok(if value.is_finite() {
                    Value::Number(*value)
                } else {
                    Value::Error(ExcelError::Num)
                });
            }
            BoundExprKind::Boolean(boolean) => {
                if self.expr_depth.saturating_add(1) > self.limits.max_formula_depth {
                    return Err(EvalError::RecursionLimitExceeded {
                        limit: self.limits.max_formula_depth,
                    });
                }
                self.fuel.consume(1)?;
                return Ok(Value::Bool(*boolean));
            }
            _ => {}
        }
        let value = self.eval_expr(expr)?;
        self.deref_final(value)
    }

    // A replay must neither hide trace records nor bypass resource limits.
    pub(crate) fn replay(&mut self, key: &CellKey, cost: u64) -> Result<bool, EvalError> {
        if cost == 0
            || self.cell_cache.contains_key(key)
            || !self.spill_anchors.is_empty()
            || (self.trace_enabled
                && self.max_trace_entries != 0
                && (!self.trace_truncated
                    || self.trace_cells.len() < self.max_trace_entries
                    || self.trace_cells.contains_key(key)))
        {
            return Ok(false);
        }
        self.fuel.consume(cost)?;
        Ok(true)
    }

    pub(crate) fn evaluate_prebound_formula(
        &mut self,
        formula_index: usize,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        // A dynamic reference can request a provider before its scheduled turn.
        if let Some(value) = self
            .overlays
            .get(&key)
            .or_else(|| self.cell_cache.get(&key))
        {
            return Ok(value.clone());
        }
        let Some(bound) = self
            .bound_workbook
            .and_then(|workbook| workbook.formulas.get(formula_index))
            .and_then(|entry| entry.result.bound.as_ref())
        else {
            if self.track_evaluated {
                self.evaluated_formula_cells.insert(key);
            }
            return Ok(Value::Error(ExcelError::Value));
        };
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        if self.spill_enabled {
            self.clear_spill_for_anchor(&key);
        }
        let saved = self.replace_context(
            &bound.sheet_id,
            &bound.sheet_name,
            bound.anchor.or(Some(addr)),
            bound.context,
            Vec::new(),
        );
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        let raw_result = self.eval_bound_root(bound);
        let processed =
            self.finish_formula_value(&key, bound.context, bound.sheet_name.as_str(), raw_result);
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    fn eval_expr_inner(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        match &expr.kind {
            BoundExprKind::Number(value) => {
                if value.is_finite() {
                    Ok(Value::Number(*value))
                } else {
                    Ok(Value::Error(ExcelError::Num))
                }
            }
            BoundExprKind::Text(text) => Ok(Value::Text(text.clone())),
            BoundExprKind::Boolean(boolean) => Ok(Value::Bool(*boolean)),
            BoundExprKind::Error(literal) => Ok(Value::Error(excel_error_from_literal(*literal))),
            BoundExprKind::Missing => Ok(Value::Missing),
            BoundExprKind::Reference(reference) => {
                let value = self.resolve_reference(reference);
                if let Value::Reference(resolved) = &value {
                    self.record_precedent_of_reference(resolved);
                }
                Ok(value)
            }
            BoundExprKind::StructuredReference(structured) => {
                let value = self.resolve_structured_reference(structured);
                if let Value::Reference(resolved) = &value {
                    self.record_precedent_of_reference(resolved);
                }
                Ok(value)
            }
            BoundExprKind::Name(name) => self.eval_name(name),
            BoundExprKind::LocalRef(local) => Ok(self.eval_local_ref(local)),
            BoundExprKind::Unary { op, operand } => {
                let value = self.eval_scalar_expr(operand)?;
                let locale = self.environment.locale().clone();
                apply_unary(*op, &value, &locale, self.limits.max_array_cells)
            }
            BoundExprKind::Percent(operand) => {
                let value = self.eval_scalar_expr(operand)?;
                let locale = self.environment.locale().clone();
                apply_percent(&value, &locale, self.limits.max_array_cells)
            }
            BoundExprKind::Binary { op, left, right } => {
                if matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union) {
                    let left_value = self.eval_expr(left)?;
                    let right_value = self.eval_expr(right)?;
                    return Ok(apply_reference_operator(*op, left_value, right_value));
                }
                let left_value = self.eval_scalar_expr(left)?;
                let right_value = self.eval_scalar_expr(right)?;
                let locale = self.environment.locale().clone();
                apply_binary(
                    *op,
                    &left_value,
                    &right_value,
                    &locale,
                    self.limits.max_array_cells,
                )
            }
            BoundExprKind::Call {
                callee,
                target,
                args,
            } => self.eval_call(callee.as_deref(), target, args),
            BoundExprKind::Array(array) => self.eval_array_constant(array),
            BoundExprKind::Let { bindings, body } => self.eval_let(bindings, body),
            BoundExprKind::Lambda { params, body } => Ok(self.eval_lambda(params, body)),
            BoundExprKind::Spill {
                operand,
                valid,
                reason,
                ..
            } => {
                if !*valid {
                    let message = reason
                        .clone()
                        .unwrap_or_else(|| "invalid spill reference".to_owned());
                    self.push_diag(DIAG_SPILL_INVALID, Severity::Error, message);
                    return Ok(Value::Error(ExcelError::Ref));
                }
                let operand_value = self.eval_expr(operand)?;
                match operand_value {
                    Value::Error(error) => Ok(Value::Error(error)),
                    Value::Reference(reference) => {
                        let Some(area) = reference.single_area() else {
                            return Ok(Value::Error(ExcelError::Ref));
                        };
                        if !area.is_single_cell() {
                            self.push_diag(
                                DIAG_SPILL_INVALID,
                                Severity::Error,
                                "spill operator requires a single-cell anchor reference",
                            );
                            return Ok(Value::Error(ExcelError::Ref));
                        }
                        let anchor_key = (area.sheet_id.clone(), area.top_left());
                        let is_formula = self
                            .workbook
                            .sheet(&anchor_key.0)
                            .and_then(|sheet| sheet.data().get_compact(anchor_key.1))
                            .as_deref()
                            .and_then(|cell| cell.formula())
                            .is_some();
                        if !self.spill_anchors.contains_key(&anchor_key)
                            && is_formula
                            && !self.cell_stack_set.contains(&anchor_key)
                        {
                            let _ = self.eval_cell_inner(&anchor_key.0, anchor_key.1)?;
                        }
                        if let Some(info) = self.spill_anchors.get(&anchor_key).cloned() {
                            self.trace_push_spill_reference(anchor_key);
                            return match info.status {
                                SpillStatus::Spilled => Ok(Value::Reference(Reference::single(
                                    area.sheet_id.clone(),
                                    area.sheet_name.clone(),
                                    info.bounds,
                                ))),
                                SpillStatus::Obstructed | SpillStatus::LimitExceeded => {
                                    Ok(Value::Error(ExcelError::Spill))
                                }
                            };
                        }
                        let anchor_value = self.eval_cell_inner(&anchor_key.0, anchor_key.1)?;
                        if let Value::Error(error) = anchor_value
                            && matches!(error, ExcelError::Spill | ExcelError::Calc)
                        {
                            return Ok(Value::Error(error));
                        }
                        self.push_diag(
                            DIAG_SPILL_NOT_SPILLED,
                            Severity::Error,
                            format!(
                                "cell {} on sheet {} is not a spilled dynamic array",
                                anchor_key.1, area.sheet_name
                            ),
                        );
                        Ok(Value::Error(ExcelError::Ref))
                    }
                    _ => {
                        self.push_diag(
                            DIAG_SPILL_INVALID,
                            Severity::Error,
                            "spill operator requires a reference operand",
                        );
                        Ok(Value::Error(ExcelError::Ref))
                    }
                }
            }
            BoundExprKind::ImplicitIntersection(operand) => {
                self.eval_implicit_intersection(operand)
            }
        }
    }

    fn resolve_reference(&mut self, reference: &BoundReference) -> Value {
        match &reference.resolution {
            ReferenceResolution::Local(SheetTarget::Single {
                sheet_id,
                sheet_name,
            }) => Value::Reference(Reference::single(
                sheet_id.clone(),
                sheet_name.clone(),
                normalize_range(reference.bounds),
            )),
            ReferenceResolution::Local(SheetTarget::ThreeD {
                sheet_ids,
                sheet_names,
                ..
            }) => {
                let mut areas = Vec::with_capacity(sheet_ids.len());
                for (sheet_id, sheet_name) in sheet_ids.iter().zip(sheet_names.iter()) {
                    areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(reference.bounds),
                    ));
                }
                if areas.is_empty() {
                    Value::Error(ExcelError::Ref)
                } else {
                    Value::Reference(Reference::from_areas(areas))
                }
            }
            ReferenceResolution::External { target, .. } => {
                self.push_diag(
                    DIAG_UNSUPPORTED,
                    Severity::Error,
                    format!(
                        "external workbook reference {} is not evaluated",
                        target.display_label()
                    ),
                );
                Value::Error(ExcelError::Ref)
            }
            ReferenceResolution::Unresolved(_) => Value::Error(ExcelError::Ref),
        }
    }

    fn resolve_structured_reference(&self, structured: &BoundStructuredReference) -> Value {
        if !matches!(structured.status, StructuredStatus::Resolved) {
            return Value::Error(ExcelError::Ref);
        }
        let (Some(sheet_id), Some(sheet_name), Some(bounds)) = (
            structured.sheet_id.as_ref(),
            structured.sheet_name.as_ref(),
            structured.bounds,
        ) else {
            return Value::Error(ExcelError::Ref);
        };
        Value::Reference(Reference::single(
            sheet_id.clone(),
            sheet_name.clone(),
            normalize_range(bounds),
        ))
    }

    fn eval_name(&mut self, name: &BoundName) -> Result<Value, EvalError> {
        match &name.resolution {
            NameResolution::Defined {
                name: canonical,
                scope,
                definition,
                refers_to,
                ..
            } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    let value = self.reference_targets_value(targets);
                    if let Value::Reference(reference) = &value {
                        self.record_precedent_of_reference(reference);
                    }
                    Ok(value)
                }
                DefinedNameDefinition::Value { .. } => {
                    self.eval_defined_name_value(canonical, scope, refers_to)
                }
                DefinedNameDefinition::Opaque { code, message } => {
                    self.push_diag(
                        DIAG_NAME_OPAQUE,
                        Severity::Error,
                        format!("defined name '{canonical}' is opaque ({code}: {message})"),
                    );
                    Ok(Value::Error(ExcelError::Name))
                }
            },
            NameResolution::External { target, .. } => {
                self.push_diag(
                    DIAG_UNSUPPORTED,
                    Severity::Error,
                    format!(
                        "external name reference {} is not evaluated",
                        target.display_label()
                    ),
                );
                Ok(Value::Error(ExcelError::Ref))
            }
            NameResolution::Unresolved { .. } => Ok(Value::Error(ExcelError::Name)),
        }
    }

    fn reference_targets_value(&self, targets: &[DefinedNameTarget]) -> Value {
        if targets.is_empty() {
            return Value::Error(ExcelError::Ref);
        }
        let mut areas = Vec::new();
        for target in targets {
            match target {
                DefinedNameTarget::Reference(reference) => match &reference.resolution {
                    ReferenceResolution::Local(SheetTarget::Single {
                        sheet_id,
                        sheet_name,
                    }) => areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(reference.bounds),
                    )),
                    ReferenceResolution::Local(SheetTarget::ThreeD {
                        sheet_ids,
                        sheet_names,
                        ..
                    }) => {
                        for (sheet_id, sheet_name) in sheet_ids.iter().zip(sheet_names.iter()) {
                            areas.push(crate::value::Area::new(
                                sheet_id.clone(),
                                sheet_name.clone(),
                                normalize_range(reference.bounds),
                            ));
                        }
                    }
                    ReferenceResolution::External { .. } | ReferenceResolution::Unresolved(_) => {
                        return Value::Error(ExcelError::Ref);
                    }
                },
                DefinedNameTarget::Structured(structured) => {
                    if !matches!(structured.status, StructuredStatus::Resolved) {
                        return Value::Error(ExcelError::Ref);
                    }
                    let (Some(sheet_id), Some(sheet_name), Some(bounds)) = (
                        structured.sheet_id.as_ref(),
                        structured.sheet_name.as_ref(),
                        structured.bounds,
                    ) else {
                        return Value::Error(ExcelError::Ref);
                    };
                    areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(bounds),
                    ));
                }
                DefinedNameTarget::External { .. } => return Value::Error(ExcelError::Ref),
            }
        }
        if areas.is_empty() {
            Value::Error(ExcelError::Ref)
        } else {
            Value::Reference(Reference::from_areas(areas))
        }
    }

    fn eval_defined_name_value(
        &mut self,
        canonical_name: &str,
        scope: &DefinedNameScope,
        refers_to: &str,
    ) -> Result<Value, EvalError> {
        let key = NameKey {
            scope: scope.clone(),
            name: canonical_name.to_lowercase(),
        };
        if self.name_stack.contains(&key) {
            self.push_diag(
                DIAG_CYCLE,
                Severity::Error,
                format!("circular defined-name reference involving '{canonical_name}'"),
            );
            return Ok(Value::Error(ExcelError::Ref));
        }
        if self.name_stack.len() >= self.limits.max_formula_depth as usize {
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let context_sheet = match scope {
            DefinedNameScope::Sheet(sheet_id) => self
                .workbook
                .sheet(sheet_id)
                .map(|sheet| (sheet_id.clone(), sheet.name().as_str().to_owned())),
            DefinedNameScope::Workbook => self
                .workbook
                .sheets()
                .first()
                .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned())),
        };
        let Some((sheet_id, sheet_name)) = context_sheet else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        self.name_stack.push(key);
        let bind_result = self.bind_runtime(&sheet_id, refers_to, None);
        let BindResult {
            bound, diagnostics, ..
        } = bind_result;
        self.diagnostics.extend(diagnostics);
        let result = if let Some(bound) = bound {
            let saved = self.replace_context(
                &sheet_id,
                &sheet_name,
                None,
                FormulaContext::DynamicArray,
                Vec::new(),
            );
            let eval_result = self.eval_expr(&bound.root);
            self.restore_context(saved);
            eval_result
        } else {
            Ok(Value::Error(ExcelError::Name))
        };
        self.name_stack.pop();
        result
    }

    fn eval_local_ref(&mut self, local: &LocalRef) -> Value {
        for frame in self.frames.iter().rev() {
            if let Some(value) = frame.get(&local.id) {
                return value.clone();
            }
        }
        self.push_diag(
            crate::binder::DIAG_NAME_UNKNOWN,
            Severity::Error,
            format!(
                "local name '{}' is not bound in the runtime scope",
                local.name
            ),
        );
        Value::Error(ExcelError::Name)
    }

    fn eval_let(
        &mut self,
        bindings: &[crate::ir::LocalBinding],
        body: &BoundExpr,
    ) -> Result<Value, EvalError> {
        let frame = BTreeMap::new();
        self.frames.push(frame);
        let mut outcome: Result<Value, EvalError> = Ok(Value::Missing);
        for binding in bindings {
            match self.eval_expr(&binding.value) {
                Ok(value) => {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.insert(binding.id, value);
                    }
                }
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        if outcome.is_ok() {
            outcome = self.eval_expr(body);
        }
        self.frames.pop();
        outcome
    }

    fn eval_lambda(&mut self, params: &[crate::ir::LambdaParam], body: &BoundExpr) -> Value {
        let mut captured = BTreeMap::new();
        for frame in &self.frames {
            for (id, value) in frame {
                captured.insert(*id, value.clone());
            }
        }
        let closure = LambdaClosure::new(
            params.to_vec(),
            body.clone(),
            self.current_sheet_id.clone(),
            self.current_sheet_name.clone(),
            self.current_anchor,
            self.current_context,
            captured,
        );
        Value::lambda(closure)
    }

    fn eval_array_constant(&mut self, array: &crate::ir::BoundArray) -> Result<Value, EvalError> {
        if array.rows.is_empty() {
            return Ok(Value::Error(ExcelError::Calc));
        }
        let Some(first_row) = array.rows.first() else {
            return Ok(Value::Error(ExcelError::Calc));
        };
        let cols = first_row.len();
        if cols == 0 {
            return Ok(Value::Error(ExcelError::Value));
        }
        let rows = array.rows.len();
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells,
                limit: self.limits.max_array_cells,
            });
        }
        if array.rows.iter().any(|row| row.len() != cols) {
            return Ok(Value::Error(ExcelError::Value));
        }
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for row in &array.rows {
            for item in row {
                let value = self.eval_expr(item)?;
                let value = self.deref_final(value)?;
                let value = match value {
                    Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                        Value::Error(ExcelError::Value)
                    }
                    other => other,
                };
                values.push(value);
            }
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(Value::Array(array)),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Value::Error(ExcelError::Value)),
        }
    }

    fn eval_implicit_intersection(&mut self, operand: &BoundExpr) -> Result<Value, EvalError> {
        let raw = self.eval_expr(operand)?;
        match raw {
            Value::Error(error) => Ok(Value::Error(error)),
            Value::Reference(reference) => {
                let anchor = self.current_anchor;
                for area in reference.areas() {
                    let top = area.top_left();
                    let bottom = area.bottom_right();
                    let single_col = top.col() == bottom.col();
                    let single_row = top.row() == bottom.row();
                    if let Some(anchor) = anchor {
                        if single_col
                            && area.sheet_id == self.current_sheet_id
                            && area.bounds.contains(anchor)
                        {
                            return self.eval_cell_inner(&area.sheet_id, anchor);
                        }
                        if single_col
                            && anchor.row() >= top.row()
                            && anchor.row() <= bottom.row()
                            && let Ok(addr) = CellAddr::new(anchor.row(), top.col())
                        {
                            return self.eval_cell_inner(&area.sheet_id, addr);
                        }
                        if single_row
                            && anchor.col() >= top.col()
                            && anchor.col() <= bottom.col()
                            && let Ok(addr) = CellAddr::new(top.row(), anchor.col())
                        {
                            return self.eval_cell_inner(&area.sheet_id, addr);
                        }
                        if area.bounds.contains(anchor) {
                            return self.eval_cell_inner(&area.sheet_id, anchor);
                        }
                    }
                    if area.is_single_cell() {
                        return self.eval_cell_inner(&area.sheet_id, top);
                    }
                }
                Ok(Value::Error(ExcelError::Value))
            }
            Value::Array(array) => {
                if array.len() == 1 {
                    Ok(array
                        .get(0, 0)
                        .cloned()
                        .unwrap_or(Value::Error(ExcelError::Value)))
                } else {
                    Ok(Value::Error(ExcelError::Value))
                }
            }
            other => self.deref_final(other),
        }
    }

    fn eval_call(
        &mut self,
        callee: Option<&BoundExpr>,
        target: &CallTarget,
        args: &[BoundExpr],
    ) -> Result<Value, EvalError> {
        match target {
            CallTarget::Function(symbol) => self.eval_function_call(symbol, args),
            CallTarget::Local(local) => {
                let callable = self.eval_local_ref(local);
                if let Value::Error(error) = callable {
                    return Ok(Value::Error(error));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let value = self.eval_expr(arg)?;
                    values.push(self.deref_final(value)?);
                }
                self.invoke_lambda(&callable, &values)
            }
            CallTarget::Expression => {
                let Some(callee) = callee else {
                    return Ok(Value::Error(ExcelError::Value));
                };
                let callable = self.eval_expr(callee)?;
                let callable = self.deref_final(callable)?;
                if let Value::Error(error) = callable {
                    return Ok(Value::Error(error));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let value = self.eval_expr(arg)?;
                    values.push(self.deref_final(value)?);
                }
                self.invoke_lambda(&callable, &values)
            }
        }
    }

    fn eval_function_call(
        &mut self,
        symbol: &FunctionSymbol,
        args: &[BoundExpr],
    ) -> Result<Value, EvalError> {
        let resolved = {
            let registry = self.registry;
            let entry = registry
                .lookup(&symbol.canonical_name)
                .or_else(|| registry.lookup(&symbol.raw_name));
            entry.map(|entry| (entry.metadata(), entry.function()))
        };
        let Some((metadata, function)) = resolved else {
            self.push_diag(
                DIAG_FUNCTION_UNKNOWN,
                Severity::Error,
                format!("unknown function '{}'", symbol.raw_name),
            );
            return Ok(Value::Error(ExcelError::Name));
        };
        if !metadata.accepts_arity(args.len()) {
            self.push_diag(
                DIAG_FUNCTION_ARITY,
                Severity::Error,
                format!(
                    "function {} called with {} argument(s); expected {}..{}",
                    metadata.canonical_name,
                    args.len(),
                    metadata.min_args,
                    metadata
                        .max_args
                        .map_or_else(|| "unbounded".to_owned(), |max| max.to_string())
                ),
            );
            return Ok(Value::Error(ExcelError::Value));
        }
        // Include argument time, but count only calls that reach the implementation.
        let start = self
            .profile
            .as_ref()
            .filter(|_| symbol.origin == crate::functions::FunctionOrigin::Builtin)
            .map(|(now, _)| (now(), self.child_ms));
        let call_args: Vec<CallArg<'_>> = match metadata.arg_mode {
            crate::registry::ArgMode::Value => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_expr(arg)?;
                    // Defer only the table read when the remaining arguments
                    // are literals. Keep eager evaluation and error order otherwise.
                    let defer = call_args.len() == 1
                        && self.registry.builtin_only
                        && matches!(metadata.canonical_name.as_str(), "VLOOKUP" | "HLOOKUP")
                        && !matches!(call_args.first(), Some(CallArg::Value(Value::Error(_))))
                        && matches!(args[2].kind, BoundExprKind::Number(n) if n >= 1. && n <= u32::MAX as f64)
                        && args.get(3).is_none_or(|a| {
                            matches!(
                                a.kind,
                                BoundExprKind::Boolean(_)
                                    | BoundExprKind::Missing
                                    | BoundExprKind::Number(_)
                            )
                        })
                        && matches!(&value, Value::Reference(r) if r.single_area().is_some_and(|a| !a.is_single_cell()));
                    let value = if defer {
                        value
                    } else {
                        self.deref_final(value)?
                    };
                    call_args.push(CallArg::Value(value));
                }
                call_args
            }
            crate::registry::ArgMode::Reference => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_expr(arg)?;
                    call_args.push(CallArg::Value(value));
                }
                call_args
            }
            crate::registry::ArgMode::Lazy => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                    } else {
                        call_args.push(CallArg::Lazy(arg));
                    }
                }
                call_args
            }
        };
        let result = function.call(self, &call_args);
        if let Some((start, previous)) = start
            && let Some((now, profile)) = self.profile.as_mut()
        {
            let elapsed = now() - start;
            let own = (elapsed - (self.child_ms - previous)).max(0.);
            self.child_ms = previous + elapsed;
            *profile
                .exclusive_ms
                .entry(symbol.canonical_name.clone())
                .or_default() += own;
            let stat = profile
                .functions
                .entry(symbol.canonical_name.clone())
                .or_default();
            stat.0 += 1;
            stat.1 += elapsed;
        }
        match result {
            Ok(value) => Ok(value),
            Err(FunctionError::Excel(error)) => Ok(Value::Error(error)),
            Err(FunctionError::Eval(error)) => Err(error),
        }
    }

    fn invoke_lambda(&mut self, callable: &Value, args: &[Value]) -> Result<Value, EvalError> {
        let closure = match callable {
            Value::Lambda(closure) => Arc::clone(closure),
            Value::Error(error) => return Ok(Value::Error(*error)),
            _ => return Ok(Value::Error(ExcelError::Value)),
        };
        if args.len() > closure.params.len() {
            return Ok(Value::Error(ExcelError::Value));
        }
        self.lambda_depth = self.lambda_depth.saturating_add(1);
        if self.lambda_depth > self.limits.max_formula_depth {
            self.lambda_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let mut param_frame = BTreeMap::new();
        for (index, param) in closure.params.iter().enumerate() {
            let value = args.get(index).cloned().unwrap_or(Value::Missing);
            param_frame.insert(param.id, value);
        }
        let frames = vec![closure.captured.clone(), param_frame];
        let saved = self.replace_context(
            &closure.sheet_id,
            &closure.sheet_name,
            closure.anchor,
            closure.context,
            frames,
        );
        let result = match self.eval_expr(&closure.body) {
            Ok(value) => self.deref_final(value),
            Err(error) => Err(error),
        };
        self.restore_context(saved);
        self.lambda_depth -= 1;
        result
    }

    pub(crate) fn evaluate_cycle_member(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        if let Some(value) = self.overlays.get(&key) {
            return Ok(value.clone());
        }
        let bound: BoundFormula = {
            let prebound_entry = self.prebound.and_then(|prebound| prebound.get(&key));
            match prebound_entry {
                Some(PreboundCell::Bound(index)) => {
                    if let Some(bound) = self
                        .bound_workbook
                        .and_then(|workbook| workbook.formulas.get(*index))
                        .and_then(|entry| entry.result.bound.as_ref())
                    {
                        bound.clone()
                    } else {
                        return Ok(Value::Error(ExcelError::Value));
                    }
                }
                Some(PreboundCell::Opaque) | None => {
                    let raw = self
                        .workbook
                        .sheet(sheet_id)
                        .and_then(|sheet| sheet.data().get_compact(addr))
                        .as_deref()
                        .and_then(|cell| cell.formula())
                        .map(|formula| formula.raw_text().to_owned());
                    let Some(raw) = raw else {
                        return Ok(Value::Empty);
                    };
                    let result = self.bind_runtime(sheet_id, &raw, Some(addr));
                    let BindResult {
                        bound, diagnostics, ..
                    } = result;
                    self.diagnostics.extend(diagnostics);
                    match bound {
                        Some(bound) => bound,
                        None => return Ok(Value::Error(ExcelError::Value)),
                    }
                }
            }
        };
        if self.track_evaluated {
            self.evaluated_formula_cells.insert(key.clone());
        }
        let saved = self.replace_context(
            &bound.sheet_id,
            &bound.sheet_name,
            bound.anchor.or(Some(addr)),
            bound.context,
            Vec::new(),
        );
        if self.trace_enabled {
            self.trace_stack.push(key.clone());
        }
        let raw_result = self.eval_bound_root(&bound);
        let processed = match raw_result {
            Ok(value) => match self.deref_final(value) {
                Ok(Value::Array(array)) => Ok(array
                    .get(0, 0)
                    .cloned()
                    .unwrap_or(Value::Error(ExcelError::Calc))),
                Ok(value) => Ok(value),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        if self.trace_enabled {
            self.trace_stack.pop();
        }
        self.restore_context(saved);
        processed
    }

    fn resolve_reference_text_inner(&mut self, text: &str) -> Result<Value, EvalError> {
        self.reference_resolution_depth = self.reference_resolution_depth.saturating_add(1);
        if self.reference_resolution_depth > self.limits.max_formula_depth {
            self.reference_resolution_depth = self.reference_resolution_depth.saturating_sub(1);
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let result = self.resolve_reference_text_depth(text);
        self.reference_resolution_depth = self.reference_resolution_depth.saturating_sub(1);
        result
    }

    fn resolve_reference_text_depth(&mut self, text: &str) -> Result<Value, EvalError> {
        self.fuel.consume(1)?;
        let sheet_id = self.current_sheet_id.clone();
        let anchor = self.current_anchor;
        let raw = format!("={text}");
        let result = self.bind_runtime(&sheet_id, &raw, anchor);
        let Some(bound) = result.bound else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        if !is_reference_like_root(&bound.root) {
            return Ok(Value::Error(ExcelError::Ref));
        }
        let saved = self.replace_context(
            &bound.sheet_id,
            &bound.sheet_name,
            bound.anchor.or(anchor),
            bound.context,
            Vec::new(),
        );
        let eval_result = self.eval_expr(&bound.root);
        self.restore_context(saved);
        match eval_result {
            Ok(Value::Reference(reference)) => Ok(Value::Reference(reference)),
            Ok(Value::Error(_) | _) => Ok(Value::Error(ExcelError::Ref)),
            Err(error) => Err(error),
        }
    }
}

fn is_reference_like_root(expr: &BoundExpr) -> bool {
    match &expr.kind {
        BoundExprKind::Reference(_)
        | BoundExprKind::StructuredReference(_)
        | BoundExprKind::Name(_)
        | BoundExprKind::Spill { .. }
        | BoundExprKind::ImplicitIntersection(_) => true,
        BoundExprKind::Binary { op, .. } => {
            matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union)
        }
        BoundExprKind::Call { target, .. } => match target {
            CallTarget::Function(symbol) => {
                let canonical = crate::functions::canonical_function_name(&symbol.canonical_name);
                crate::functions::is_dynamic_function(&canonical)
            }
            CallTarget::Local(_) | CallTarget::Expression => false,
        },
        _ => false,
    }
}

fn apply_reference_operator(op: BinaryOp, left: Value, right: Value) -> Value {
    if let Value::Error(error) = left {
        return Value::Error(error);
    }
    if let Value::Error(error) = right {
        return Value::Error(error);
    }
    let (Value::Reference(left_reference), Value::Reference(right_reference)) = (left, right)
    else {
        return Value::Error(ExcelError::Value);
    };
    match op {
        BinaryOp::Range => {
            let (Some(left_area), Some(right_area)) =
                (left_reference.single_area(), right_reference.single_area())
            else {
                return Value::Error(ExcelError::Value);
            };
            if left_area.sheet_id != right_area.sheet_id {
                return Value::Error(ExcelError::Ref);
            }
            let ltop = left_area.top_left();
            let lbottom = left_area.bottom_right();
            let rtop = right_area.top_left();
            let rbottom = right_area.bottom_right();
            let top_row = ltop.row().min(rtop.row());
            let top_col = ltop.col().min(rtop.col());
            let bottom_row = lbottom.row().max(rbottom.row());
            let bottom_col = lbottom.col().max(rbottom.col());
            let (Some(top_left), Some(bottom_right)) = (
                CellAddr::new(top_row, top_col).ok(),
                CellAddr::new(bottom_row, bottom_col).ok(),
            ) else {
                return Value::Error(ExcelError::Ref);
            };
            match RangeRef::cells(CellRef::new(top_left), CellRef::new(bottom_right)) {
                Ok(bounds) => Value::Reference(Reference::single(
                    left_area.sheet_id.clone(),
                    left_area.sheet_name.clone(),
                    bounds,
                )),
                Err(_) => Value::Error(ExcelError::Ref),
            }
        }
        BinaryOp::Intersect => {
            let mut areas = Vec::new();
            for left_area in left_reference.areas() {
                for right_area in right_reference.areas() {
                    if left_area.sheet_id != right_area.sheet_id {
                        continue;
                    }
                    let ltop = left_area.top_left();
                    let lbottom = left_area.bottom_right();
                    let rtop = right_area.top_left();
                    let rbottom = right_area.bottom_right();
                    let top_row = ltop.row().max(rtop.row());
                    let top_col = ltop.col().max(rtop.col());
                    let bottom_row = lbottom.row().min(rbottom.row());
                    let bottom_col = lbottom.col().min(rbottom.col());
                    if top_row > bottom_row || top_col > bottom_col {
                        continue;
                    }
                    let (Some(top_left), Some(bottom_right)) = (
                        CellAddr::new(top_row, top_col).ok(),
                        CellAddr::new(bottom_row, bottom_col).ok(),
                    ) else {
                        continue;
                    };
                    if let Ok(bounds) =
                        RangeRef::cells(CellRef::new(top_left), CellRef::new(bottom_right))
                    {
                        areas.push(crate::value::Area::new(
                            left_area.sheet_id.clone(),
                            left_area.sheet_name.clone(),
                            bounds,
                        ));
                    }
                }
            }
            if areas.is_empty() {
                Value::Error(ExcelError::Null)
            } else {
                Value::Reference(Reference::from_areas(areas))
            }
        }
        BinaryOp::Union => {
            let mut areas = left_reference.areas().to_vec();
            for area in right_reference.areas() {
                if !areas.contains(area) {
                    areas.push(area.clone());
                }
            }
            if areas.is_empty() {
                Value::Error(ExcelError::Ref)
            } else {
                Value::Reference(Reference::from_areas(areas))
            }
        }
        _ => Value::Error(ExcelError::Value),
    }
}

impl FunctionContext for Evaluator<'_> {
    fn evaluate(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError> {
        match arg {
            CallArg::Missing => Ok(Value::Missing),
            CallArg::Value(value) => Ok(value.clone()),
            CallArg::Lazy(expr) => self.eval_expr(expr),
        }
    }

    fn evaluate_value(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError> {
        let value = self.evaluate(arg)?;
        self.deref_final(value)
    }

    fn consume_fuel(&mut self, steps: u64) -> Result<(), EvalError> {
        self.fuel.consume(steps)
    }

    fn locale(&self) -> &Locale {
        self.environment.locale()
    }

    fn date_system(&self) -> DateSystem {
        self.workbook.calc_settings().date_system()
    }

    fn workbook(&self) -> &Workbook {
        self.workbook
    }

    fn current_sheet_id(&self) -> &SheetId {
        &self.current_sheet_id
    }

    fn current_sheet_name(&self) -> &str {
        &self.current_sheet_name
    }

    fn current_address(&self) -> Option<CellAddr> {
        self.current_anchor
    }

    fn cell_value(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<Value, EvalError> {
        self.eval_cell_inner(sheet_id, addr)
    }

    fn is_formula_cell(&self, sheet_id: &SheetId, addr: CellAddr) -> bool {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
            .as_deref()
            .and_then(|cell| cell.formula())
            .is_some()
    }

    fn cell_formula_mentions(
        &self,
        sheet_id: &SheetId,
        addr: CellAddr,
        function_names: &[&str],
    ) -> bool {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.cell(addr))
            .and_then(|cell| cell.formula())
            .is_some_and(|formula| {
                crate::functions::formula_mentions_function(formula.raw_text(), function_names)
            })
    }

    fn formula_text(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<String> {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
            .as_deref()
            .and_then(|cell| cell.formula())
            .map(|formula| formula.raw_text().to_owned())
    }

    fn reference_to_array(&mut self, reference: &Reference) -> Result<Array, EvalError> {
        self.reference_to_array_inner(reference)
    }

    fn make_array(&self, rows: usize, cols: usize, values: Vec<Value>) -> Result<Array, EvalError> {
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(array),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }

    fn call_lambda(&mut self, callable: &Value, args: Vec<Value>) -> Result<Value, EvalError> {
        self.invoke_lambda(callable, &args)
    }

    fn environment(&self) -> &dyn CalcEnvironment {
        self.environment
    }

    fn environment_mut(&mut self) -> &mut dyn CalcEnvironment {
        self.environment
    }

    fn capability(&self, name: &str) -> Option<String> {
        self.environment.capability(name)
    }

    fn record_capability_issue(&mut self, function: &str, capability: &str) {
        let location = match self.current_anchor {
            Some(addr) => DiagnosticLocation::sheet_cell(self.current_sheet_name.clone(), addr),
            None => DiagnosticLocation::sheet(self.current_sheet_name.clone()),
        };
        self.diagnostics.push(Diagnostic::new(
            crate::error::DIAG_CAPABILITY_UNAVAILABLE,
            Severity::Warning,
            DiagnosticCategory::Capability,
            format!(
                "function {function} needs host capability '{capability}', which is unavailable or denied"
            ),
            location,
        ));
    }

    fn max_array_cells(&self) -> u64 {
        self.limits.max_array_cells
    }

    fn record_dynamic_reference(&mut self, function: &str, reference: &Reference) {
        let function_name = function.to_ascii_uppercase();
        let Some(key) = self.current_trace_key() else {
            return;
        };
        for area in reference.areas() {
            let trace = DynamicReferenceTrace {
                function: function_name.clone(),
                sheet_id: area.sheet_id.clone(),
                sheet_name: area.sheet_name.clone(),
                bounds: normalize_range(area.bounds),
            };
            let entry = self.dynamic_references.entry(key.clone()).or_default();
            if !entry.contains(&trace) {
                if self.dynamic_edge_count >= self.max_dynamic_edges {
                    self.dynamic_truncated = true;
                } else {
                    entry.insert(trace.clone());
                    self.dynamic_edge_count += 1;
                }
            }
            self.trace_push_dynamic(trace);
        }
    }

    fn resolve_reference_text(&mut self, text: &str) -> Result<Value, EvalError> {
        self.resolve_reference_text_inner(text)
    }

    fn indexed_position(
        &mut self,
        area: &crate::value::Area,
        horizontal: bool,
        key: &Value,
        approximate: bool,
        table_read: bool,
    ) -> Option<usize> {
        self.find_key(area, horizontal, key, approximate, table_read)
    }

    fn stored_sum(&mut self, reference: &Reference) -> Result<Option<f64>, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(None);
        };
        if !self.overlays.is_empty()
            || !self.cycle_overrides.is_empty()
            || !self.spill_child_values.is_empty()
            || !self.known_spill_owner.is_empty()
        {
            return Ok(None);
        }
        let Some(sheet) = self.workbook.sheet(&area.sheet_id) else {
            return Ok(None);
        };
        if !self.trace_covers(area) {
            return Ok(None);
        }
        let mut bounds = area.bounds;
        let mut sum = -0.0;
        let mut count = 0u64;
        // Only append complete rows. This preserves the order of floating point additions.
        // Keep independent ordered prefixes for interleaved subtotal columns.
        let slot = self.sums.iter().position(|(old, _, _)| {
            old.sheet_id == area.sheet_id
                && old.bounds.top_left() == bounds.top_left()
                && old.bounds.bottom_right().col() == bounds.bottom_right().col()
        });
        if let Some((old, total, cells)) = slot.and_then(|i| self.sums.get(i))
            && old.bounds.bottom_right().row() <= bounds.bottom_right().row()
        {
            if let Some((_, p)) = &mut self.profile {
                p.sum_hits += 1;
            }
            if old.bounds == bounds {
                self.fuel.consume(2 * cells)?;
                return Ok(Some(*total));
            }
            sum = *total;
            count = *cells;
            let Ok(tail) =
                CellAddr::new(old.bounds.bottom_right().row() + 1, bounds.top_left().col())
                    .and_then(|start| RangeRef::from_addrs(start, bounds.bottom_right()))
            else {
                return Ok(None);
            };
            bounds = tail;
        }
        for (addr, cell) in sheet.data().iter_range_compact(bounds) {
            sum += match cell.content() {
                CellContent::Value(teburu_core::CellValue::Number(n)) => *n,
                // Only completed nodes are stable for this pass. Never read a file cache.
                CellContent::Formula(_) => {
                    let Some(Value::Number(n)) =
                        self.scheduled_values.get(&(area.sheet_id.clone(), addr))
                    else {
                        return Ok(None);
                    };
                    *n
                }
                _ => return Ok(None),
            };
            count += 1;
        }
        // The slow path charges once for each populated coordinate and once for its value.
        self.fuel.consume(2 * count)?;
        if let Some(i) = slot {
            self.sums[i] = (area.clone(), sum, count);
        } else {
            if self.sums.len() == 32 {
                self.sums.remove(0);
            }
            self.sums.push((area.clone(), sum, count));
        }
        Ok(Some(sum))
    }

    fn populated_cells_in_reference(&self, reference: &Reference) -> Vec<(SheetId, CellAddr)> {
        if self.spill_child_values.is_empty()
            && self.overlays.is_empty()
            && self.cycle_overrides.is_empty()
            && let Some(area) = reference.single_area()
        {
            let Some(sheet) = self.workbook.sheet(&area.sheet_id) else {
                return Vec::new();
            };
            return sheet
                .data()
                .keys_range(area.bounds)
                .map(|addr| (area.sheet_id.clone(), addr))
                .collect();
        }
        let mut targets = BTreeSet::new();
        for area in reference.areas() {
            if let Some(sheet) = self.workbook.sheet(&area.sheet_id) {
                for addr in sheet.data().keys_range(area.bounds) {
                    targets.insert((area.sheet_id.clone(), addr));
                }
            }
            for key in self.spill_child_values.keys() {
                if key.0 == area.sheet_id && area.bounds.contains(key.1) {
                    targets.insert(key.clone());
                }
            }
            for key in self.overlays.keys() {
                if key.0 == area.sheet_id && area.bounds.contains(key.1) {
                    targets.insert(key.clone());
                }
            }
            for key in self.cycle_overrides.keys() {
                if key.0 == area.sheet_id && area.bounds.contains(key.1) {
                    targets.insert(key.clone());
                }
            }
        }
        targets.into_iter().collect()
    }
}

/// Convenience: bind and evaluate formula text without a cell anchor.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_formula(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    sheet_id: &SheetId,
    raw_formula: &str,
) -> Result<Evaluation, EvalError> {
    let mut evaluator = Evaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_formula(sheet_id, raw_formula)
}

/// Convenience: bind and evaluate formula text with an explicit cell anchor.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_formula_at(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    sheet_id: &SheetId,
    anchor: Option<CellAddr>,
    raw_formula: &str,
) -> Result<Evaluation, EvalError> {
    let mut evaluator = Evaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_formula_at(sheet_id, anchor, raw_formula)
}

/// Convenience: bind a pre-parsed AST and evaluate it in a cell context.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub fn evaluate_formula_ast(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    sheet_id: &SheetId,
    anchor: Option<CellAddr>,
    raw_formula: &str,
    root: &Expr,
) -> Result<Evaluation, EvalError> {
    let mut evaluator = Evaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_ast(sheet_id, anchor, raw_formula, root)
}

/// Builds binder options from core limits and registry custom-function names.
pub(crate) fn bind_options_for(
    registry: &FunctionRegistry,
    limits: &Limits,
    anchor: Option<CellAddr>,
) -> BindOptions {
    let formula_limits = teburu_formula::Limits {
        max_nesting_depth: usize::try_from(limits.max_formula_depth).unwrap_or(usize::MAX),
        max_ast_nodes: usize::try_from(limits.max_formula_ast_nodes).unwrap_or(usize::MAX),
        ..teburu_formula::Limits::default()
    };
    let mut options = BindOptions::new()
        .with_limits(formula_limits)
        .with_extra_functions(registry.extra_function_names());
    options.anchor = anchor;
    options
}
