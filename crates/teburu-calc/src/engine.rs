//! Incremental workbook calculation engine and session API.
//!
//! [`WorkbookSession`] owns a workbook plus a cloned [`FunctionRegistry`],
//! injected [`CalcEnvironment`], limits, engine options, a deterministic
//! [`CalcGraph`], spill layout, and cached evaluation results. It supports cell
//! edits, runtime overlays, full recalculation, and incremental dirty-subgraph
//! recalculation with revision/epoch tracking.
//!
//! The incremental engine guarantees that incremental results (values, spills,
//! dynamic edges, diagnostics) equal a fresh full recalculation for the same
//! workbook, overlays, environment state, and options. Iterative circular
//! calculation follows workbook `calcPr` settings (`iterate`, `iterateCount`,
//! `iterateDelta`).
//!
//! # Determinism and limits
//!
//! - All ordering is deterministic (sheet-tab/row-major node ids, sorted
//!   maps/sets, stable SCC tie-breaks). No randomized hashing is observable.
//! - Dynamic-reference and spill stabilization passes are bounded by
//!   [`EngineOptions::max_dynamic_passes`] and
//!   [`EngineOptions::max_stabilization_passes`]; exhaustion yields
//!   deterministic diagnostics while retaining the last values.
//! - Spill children are bounded by [`EngineOptions::max_spill_cells`] and array
//!   results by `Limits::max_array_cells`.
//! - Traces are bounded by [`EngineOptions::max_trace_entries`].
//! - Documented limitations: array results inside an iterative circular SCC are
//!   iterated using their top-left scalar value (cyclic spill materialization is
//!   not supported); iterative sweeps use deterministic Gauss-Seidel node order
//!   rather than an Excel oracle; overlapping spill ranges that do not include
//!   each other's anchor are resolved deterministically in calculation order
//!   (unverified Excel parity).

mod full;
mod incremental;
mod iteration;
mod trace;

pub(crate) use full::run_full_evaluation;
use iteration::run_iterative_scc;
use trace::{attach_spill_trace, build_trace};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_core::address::CellAddr;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::sheet::{Cell, Formula as CoreFormula};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{CalcSettings, Workbook};

use crate::binder::{BoundWorkbook, bind_measured_workbook};
use crate::env::{CalcEnvironment, MockEnvironment};
use crate::error::{
    DIAG_DYNAMIC_PASS_LIMIT, DIAG_ITERATIVE_MAX_ITERATIONS, DIAG_ITERATIVE_OSCILLATION,
    DIAG_STABILIZATION_LIMIT, EvalError,
};
use crate::eval::{CellKey, Evaluator, PreboundCell, bind_options_for};
use crate::graph::{CalcGraph, CalcNodeId, build_calc_graph};
use crate::registry::FunctionRegistry;
use crate::spill::{SpillInfo, SpillState};
use crate::trace::{CellTrace, CycleTrace, DynamicEdge, DynamicReferenceTrace, EvaluationTrace};
use crate::value::Value;
use crate::workbook_eval::WorkbookEvaluation;

/// Default maximum spill/stabilization passes.
pub const DEFAULT_MAX_STABILIZATION_PASSES: u32 = 8;
/// Default maximum dynamic-reference update passes.
pub const DEFAULT_MAX_DYNAMIC_PASSES: u32 = 8;
/// Default maximum total spill child cells across a workbook pass.
pub const DEFAULT_MAX_SPILL_CELLS: u64 = 1_000_000;
/// Default maximum bounded trace entries.
pub const DEFAULT_MAX_TRACE_ENTRIES: usize = 256;
/// Default maximum dynamic dependency edges retained.
pub const DEFAULT_MAX_DYNAMIC_EDGES: usize = 1024;

/// Engine options controlling dynamic passes, spill stabilization, budgets, and
/// trace collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOptions {
    max_stabilization_passes: u32,
    max_dynamic_passes: u32,
    max_spill_cells: u64,
    max_trace_entries: usize,
    tracing: bool,
    max_dynamic_edges: usize,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            max_stabilization_passes: DEFAULT_MAX_STABILIZATION_PASSES,
            max_dynamic_passes: DEFAULT_MAX_DYNAMIC_PASSES,
            max_spill_cells: DEFAULT_MAX_SPILL_CELLS,
            max_trace_entries: DEFAULT_MAX_TRACE_ENTRIES,
            tracing: true,
            max_dynamic_edges: DEFAULT_MAX_DYNAMIC_EDGES,
        }
    }
}

