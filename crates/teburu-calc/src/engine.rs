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

mod builder;
mod edits;
mod full;
mod incremental;
mod iteration;
mod trace;

pub use builder::{WorkbookSessionBuilder, workbook_session_builder};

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
use crate::workbook_eval::{CalculationProfile, Profiler, WorkbookEvaluation};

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
    fixed_inputs: bool,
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
            fixed_inputs: false,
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

    /// Allow scalar edits with a fixed clock to reuse built-in TODAY, NOW and
    /// tracked OFFSET results. The caller must keep the clock fixed for the session.
    #[must_use]
    pub const fn with_fixed_clock(mut self, fixed: bool) -> Self {
        self.fixed_inputs = fixed;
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
        WorkbookSessionBuilder::new(workbook, registry.clone())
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

    /// Consume the session and retain only the last evaluation without copying it.
    #[must_use]
    pub fn into_evaluation(self) -> WorkbookEvaluation {
        self.evaluation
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
            self.run_full_internal(false, changed_cells, None)?;
            self.pending_edits.clear();
            self.pending_formula_change = false;
        } else {
            self.run_incremental(None)?;
        }
        Ok(self.snapshot())
    }

    /// Recalculate pending edits and return anonymous timings. Read the updated
    /// values through [Self::evaluation] without copying the complete snapshot.
    ///
    /// # Errors
    /// Returns an evaluation error if a resource limit is exceeded.
    pub fn recalculate_profiled(
        &mut self,
        now: &dyn Fn() -> f64,
    ) -> Result<CalculationProfile, EvalError> {
        let mut profile = Profiler {
            now,
            data: CalculationProfile::default(),
        };
        if !self.has_calculated || self.pending_formula_change {
            self.run_full_internal(true, self.pending_edits.len(), Some(&mut profile))?;
            self.pending_edits.clear();
            self.pending_formula_change = false;
        } else {
            self.run_incremental(Some(&mut profile))?;
        }
        Ok(profile.data)
    }

    /// Performs a full recalculation from scratch, replacing all cached state.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn recalculate_full(&mut self) -> Result<RecalcResult, EvalError> {
        let changed_cells = self.pending_edits.len();
        self.run_full_internal(true, changed_cells, None)?;
        self.pending_edits.clear();
        self.pending_formula_change = false;
        Ok(self.snapshot())
    }

    fn run_full_internal(
        &mut self,
        full: bool,
        changed_cells: usize,
        profile: Option<&mut Profiler<'_>>,
    ) -> Result<(), EvalError> {
        let output = run_full_evaluation(
            &self.workbook,
            &self.registry,
            self.environment.as_mut(),
            &self.limits,
            &self.overlays,
            &self.options,
            profile,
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
        self.last_stats = stats;
        Ok(())
    }

    fn snapshot(&self) -> RecalcResult {
        let stats = &self.last_stats;
        RecalcResult {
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
        }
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
    if keys.is_empty() || diagnostics.is_empty() {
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
    if overlays.is_empty()
        && workbook.cell_count() >= 128
        && let Some(result) =
            Evaluator::new(workbook, registry, environment, limits).independent_column(options)
    {
        return result;
    }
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
