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

mod cache;
mod calls;
mod context;
mod expression;
mod index;
mod locals;
mod operators;
mod references;

use operators::{apply_reference_operator, is_reference_like_root};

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