impl EngineOptions {
    /// Creates default engine options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the maximum spill/dependency stabilization passes.
    #[must_use]
    pub const fn with_max_stabilization_passes(mut self, passes: u32) -> Self {
        self.max_stabilization_passes = passes;
        self
    }

    /// Sets the maximum dynamic-reference update passes.
    #[must_use]
    pub const fn with_max_dynamic_passes(mut self, passes: u32) -> Self {
        self.max_dynamic_passes = passes;
        self
    }

    /// Sets the maximum total spill child cells materialized across a pass.
    #[must_use]
    pub const fn with_max_spill_cells(mut self, cells: u64) -> Self {
        self.max_spill_cells = cells;
        self
    }

    /// Sets the maximum number of bounded trace cell entries.
    #[must_use]
    pub const fn with_max_trace_entries(mut self, entries: usize) -> Self {
        self.max_trace_entries = entries;
        self
    }

    /// Enables or disables bounded evaluation tracing.
    #[must_use]
    pub const fn with_tracing(mut self, enabled: bool) -> Self {
        self.tracing = enabled;
        self
    }

    /// Sets the maximum number of dynamic dependency edges retained.
    #[must_use]
    pub const fn with_max_dynamic_edges(mut self, edges: usize) -> Self {
        self.max_dynamic_edges = edges;
        self
    }

    /// Returns the maximum stabilization passes.
    #[must_use]
    pub const fn max_stabilization_passes(&self) -> u32 {
        self.max_stabilization_passes
    }

    /// Returns the maximum dynamic-reference passes.
    #[must_use]
    pub const fn max_dynamic_passes(&self) -> u32 {
        self.max_dynamic_passes
    }

    /// Returns the total spill-cell budget.
    #[must_use]
    pub const fn max_spill_cells(&self) -> u64 {
        self.max_spill_cells
    }

    /// Returns the trace-entry cap.
    #[must_use]
    pub const fn max_trace_entries(&self) -> usize {
        self.max_trace_entries
    }

    /// Returns whether tracing is enabled.
    #[must_use]
    pub const fn tracing(&self) -> bool {
        self.tracing
    }

    /// Returns the dynamic-edge cap.
    #[must_use]
    pub const fn max_dynamic_edges(&self) -> usize {
        self.max_dynamic_edges
    }
}

/// Engine/session mutation error (distinct from Excel error values).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// The referenced sheet id is not present in the session workbook.
    SheetNotFound(SheetId),
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SheetNotFound(sheet_id) => {
                write!(
                    formatter,
                    "session workbook does not contain sheet {sheet_id:?}"
                )
            }
        }
    }
}

impl std::error::Error for EngineError {}

/// One atomic cell edit applied through [`WorkbookSession::apply_edits`].
#[derive(Debug, Clone, PartialEq)]
pub enum CellEdit {
    /// Sets a scalar cell value (empty clears the cell).
    SetValue {
        /// Target sheet id.
        sheet_id: SheetId,
        /// Target cell address.
        addr: CellAddr,
        /// New scalar value.
        value: CellValue,
    },
    /// Replaces the cell with a normal formula.
    SetFormula {
        /// Target sheet id.
        sheet_id: SheetId,
        /// Target cell address.
        addr: CellAddr,
        /// Raw formula text (including leading `=`).
        raw: String,
    },
    /// Clears the cell (value or formula).
    Clear {
        /// Target sheet id.
        sheet_id: SheetId,
        /// Target cell address.
        addr: CellAddr,
    },
}

impl CellEdit {
    /// Creates a [`CellEdit::SetValue`].
    #[must_use]
    pub fn set_value(sheet_id: SheetId, addr: CellAddr, value: CellValue) -> Self {
        Self::SetValue {
            sheet_id,
            addr,
            value,
        }
    }

    /// Creates a [`CellEdit::SetFormula`].
    #[must_use]
    pub fn set_formula(sheet_id: SheetId, addr: CellAddr, raw: impl Into<String>) -> Self {
        Self::SetFormula {
            sheet_id,
            addr,
            raw: raw.into(),
        }
    }

    /// Creates a [`CellEdit::Clear`].
    #[must_use]
    pub fn clear(sheet_id: SheetId, addr: CellAddr) -> Self {
        Self::Clear { sheet_id, addr }
    }

    fn sheet_id(&self) -> &SheetId {
        match self {
            Self::SetValue { sheet_id, .. }
            | Self::SetFormula { sheet_id, .. }
            | Self::Clear { sheet_id, .. } => sheet_id,
        }
    }

    fn addr(&self) -> CellAddr {
        match self {
            Self::SetValue { addr, .. }
            | Self::SetFormula { addr, .. }
            | Self::Clear { addr, .. } => *addr,
        }
    }
}

/// Report for one iterative-calculation strongly connected component.
#[derive(Debug, Clone, PartialEq)]
pub struct IterativeReport {
    /// Member formula cell keys in deterministic evaluation order.
    pub members: Vec<CellKey>,
    /// Number of iteration sweeps executed.
    pub iterations: u32,
    /// Whether the SCC met the `iterateDelta` convergence threshold.
    pub converged: bool,
    /// Whether a two-state oscillation was detected.
    pub oscillating: bool,
    /// Maximum absolute change in the final sweep.
    pub max_change: f64,
    /// Whether the SCC is a single self-referencing cell.
    pub self_reference: bool,
}

/// Summary statistics for one recalculation call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecalcStats {
    /// Whether this was a full recalculation.
    pub full: bool,
    /// Session revision after the call.
    pub revision: u64,
    /// Session calculation epoch after the call.
    pub epoch: u64,
    /// Unique formula cells evaluated in this call.
    pub evaluated_cells: usize,
    /// Nodes initially marked dirty.
    pub dirty_cells: usize,
    /// Changed input cells considered by this call.
    pub changed_cells: usize,
    /// Outer stabilization passes executed.
    pub stabilization_passes: u32,
    /// Passes that changed dynamic dependency edges.
    pub dynamic_passes: u32,
    /// Number of spill anchors recorded.
    pub spill_count: usize,
    /// Number of iterative SCC reports.
    pub iterative_sccs: usize,
    /// Whether every iterative SCC converged (true when none exist).
    pub iterative_converged: bool,
}

/// Result of [`WorkbookSession::recalculate`] or
/// [`WorkbookSession::recalculate_full`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecalcResult {
    /// Whether this was a full recalculation.
    pub full: bool,
    /// Session revision after the call.
    pub revision: u64,
    /// Session calculation epoch after the call.
    pub epoch: u64,
    /// Unique formula cells evaluated in this call.
    pub evaluated_cells: usize,
    /// Nodes initially marked dirty.
    pub dirty_cells: usize,
    /// Changed input cells considered by this call.
    pub changed_cells: usize,
    /// Outer stabilization passes executed.
    pub stabilization_passes: u32,
    /// Passes that changed dynamic dependency edges.
    pub dynamic_passes: u32,
    /// Number of spill anchors recorded.
    pub spill_count: usize,
    /// Number of iterative SCC reports.
    pub iterative_sccs: usize,
    /// Whether every iterative SCC converged (true when none exist).
    pub iterative_converged: bool,
    /// Deterministically sorted and deduplicated diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Complete current evaluation snapshot.
    pub evaluation: WorkbookEvaluation,
}

impl RecalcResult {
    /// Returns the computed cell value (formula anchor or spill child).
    #[must_use]
    pub fn value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Value> {
        self.evaluation.values.get(&(sheet_id.clone(), addr))
    }

    /// Returns the summary statistics of this recalculation.
    #[must_use]
    pub fn stats(&self) -> RecalcStats {
        RecalcStats {
            full: self.full,
            revision: self.revision,
            epoch: self.epoch,
            evaluated_cells: self.evaluated_cells,
            dirty_cells: self.dirty_cells,
            changed_cells: self.changed_cells,
            stabilization_passes: self.stabilization_passes,
            dynamic_passes: self.dynamic_passes,
            spill_count: self.spill_count,
            iterative_sccs: self.iterative_sccs,
            iterative_converged: self.iterative_converged,
        }
    }
}

/// Builder for [`WorkbookSession`] / [`IncrementalWorkbookEngine`].
pub struct WorkbookSessionBuilder<'a> {
    workbook: Workbook,
    registry: FunctionRegistry,
    environment: Option<Box<dyn CalcEnvironment + 'a>>,
    limits: Limits,
    options: EngineOptions,
}

impl fmt::Debug for WorkbookSessionBuilder<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WorkbookSessionBuilder")
            .field("registry_functions", &self.registry.len())
            .field("has_environment", &self.environment.is_some())
            .field("limits", &self.limits)
            .field("options", &self.options)
            .finish()
    }
}

impl<'a> WorkbookSessionBuilder<'a> {
    /// Creates a builder from a workbook with default registry/environment/
    /// limits/options.
    #[must_use]
    pub fn new(workbook: Workbook) -> Self {
        Self {
            workbook,
            registry: FunctionRegistry::default(),
            environment: None,
            limits: Limits::default(),
            options: EngineOptions::default(),
        }
    }

    /// Installs (a clone of) the function registry.
    #[must_use]
    pub fn with_registry(mut self, registry: &FunctionRegistry) -> Self {
        self.registry = registry.clone();
        self
    }

    /// Installs the injected calculation environment.
    #[must_use]
    pub fn with_environment(mut self, environment: &'a mut dyn CalcEnvironment) -> Self {
        self.environment = Some(Box::new(environment));
        self
    }

    /// Installs an owned boxed calculation environment.
    #[must_use]
    pub fn with_boxed_environment(mut self, environment: Box<dyn CalcEnvironment + 'a>) -> Self {
        self.environment = Some(environment);
        self
    }

    /// Installs (a clone of) the resource limits.
    #[must_use]
    pub fn with_limits(mut self, limits: &Limits) -> Self {
        self.limits = limits.clone();
        self
    }

    /// Installs engine options.
    #[must_use]
    pub fn with_options(mut self, options: EngineOptions) -> Self {
        self.options = options;
        self
    }

    /// Builds the session.
    #[must_use]
    pub fn build(self) -> WorkbookSession<'a> {
        let environment = self
            .environment
            .unwrap_or_else(|| Box::new(MockEnvironment::default()));
        let (bound, prebound, graph) = bind_state(&self.workbook, &self.registry, &self.limits);
        WorkbookSession {
            workbook: self.workbook,
            registry: self.registry,
            environment,
            limits: self.limits,
            options: self.options,
            bound,
            prebound,
            graph,
            overlays: BTreeMap::new(),
            evaluation: WorkbookEvaluation::default(),
            revision: 0,
            epoch: 0,
            pending_edits: BTreeSet::new(),
            pending_formula_change: false,
            has_calculated: false,
            last_stats: RecalcStats {
                full: false,
                revision: 0,
                epoch: 0,
                evaluated_cells: 0,
                dirty_cells: 0,
                changed_cells: 0,
                stabilization_passes: 0,
                dynamic_passes: 0,
                spill_count: 0,
                iterative_sccs: 0,
                iterative_converged: true,
            },
        }
    }
}

/// Creates a [`WorkbookSessionBuilder`] for `workbook`.
#[must_use]
pub fn workbook_session_builder<'a>(workbook: Workbook) -> WorkbookSessionBuilder<'a> {
    WorkbookSessionBuilder::new(workbook)
}

/// Incremental workbook calculation session.
///
/// See the [module documentation](self) for behavior, determinism, and limits.
pub struct WorkbookSession<'a> {
    workbook: Workbook,
    registry: FunctionRegistry,
    environment: Box<dyn CalcEnvironment + 'a>,
    limits: Limits,
    options: EngineOptions,
    bound: BoundWorkbook,
    prebound: BTreeMap<CellKey, PreboundCell>,
    graph: CalcGraph,
    overlays: BTreeMap<CellKey, Value>,
    evaluation: WorkbookEvaluation,
    revision: u64,
    epoch: u64,
    pending_edits: BTreeSet<CellKey>,
    pending_formula_change: bool,
    has_calculated: bool,
    last_stats: RecalcStats,
}

impl fmt::Debug for WorkbookSession<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WorkbookSession")
            .field("revision", &self.revision)
            .field("epoch", &self.epoch)
            .field("node_count", &self.graph.node_count())
            .field("spill_count", &self.evaluation.spills.len())
            .field("overlay_count", &self.overlays.len())
            .finish()
    }
}

/// Alias for [`WorkbookSession`] emphasizing incremental engine usage.
pub type IncrementalWorkbookEngine<'a> = WorkbookSession<'a>;

impl<'a> WorkbookSession<'a> {
    /// Creates a session with the given workbook, registry, environment, and
    /// limits.
    #[must_use]
    pub fn new(
        workbook: Workbook,
        registry: &FunctionRegistry,
        environment: &'a mut dyn CalcEnvironment,
        limits: &Limits,
    ) -> Self {
        WorkbookSessionBuilder::new(workbook)
            .with_registry(registry)
            .with_environment(environment)
            .with_limits(limits)
            .build()
    }

    /// Returns the underlying workbook.
    #[must_use]
    pub fn workbook(&self) -> &Workbook {
        &self.workbook
    }

    /// Returns the session revision (incremented on cell/overlay changes).
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the calculation epoch (incremented after each recalculation).
    #[must_use]
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Returns the current evaluation snapshot.
    #[must_use]
    pub fn evaluation(&self) -> &WorkbookEvaluation {
        &self.evaluation
    }

    /// Returns computed cell values (formula anchors and spill children).
    #[must_use]
    pub fn values(&self) -> &BTreeMap<CellKey, Value> {
        &self.evaluation.values
    }

    /// Returns the computed value for `addr` on `sheet_id`.
    #[must_use]
    pub fn value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Value> {
        self.evaluation.values.get(&(sheet_id.clone(), addr))
    }

    /// Returns the latest diagnostics.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.evaluation.diagnostics
    }

    /// Returns the latest evaluation trace.
    #[must_use]
    pub fn trace(&self) -> &EvaluationTrace {
        &self.evaluation.trace
    }

    /// Returns the latest spill metadata map keyed by anchor.
    #[must_use]
    pub fn spills(&self) -> &BTreeMap<CellKey, SpillInfo> {
        &self.evaluation.spills
    }

    /// Returns the latest resolved dynamic dependency edges.
    #[must_use]
    pub fn dynamic_edges(&self) -> &[DynamicEdge] {
        &self.evaluation.dynamic_edges
    }

    /// Returns the latest iterative-calculation reports.
    #[must_use]
    pub fn iterative_reports(&self) -> &[IterativeReport] {
        &self.evaluation.iterative
    }

    /// Returns the calculation dependency graph.
    #[must_use]
    pub fn graph(&self) -> &CalcGraph {
        &self.graph
    }

    /// Returns the bound workbook formulas for this session.
    #[must_use]
    pub fn bound_workbook(&self) -> &BoundWorkbook {
        &self.bound
    }

    /// Returns whether there are un-recalculated pending edits/overlays.
    #[must_use]
    pub fn pending_edits_is_empty(&self) -> bool {
        self.pending_edits.is_empty()
    }

    /// Consumes the session and returns its owned calculation environment.
    #[must_use]
    pub fn into_environment(self) -> Box<dyn CalcEnvironment + 'a> {
        self.environment
    }

    /// Recalculates with explicit per-call limits/fuel budget. The session's
    /// configured limits are restored after the call; on error the session
    /// keeps its dirty pending state for a later retry.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when evaluation exceeds the supplied limits.
    pub fn recalculate_with_limits(&mut self, limits: &Limits) -> Result<RecalcResult, EvalError> {
        let previous = std::mem::replace(&mut self.limits, limits.clone());
        let result = self.recalculate();
        self.limits = previous;
        result
    }

    /// Performs a full recalculation with explicit per-call limits.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when evaluation exceeds the supplied limits.
    pub fn recalculate_full_with_limits(
        &mut self,
        limits: &Limits,
    ) -> Result<RecalcResult, EvalError> {
        let previous = std::mem::replace(&mut self.limits, limits.clone());
        let result = self.recalculate_full();
        self.limits = previous;
        result
    }

    /// Builds the calc-aware graph computation overlay for the current session
    /// state.
    #[must_use]
    pub fn computation_overlay(
        &self,
        computed_values_persisted: bool,
    ) -> teburu_graph::overlay::GraphComputationOverlay {
        crate::graph_overlay::computation_overlay_from_session(self, computed_values_persisted)
    }

    /// Returns the current deterministic schedule.
    #[must_use]
    pub fn schedule(&self) -> crate::graph::CalcSchedule {
        self.graph.schedule()
    }

    /// Returns statistics from the last recalculation.
    #[must_use]
    pub fn last_stats(&self) -> &RecalcStats {
        &self.last_stats
    }

    /// Returns whether any runtime overlays are set.
    #[must_use]
    pub fn has_overlays(&self) -> bool {
        !self.overlays.is_empty()
    }

    /// Applies a single cell value edit to the owned workbook.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] for an unknown sheet id.
    pub fn set_cell_value(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
        value: CellValue,
    ) -> Result<(), EngineError> {
        self.apply_edit_inner(&CellEdit::SetValue {
            sheet_id: sheet_id.clone(),
            addr,
            value,
        })?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Replaces a cell with a normal formula in the owned workbook.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] for an unknown sheet id.
    pub fn set_cell_formula(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
        raw: &str,
    ) -> Result<(), EngineError> {
        self.apply_edit_inner(&CellEdit::SetFormula {
            sheet_id: sheet_id.clone(),
            addr,
            raw: raw.to_owned(),
        })?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Clears a cell in the owned workbook.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] for an unknown sheet id.
    pub fn clear_cell(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<(), EngineError> {
        self.apply_edit_inner(&CellEdit::Clear {
            sheet_id: sheet_id.clone(),
            addr,
        })?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Applies a batch of edits atomically (validated before mutation) and
    /// advances the revision once.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] when any edit names an unknown
    /// sheet; no edit is applied in that case.
    pub fn apply_edits<I>(&mut self, edits: I) -> Result<(), EngineError>
    where
        I: IntoIterator<Item = CellEdit>,
    {
        let edits: Vec<CellEdit> = edits.into_iter().collect();
        if edits.is_empty() {
            return Ok(());
        }
        for edit in &edits {
            if self.workbook.sheet(edit.sheet_id()).is_none() {
                return Err(EngineError::SheetNotFound(edit.sheet_id().clone()));
            }
        }
        for edit in &edits {
            let _ = self.apply_edit_inner(edit)?;
        }
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    fn apply_edit_inner(&mut self, edit: &CellEdit) -> Result<bool, EngineError> {
        let sheet_id = edit.sheet_id();
        if self.workbook.sheet(sheet_id).is_none() {
            return Err(EngineError::SheetNotFound(sheet_id.clone()));
        }
        let addr = edit.addr();
        let key = (sheet_id.clone(), addr);
        let old_was_formula = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.cell(addr))
            .and_then(|cell| cell.formula())
            .is_some();
        let new_is_formula = matches!(edit, CellEdit::SetFormula { .. });
        let changed = match edit {
            CellEdit::SetValue { value, .. } => {
                let old = self
                    .workbook
                    .sheet(sheet_id)
                    .and_then(|sheet| sheet.cell(addr));
                let same = old
                    .and_then(|cell| cell.value())
                    .is_some_and(|existing| existing == value);
                if !same && let Some(sheet) = self.workbook.sheet_mut(sheet_id) {
                    sheet.data_mut().set_value(addr, value.clone());
                }
                !same
            }
            CellEdit::SetFormula { raw, .. } => {
                let old_raw = self
                    .workbook
                    .sheet(sheet_id)
                    .and_then(|sheet| sheet.cell(addr))
                    .and_then(|cell| cell.formula())
                    .map(|formula| formula.raw_text().to_owned());
                let same = old_raw.as_deref() == Some(raw.as_str());
                if !same && let Some(sheet) = self.workbook.sheet_mut(sheet_id) {
                    sheet
                        .data_mut()
                        .insert(addr, Cell::from_formula(CoreFormula::normal(raw.clone())));
                }
                !same
            }
            CellEdit::Clear { .. } => {
                let existed = self
                    .workbook
                    .sheet(sheet_id)
                    .and_then(|sheet| sheet.cell(addr))
                    .is_some();
                if existed && let Some(sheet) = self.workbook.sheet_mut(sheet_id) {
                    sheet.data_mut().remove(addr);
                }
                existed
            }
        };
        if changed || old_was_formula || new_is_formula {
            self.pending_edits.insert(key);
            if old_was_formula || new_is_formula {
                self.pending_formula_change = true;
            }
        }
        Ok(changed)
    }

    /// Sets one runtime overlay value for a cell without mutating the workbook.
    pub fn set_overlay(&mut self, sheet_id: SheetId, addr: CellAddr, value: Value) {
        let key = (sheet_id, addr);
        if self.overlays.get(&key) == Some(&value) {
            return;
        }
        self.overlays.insert(key.clone(), value);
        self.pending_edits.insert(key);
        self.revision = self.revision.saturating_add(1);
    }

    /// Replaces all runtime overlays.
    pub fn set_overlays(&mut self, overlays: BTreeMap<CellKey, Value>) {
        if self.overlays == overlays {
            return;
        }
        for key in self.overlays.keys().chain(overlays.keys()) {
            if self.overlays.get(key) != overlays.get(key) {
                self.pending_edits.insert(key.clone());
            }
        }
        self.overlays = overlays;
        self.revision = self.revision.saturating_add(1);
    }

    /// Removes one runtime overlay.
    pub fn remove_overlay(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Option<Value> {
        let key = (sheet_id.clone(), addr);
        let removed = self.overlays.remove(&key);
        if removed.is_some() {
            self.pending_edits.insert(key);
            self.revision = self.revision.saturating_add(1);
        }
        removed
    }

    /// Clears all runtime overlays.
    pub fn clear_overlays(&mut self) {
        if self.overlays.is_empty() {
            return;
        }
        for key in self.overlays.keys() {
            self.pending_edits.insert(key.clone());
        }
        self.overlays.clear();
        self.revision = self.revision.saturating_add(1);
    }

    /// Performs an incremental recalculation of dirty formula nodes.
    ///
    /// The first call evaluates every formula node. Subsequent calls evaluate
    /// only invalidated nodes, volatile nodes, and their dependents, while
    /// resolving spills and dynamic references within bounded stabilization
    /// passes.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit (fuel, array cells, recursion
    /// depth) is exhausted.
    pub fn recalculate(&mut self) -> Result<RecalcResult, EvalError> {
        if !self.has_calculated {
            let changed_cells = self.pending_edits.len();
            let result = self.run_full_internal(false, changed_cells)?;
            self.pending_edits.clear();
            self.pending_formula_change = false;
            return Ok(result);
        }
        self.run_incremental()
    }

    /// Performs a full recalculation from scratch, replacing all cached state.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn recalculate_full(&mut self) -> Result<RecalcResult, EvalError> {
        let changed_cells = self.pending_edits.len();
        let result = self.run_full_internal(true, changed_cells)?;
        self.pending_edits.clear();
        self.pending_formula_change = false;
        Ok(result)
    }

    fn run_full_internal(
        &mut self,
        full: bool,
        changed_cells: usize,
    ) -> Result<RecalcResult, EvalError> {
        let output = run_full_evaluation(
            &self.workbook,
            &self.registry,
            self.environment.as_mut(),
            &self.limits,
            &self.overlays,
            &self.options,
            None,
        )?;
        self.bound = output.bound;
        self.prebound = output.prebound;
        self.graph = output.graph;
        self.evaluation = output.evaluation;
        self.has_calculated = true;
        self.epoch = self.epoch.saturating_add(1);
        let stats = stats_from_evaluation(
            full,
            self.revision,
            self.epoch,
            changed_cells,
            &self.evaluation,
            self.graph.node_count(),
            self.graph.node_count(),
        );
        self.last_stats = stats.clone();
        Ok(RecalcResult {
            full: stats.full,
            revision: stats.revision,
            epoch: stats.epoch,
            evaluated_cells: stats.evaluated_cells,
            dirty_cells: stats.dirty_cells,
            changed_cells: stats.changed_cells,
            stabilization_passes: stats.stabilization_passes,
            dynamic_passes: stats.dynamic_passes,
            spill_count: stats.spill_count,
            iterative_sccs: stats.iterative_sccs,
            iterative_converged: stats.iterative_converged,
            diagnostics: self.evaluation.diagnostics.clone(),
            evaluation: self.evaluation.clone(),
        })
    }
}

struct RoundOutput {
    values: BTreeMap<CellKey, Value>,
    iterative_reports: Vec<IterativeReport>,
    spills: BTreeMap<CellKey, SpillInfo>,
    child_values: BTreeMap<CellKey, Value>,
    child_owner: BTreeMap<CellKey, CellKey>,
    dynamic_refs: BTreeMap<CellKey, BTreeSet<DynamicReferenceTrace>>,
    dynamic_truncated: bool,
    diagnostics: Vec<Diagnostic>,
    trace_cells: BTreeMap<CellKey, CellTrace>,
    trace_truncated: bool,
    evaluated_cells: BTreeSet<CellKey>,
}

/// Output of a full workbook evaluation, including the updated graph and
/// prebound formula cache used by sessions.
pub(crate) struct FullEvaluationOutput {
    pub(crate) evaluation: WorkbookEvaluation,
    pub(crate) graph: CalcGraph,
    pub(crate) bound: BoundWorkbook,
    pub(crate) prebound: BTreeMap<CellKey, PreboundCell>,
}

pub(crate) fn bind_state(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    limits: &Limits,
) -> (BoundWorkbook, BTreeMap<CellKey, PreboundCell>, CalcGraph) {
    prepare(workbook, registry, limits, None)
}

fn prepare(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    limits: &Limits,
    mut profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> (BoundWorkbook, BTreeMap<CellKey, PreboundCell>, CalcGraph) {
    let options = bind_options_for(registry, limits, None);
    let bound = bind_measured_workbook(workbook, &options, profile.as_deref_mut());
    let mut prebound = BTreeMap::new();
    for (index, entry) in bound.formulas.iter().enumerate() {
        let key = (entry.sheet_id.clone(), entry.address);
        if entry.result.bound.is_some() {
            prebound.insert(key, PreboundCell::Bound(index));
        } else {
            prebound.insert(key, PreboundCell::Opaque);
        }
    }
    let start = profile.as_ref().map_or(0., |p| (p.now)());
    let graph = build_calc_graph(workbook, &bound);
    if let Some(p) = profile {
        p.data.graph_ms = (p.now)() - start;
    }
    (bound, prebound, graph)
}

fn engine_diagnostic(
    code: &str,
    severity: Severity,
    workbook: &Workbook,
    anchor: Option<(SheetId, String, CellAddr)>,
    message: impl Into<String>,
) -> Diagnostic {
    let location = if let Some((_, sheet_name, addr)) = anchor {
        DiagnosticLocation::sheet_cell(sheet_name, addr)
    } else if let Some(sheet) = workbook.sheets().first() {
        DiagnosticLocation::sheet(sheet.name().as_str().to_owned())
    } else {
        DiagnosticLocation::sheet("")
    };
    Diagnostic::new(
        code,
        severity,
        DiagnosticCategory::Calculation,
        message,
        location,
    )
}

fn stats_from_evaluation(
    full: bool,
    revision: u64,
    epoch: u64,
    changed_cells: usize,
    evaluation: &WorkbookEvaluation,
    dirty_cells: usize,
    evaluated_cells: usize,
) -> RecalcStats {
    let iterative_sccs = evaluation.iterative.len();
    let iterative_converged = evaluation
        .iterative
        .iter()
        .all(|report| report.converged || report.oscillating);
    RecalcStats {
        full,
        revision,
        epoch,
        evaluated_cells,
        dirty_cells,
        changed_cells,
        stabilization_passes: evaluation.trace.stabilization_passes,
        dynamic_passes: evaluation.trace.dynamic_passes,
        spill_count: evaluation.spills.len(),
        iterative_sccs,
        iterative_converged,
    }
}

fn filter_iterative_reports(reports: &mut Vec<IterativeReport>, keys: &BTreeSet<CellKey>) {
    reports.retain(|report| !report.members.iter().any(|member| keys.contains(member)));
}

fn filter_diagnostics_at(
    diagnostics: &mut Vec<Diagnostic>,
    keys: &BTreeSet<CellKey>,
    workbook: &Workbook,
) {
    if keys.is_empty() {
        return;
    }
    let targets: BTreeSet<(String, CellAddr)> = keys
        .iter()
        .filter_map(|key| {
            let sheet_name = workbook
                .sheet(&key.0)
                .map(|sheet| sheet.name().as_str().to_owned())?;
            Some((sheet_name, key.1))
        })
        .collect();
    diagnostics.retain(|diagnostic| match &diagnostic.primary {
        DiagnosticLocation::Cell {
            sheet: Some(sheet),
            cell,
        }
        | DiagnosticLocation::FormulaSpan {
            sheet: Some(sheet),
            cell: Some(cell),
            ..
        } => !targets.contains(&(sheet.clone(), *cell)),
        _ => true,
    });
}

fn expand_changed_with_spills(
    pending: &BTreeSet<CellKey>,
    spills: &BTreeMap<CellKey, SpillInfo>,
    spill_owners: &BTreeMap<CellKey, CellKey>,
) -> BTreeSet<CellKey> {
    let mut expanded = pending.clone();
    let mut queue: Vec<CellKey> = pending.iter().cloned().collect();
    while let Some(key) = queue.pop() {
        let mut affected_anchors: Vec<CellKey> = Vec::new();
        if spills.contains_key(&key) {
            affected_anchors.push(key.clone());
        }
        if let Some(owner) = spill_owners.get(&key) {
            affected_anchors.push(owner.clone());
        }
        // Any anchor whose spill bounds contain this cell affects the spill.
        for (anchor, info) in spills {
            if anchor.0 == key.0 && info.bounds.contains(key.1) {
                affected_anchors.push(anchor.clone());
            }
        }
        for anchor in affected_anchors {
            if expanded.insert(anchor.clone()) {
                queue.push(anchor.clone());
            }
            for (child, owner) in spill_owners {
                if *owner == anchor && expanded.insert(child.clone()) {
                    queue.push(child.clone());
                }
            }
        }
    }
    expanded
}

/// Convenience: runs a full evaluation over a workbook and returns the
/// evaluation snapshot.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub(crate) fn evaluate_workbook_full(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    overlays: &BTreeMap<CellKey, Value>,
    options: &EngineOptions,
) -> Result<WorkbookEvaluation, EvalError> {
    run_full_evaluation(
        workbook,
        registry,
        environment,
        limits,
        overlays,
        options,
        None,
    )
    .map(|output| output.evaluation)
}

/// Evaluates a workbook with explicit engine options and runtime overlays.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_workbook_with_options(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    overlays: &BTreeMap<CellKey, Value>,
    options: &EngineOptions,
) -> Result<WorkbookEvaluation, EvalError> {
    evaluate_workbook_full(workbook, registry, environment, limits, overlays, options)
}

impl WorkbookEvaluation {
    /// Returns whether the evaluation contains any error-valued cells.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.values.values().any(super::value::Value::is_error)
    }

    /// Returns the first error value for `addr` on `sheet_id`, if any.
    #[must_use]
    pub fn error_at(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<ExcelError> {
        match self.values.get(&(sheet_id.clone(), addr)) {
            Some(Value::Error(error)) => Some(*error),
            _ => None,
        }
    }
}
