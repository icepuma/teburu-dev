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

    fn run_incremental(&mut self) -> Result<RecalcResult, EvalError> {
        let pending: BTreeSet<CellKey> = self.pending_edits.clone();
        let expanded_changed = expand_changed_with_spills(
            &pending,
            &self.evaluation.spills,
            &self.evaluation.spill_owners,
        );
        let formula_changed = self.pending_formula_change;

        // Dirty keys from the old graph before any rebind.
        let mut old_dirty_keys: BTreeSet<CellKey> = BTreeSet::new();
        for key in &expanded_changed {
            if self.graph.node_id(&key.0, key.1).is_some() {
                old_dirty_keys.insert(key.clone());
            }
            old_dirty_keys.extend(self.graph.dependents_of_cell(&key.0, key.1));
        }

        if formula_changed {
            let (bound, prebound, graph) = bind_state(&self.workbook, &self.registry, &self.limits);
            self.bound = bound;
            self.prebound = prebound;
            self.graph = graph;
            // Preserve clean spill provider edges in the new graph.
            let _ = self.graph.update_spill_layout(&self.evaluation.spills);
        }

        let mut seed_nodes: BTreeSet<CalcNodeId> = BTreeSet::new();
        for key in &expanded_changed {
            if let Some(id) = self.graph.node_id(&key.0, key.1) {
                seed_nodes.insert(id);
            }
            for dep_key in self.graph.dependents_of_cell(&key.0, key.1) {
                if let Some(id) = self.graph.node_id(&dep_key.0, dep_key.1) {
                    seed_nodes.insert(id);
                }
            }
        }
        for key in &old_dirty_keys {
            if let Some(id) = self.graph.node_id(&key.0, key.1) {
                seed_nodes.insert(id);
            }
        }
        seed_nodes.extend(self.graph.volatile_nodes());
        let mut dirty_nodes = self.graph.dependent_closure(&seed_nodes);
        let initial_dirty_count = dirty_nodes.len();

        let mut current_diagnostics = self.evaluation.diagnostics.clone();
        filter_diagnostics_at(&mut current_diagnostics, &expanded_changed, &self.workbook);
        let mut limit_diagnostics: Vec<Diagnostic> = Vec::new();
        let mut merged_trace_cells = self.evaluation.trace.cells.clone();
        let mut trace_truncated = self.evaluation.trace.truncated;
        for key in &expanded_changed {
            merged_trace_cells.remove(key);
        }
        let mut merged_iterative = self.evaluation.iterative.clone();
        filter_iterative_reports(&mut merged_iterative, &expanded_changed);

        let mut dynamic_change_count = 0u32;
        let mut stabilization_change_count = 0u32;
        let mut round = 0u32;
        let mut evaluated_formula_cells_total: BTreeSet<CellKey> = BTreeSet::new();
        let settings = self.workbook.calc_settings().clone();

        loop {
            if dirty_nodes.is_empty() {
                break;
            }
            round = round.saturating_add(1);
            let dirty_keys: BTreeSet<CellKey> = dirty_nodes
                .iter()
                .filter_map(|id| self.graph.node_key(*id))
                .collect();
            let current_node_keys: BTreeSet<CellKey> = self
                .graph
                .nodes()
                .iter()
                .map(super::graph::CalcNode::cell_key)
                .collect();
            let dirty_anchor_keys: BTreeSet<CellKey> = self
                .evaluation
                .spills
                .keys()
                .filter(|anchor| {
                    !current_node_keys.contains(*anchor) || dirty_keys.contains(*anchor)
                })
                .cloned()
                .collect();
            let mut old_children_of_dirty: BTreeSet<CellKey> = BTreeSet::new();
            for (child, owner) in &self.evaluation.spill_owners {
                if dirty_anchor_keys.contains(owner) {
                    old_children_of_dirty.insert(child.clone());
                }
            }
            let dirty_clear_keys: BTreeSet<CellKey> = dirty_keys
                .union(&old_children_of_dirty)
                .chain(dirty_anchor_keys.iter())
                .cloned()
                .collect();

            let mut seeded_spill = SpillState::default();
            for (anchor, info) in &self.evaluation.spills {
                if !dirty_anchor_keys.contains(anchor) {
                    seeded_spill.anchors.insert(anchor.clone(), info.clone());
                }
            }
            for (child, owner) in &self.evaluation.spill_owners {
                if !dirty_anchor_keys.contains(owner)
                    && let Some(value) = self.evaluation.values.get(child)
                {
                    seeded_spill
                        .child_values
                        .insert(child.clone(), value.clone());
                    seeded_spill
                        .child_owner
                        .insert(child.clone(), owner.clone());
                }
            }
            let mut seed_cache = BTreeMap::new();
            for (key, value) in &self.evaluation.values {
                if dirty_keys.contains(key) || old_children_of_dirty.contains(key) {
                    continue;
                }
                let is_current_node = current_node_keys.contains(key);
                let is_clean_spill_child = self
                    .evaluation
                    .spill_owners
                    .get(key)
                    .is_some_and(|owner| !dirty_anchor_keys.contains(owner));
                if is_current_node || is_clean_spill_child {
                    seed_cache.insert(key.clone(), value.clone());
                }
            }
            let known_owners = self.evaluation.spill_owners.clone();
            let graph_snapshot = &self.graph;
            let schedule = graph_snapshot.schedule();
            let round_dirty = dirty_nodes.clone();

            let RoundOutput {
                values: round_values,
                iterative_reports: round_iterative_reports,
                spills: new_spills,
                child_values: new_child_values,
                child_owner: new_child_owner,
                dynamic_refs,
                dynamic_truncated,
                diagnostics: round_diagnostics,
                trace_cells: round_trace_cells,
                trace_truncated: round_trace_truncated,
                evaluated_cells: round_evaluated,
            } = {
                let mut evaluator = Evaluator::new(
                    &self.workbook,
                    &self.registry,
                    self.environment.as_mut(),
                    &self.limits,
                )
                .with_prebound(&self.prebound, &self.bound);
                evaluator.set_overlays(self.overlays.clone());
                evaluator.set_spill_enabled(true);
                evaluator.set_spill_budget(self.options.max_spill_cells);
                evaluator.set_tracing(self.options.tracing, self.options.max_trace_entries);
                evaluator.set_max_dynamic_edges(self.options.max_dynamic_edges);
                evaluator.seed_cache(seed_cache);
                evaluator.seed_spill_state(seeded_spill);
                evaluator.set_known_spill_owners(known_owners);
                let mut round_values: BTreeMap<CellKey, Value> = BTreeMap::new();
                let mut round_iterative_reports = Vec::new();
                for group in &schedule.groups {
                    let group_dirty = group.nodes.iter().any(|node| round_dirty.contains(node));
                    if !group_dirty {
                        continue;
                    }
                    if group.cyclic && settings.iterate() {
                        let report = run_iterative_scc(
                            &mut evaluator,
                            graph_snapshot,
                            &group.nodes,
                            &settings,
                            &mut round_values,
                        )?;
                        round_iterative_reports.push(report);
                    } else {
                        for &node_id in &group.nodes {
                            if !round_dirty.contains(&node_id) {
                                continue;
                            }
                            let Some(node) = graph_snapshot.node(node_id) else {
                                continue;
                            };
                            let value =
                                evaluator.evaluate_cell_value(&node.sheet_id, node.address)?;
                            round_values.insert(node.cell_key(), value);
                        }
                    }
                }
                let evaluated_cells = evaluator.evaluated_formula_cells().clone();
                let diagnostics = evaluator.take_all_diagnostics();
                let trace_cells = evaluator.take_trace_cells();
                let trace_truncated = evaluator.trace_truncated();
                RoundOutput {
                    values: round_values.clone(),
                    iterative_reports: round_iterative_reports,
                    spills: evaluator.spill_anchors().clone(),
                    child_values: evaluator.spill_child_values().clone(),
                    child_owner: evaluator.spill_child_owner().clone(),
                    dynamic_refs: evaluator.dynamic_references().clone(),
                    dynamic_truncated: evaluator.dynamic_truncated(),
                    diagnostics,
                    trace_cells,
                    trace_truncated,
                    evaluated_cells,
                }
            };

            evaluated_formula_cells_total.extend(round_evaluated.iter().cloned());

            // Merge values and spills into the session evaluation.
            let old_spills = self.evaluation.spills.clone();
            let old_spill_owners = self.evaluation.spill_owners.clone();
            let old_spill_child_values: BTreeMap<CellKey, Value> = old_spill_owners
                .keys()
                .filter_map(|key| {
                    self.evaluation
                        .values
                        .get(key)
                        .map(|v| (key.clone(), v.clone()))
                })
                .collect();
            for key in &dirty_keys {
                self.evaluation.values.remove(key);
            }
            for key in &old_children_of_dirty {
                self.evaluation.values.remove(key);
            }
            for key in old_spill_owners.keys() {
                self.evaluation.values.remove(key);
            }
            for (key, value) in &round_values {
                self.evaluation.values.insert(key.clone(), value.clone());
            }
            for (key, value) in &new_child_values {
                self.evaluation.values.insert(key.clone(), value.clone());
            }
            self.evaluation.values.retain(|key, _| {
                current_node_keys.contains(key) || new_child_owner.contains_key(key)
            });
            self.evaluation.spills = new_spills.clone();
            self.evaluation.spill_owners = new_child_owner.clone();

            // Diagnostics merge.
            filter_diagnostics_at(&mut current_diagnostics, &dirty_clear_keys, &self.workbook);
            current_diagnostics.extend(round_diagnostics);
            if dynamic_truncated {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_DYNAMIC_PASS_LIMIT,
                    Severity::Warning,
                    &self.workbook,
                    self.graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    "dynamic dependency edge cap was reached; some dynamic edges were not tracked",
                ));
            }

            // Update graph with resolved dynamic references and spill layout.
            let dyn_changed = self.graph.update_pass(dynamic_refs, Some(&dirty_keys));
            let _graph_spill_changed = self.graph.update_spill_layout(&new_spills);

            // Trace/iterative merging for this round.
            for key in &dirty_clear_keys {
                merged_trace_cells.remove(key);
            }
            for (key, trace) in round_trace_cells {
                if self.options.max_trace_entries == 0 || !self.options.tracing {
                    break;
                }
                if !self.options.tracing
                    || (merged_trace_cells.len() >= self.options.max_trace_entries
                        && !merged_trace_cells.contains_key(&key))
                {
                    trace_truncated = true;
                    continue;
                }
                merged_trace_cells.insert(key, trace);
            }
            trace_truncated |= round_trace_truncated;
            filter_iterative_reports(&mut merged_iterative, &dirty_clear_keys);
            for report in round_iterative_reports {
                merged_iterative.retain(|existing| existing.members != report.members);
                merged_iterative.push(report);
            }

            // Determine spill cells whose ownership/value changed and therefore
            // require newly invalidated dependents.
            let mut changed_spill_cells: BTreeSet<CellKey> = BTreeSet::new();
            for (anchor, old_info) in &old_spills {
                if new_spills.get(anchor) != Some(old_info) {
                    changed_spill_cells.insert(anchor.clone());
                }
            }
            for anchor in new_spills.keys() {
                if !old_spills.contains_key(anchor) {
                    changed_spill_cells.insert(anchor.clone());
                }
            }
            for (child, owner) in &old_spill_owners {
                if new_child_owner.get(child) != Some(owner)
                    || new_child_values.get(child) != old_spill_child_values.get(child)
                {
                    changed_spill_cells.insert(child.clone());
                }
            }
            for (child, owner) in &new_child_owner {
                if old_spill_owners.get(child) != Some(owner)
                    || new_child_values.get(child) != old_spill_child_values.get(child)
                {
                    changed_spill_cells.insert(child.clone());
                }
            }
            for (child, new_value) in &new_child_values {
                if old_spill_child_values.get(child) != Some(new_value) {
                    changed_spill_cells.insert(child.clone());
                }
            }

            let mut next_dirty_seeds: BTreeSet<CalcNodeId> = BTreeSet::new();
            for cell_key in &changed_spill_cells {
                for dep_key in self.graph.dependents_of_cell(&cell_key.0, cell_key.1) {
                    if let Some(id) = self.graph.node_id(&dep_key.0, dep_key.1) {
                        next_dirty_seeds.insert(id);
                    }
                }
            }
            if dyn_changed && settings.iterate() {
                let new_schedule = self.graph.schedule();
                for group in &new_schedule.groups {
                    if group.cyclic
                        && group
                            .nodes
                            .iter()
                            .any(|node| round_dirty.contains(node) || dirty_nodes.contains(node))
                    {
                        next_dirty_seeds.extend(group.nodes.iter().copied());
                    }
                }
            }
            let next_dirty = self.graph.dependent_closure(&next_dirty_seeds);

            if dyn_changed {
                dynamic_change_count = dynamic_change_count.saturating_add(1);
            }
            if !changed_spill_cells.is_empty() {
                stabilization_change_count = stabilization_change_count.saturating_add(1);
            }

            let mut continue_loop = !next_dirty.is_empty();
            if continue_loop
                && dyn_changed
                && dynamic_change_count > self.options.max_dynamic_passes
            {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_DYNAMIC_PASS_LIMIT,
                    Severity::Warning,
                    &self.workbook,
                    self.graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    format!(
                        "dynamic reference resolution exceeded {} passes",
                        self.options.max_dynamic_passes
                    ),
                ));
                continue_loop = false;
            }
            if continue_loop
                && !changed_spill_cells.is_empty()
                && stabilization_change_count > self.options.max_stabilization_passes
            {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_STABILIZATION_LIMIT,
                    Severity::Warning,
                    &self.workbook,
                    self.graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    format!(
                        "spill/dependency stabilization exceeded {} passes",
                        self.options.max_stabilization_passes
                    ),
                ));
                continue_loop = false;
            }
            if round > 64 {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_STABILIZATION_LIMIT,
                    Severity::Warning,
                    &self.workbook,
                    self.graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    "incremental stabilization exceeded hard pass safety cap",
                ));
                continue_loop = false;
            }
            if !continue_loop {
                break;
            }
            dirty_nodes = next_dirty;
            if dirty_nodes.is_empty() {
                break;
            }
        }

        // Rebuild final trace and iterative state from merged data.
        let mut trace = build_trace(
            merged_trace_cells,
            trace_truncated,
            &self.options,
            &self.graph,
            &merged_iterative,
            round.max(1),
            dynamic_change_count,
            stabilization_change_count,
        );
        attach_spill_trace(&mut trace, &self.evaluation.spills);
        merged_iterative.sort_by(|left, right| left.members.cmp(&right.members));
        self.evaluation.trace = trace;
        self.evaluation.iterative = merged_iterative;
        self.evaluation.dynamic_edges = self.graph.dynamic_edges();
        current_diagnostics.extend(self.bound.diagnostics.iter().cloned());
        current_diagnostics.extend(limit_diagnostics);
        current_diagnostics.sort();
        current_diagnostics.dedup();
        self.evaluation.diagnostics = current_diagnostics;

        self.pending_edits.clear();
        self.pending_formula_change = false;
        self.has_calculated = true;
        self.epoch = self.epoch.saturating_add(1);

        let stats = stats_from_evaluation(
            false,
            self.revision,
            self.epoch,
            expanded_changed.len(),
            &self.evaluation,
            initial_dirty_count,
            evaluated_formula_cells_total.len(),
        );
        self.last_stats = stats.clone();
        let mut result = RecalcResult {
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
        };
        // Keep fields consistent with the evaluation trace pass counters.
        result.stabilization_passes = self.evaluation.trace.stabilization_passes;
        result.dynamic_passes = self.evaluation.trace.dynamic_passes;
        self.last_stats.stabilization_passes = result.stabilization_passes;
        self.last_stats.dynamic_passes = result.dynamic_passes;
        Ok(result)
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

fn value_delta(previous: &Value, next: &Value, tolerance: f64) -> f64 {
    if previous == next {
        return 0.0;
    }
    match (previous, next) {
        (Value::Number(a), Value::Number(b)) => (a - b).abs(),
        (Value::Empty, Value::Number(b)) if *b == 0.0 => 0.0,
        (Value::Number(a), Value::Empty) if *a == 0.0 => 0.0,
        _ => {
            let _ = tolerance;
            f64::INFINITY
        }
    }
}

fn states_close(left: &[Value], right: &[Value], tolerance: f64) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| value_delta(a, b, tolerance) <= tolerance)
}

fn run_iterative_scc(
    evaluator: &mut Evaluator<'_>,
    graph: &CalcGraph,
    group_nodes: &[CalcNodeId],
    settings: &CalcSettings,
    work_values: &mut BTreeMap<CellKey, Value>,
) -> Result<IterativeReport, EvalError> {
    let members: Vec<(CellKey, SheetId, String, CellAddr)> = group_nodes
        .iter()
        .filter_map(|node_id| {
            let node = graph.node(*node_id)?;
            Some((
                node.cell_key(),
                node.sheet_id.clone(),
                node.sheet_name.clone(),
                node.address,
            ))
        })
        .collect();
    let ordered_keys: Vec<CellKey> = members.iter().map(|member| member.0.clone()).collect();
    let mut current: BTreeMap<CellKey, Value> = ordered_keys
        .iter()
        .map(|key| (key.clone(), Value::Number(0.0)))
        .collect();
    evaluator.set_cycle_overrides(current.clone());
    let iterate_count = settings.iterate_count().max(1);
    let tolerance = settings.iterate_delta();
    let mut iterations = 0u32;
    let mut converged = false;
    let mut oscillating = false;
    let mut last_max_change = 0.0f64;
    let mut history: Vec<Vec<Value>> = Vec::new();
    for iteration in 1..=iterate_count {
        iterations = iteration;
        let mut max_delta = 0.0f64;
        let mut state = Vec::with_capacity(ordered_keys.len());
        for (index, key) in ordered_keys.iter().enumerate() {
            let Some((_, sheet_id, _, addr)) = members.get(index) else {
                continue;
            };
            let next = evaluator.evaluate_cycle_member(sheet_id, *addr)?;
            let previous = current.get(key).cloned().unwrap_or(Value::Empty);
            let delta = value_delta(&previous, &next, tolerance);
            if delta.is_finite() && delta > max_delta {
                max_delta = delta;
            } else if !delta.is_finite() {
                max_delta = f64::INFINITY;
            }
            current.insert(key.clone(), next.clone());
            evaluator.set_cycle_override_value(key.clone(), next.clone());
            state.push(next);
        }
        last_max_change = max_delta;
        if max_delta <= tolerance {
            converged = true;
            break;
        }
        history.push(state);
        if history.len() > 3 {
            history.remove(0);
        }
        if history.len() == 3 {
            let last = &history[2];
            let middle = &history[1];
            let earlier = &history[0];
            if states_close(last, earlier, tolerance) && !states_close(last, middle, tolerance) {
                oscillating = true;
                break;
            }
        }
    }
    if let Some((_, _, sheet_name, addr)) = members.first() {
        if oscillating {
            evaluator.add_diagnostic_at(
                DIAG_ITERATIVE_OSCILLATION,
                Severity::Warning,
                sheet_name.clone(),
                Some(*addr),
                format!(
                    "iterative calculation oscillates for SCC starting at {addr} after {iterations} iterations"
                ),
            );
        } else if !converged {
            evaluator.add_diagnostic_at(
                DIAG_ITERATIVE_MAX_ITERATIONS,
                Severity::Warning,
                sheet_name.clone(),
                Some(*addr),
                format!(
                    "iterative calculation reached iterateCount={iterate_count} without converging (max change {last_max_change:.6})"
                ),
            );
        }
    }
    for key in &ordered_keys {
        let value = current.get(key).cloned().unwrap_or(Value::Empty);
        evaluator.seed_cycle_value(key.clone(), value.clone());
        work_values.insert(key.clone(), value);
    }
    let self_reference = group_nodes.len() == 1
        && group_nodes
            .first()
            .is_some_and(|node| graph.providers_of(*node).contains(node));
    Ok(IterativeReport {
        members: ordered_keys,
        iterations,
        converged,
        oscillating,
        max_change: last_max_change,
        self_reference,
    })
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

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn build_trace(
    mut cells: BTreeMap<CellKey, CellTrace>,
    mut truncated: bool,
    options: &EngineOptions,
    graph: &CalcGraph,
    iterative_reports: &[IterativeReport],
    passes: u32,
    dynamic_passes: u32,
    stabilization_passes: u32,
) -> EvaluationTrace {
    let max_entries = if options.tracing {
        options.max_trace_entries
    } else {
        0
    };
    if max_entries == 0 {
        return EvaluationTrace {
            cells: BTreeMap::new(),
            cycles: Vec::new(),
            passes,
            dynamic_passes,
            stabilization_passes,
            max_entries: 0,
            truncated: false,
        };
    }
    // Cap retained trace cells deterministically.
    while cells.len() > max_entries {
        if let Some(last_key) = cells.keys().next_back().cloned() {
            cells.remove(&last_key);
        }
        truncated = true;
    }
    let schedule = graph.schedule();
    let mut cycles = Vec::new();
    let mut cycle_entries = 0usize;
    for cycle in &schedule.cycles {
        let member_keys: Vec<CellKey> = cycle
            .members
            .iter()
            .filter_map(|node| graph.node_key(*node))
            .collect();
        let budget_left = max_entries.saturating_sub(cycle_entries);
        if budget_left == 0 {
            truncated = true;
            break;
        }
        let mut kept = member_keys.clone();
        if kept.len() > budget_left {
            kept.truncate(budget_left);
            truncated = true;
        }
        cycle_entries += kept.len();
        let report = iterative_reports
            .iter()
            .find(|report| report.members == member_keys);
        cycles.push(CycleTrace {
            members: kept,
            iterative: report.is_some(),
            converged: report.map(|report| report.converged),
        });
    }
    // Mark cell traces with cycle and spill metadata within the cap.
    for cycle in &cycles {
        for key in &cycle.members {
            if let Some(trace) = cells.get_mut(key) {
                trace.cycle = true;
            } else if cells.len() < max_entries {
                let trace = CellTrace {
                    cycle: true,
                    ..CellTrace::default()
                };
                cells.insert(key.clone(), trace);
            } else {
                truncated = true;
            }
        }
    }
    // Spill metadata is attached in `attach_spill_trace` by callers that have
    // the spill map; traces remain bounded here.
    EvaluationTrace {
        cells,
        cycles,
        passes,
        dynamic_passes,
        stabilization_passes,
        max_entries,
        truncated,
    }
}

fn attach_spill_trace(trace: &mut EvaluationTrace, spills: &BTreeMap<CellKey, SpillInfo>) {
    if trace.max_entries == 0 {
        return;
    }
    for (anchor, info) in spills {
        if let Some(cell) = trace.cells.get_mut(anchor) {
            cell.spill_range = Some(info.bounds);
        } else if trace.cells.len() < trace.max_entries {
            let cell = CellTrace {
                spill_range: Some(info.bounds),
                ..CellTrace::default()
            };
            trace.cells.insert(anchor.clone(), cell);
        } else {
            trace.truncated = true;
        }
    }
}

/// Runs a complete workbook evaluation from scratch.
pub(crate) fn run_full_evaluation(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    overlays: &BTreeMap<CellKey, Value>,
    options: &EngineOptions,
    mut profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> Result<FullEvaluationOutput, EvalError> {
    let start = profile.as_ref().map_or(0., |p| (p.now)());
    let (bound, prebound, mut graph) = prepare(workbook, registry, limits, profile.as_deref_mut());
    if let Some(p) = profile.as_mut() {
        p.data.prepare_ms = (p.now)() - start;
        p.data.formulas = graph.node_count();
        p.data.dependencies = (0..graph.node_count())
            .map(|i| graph.dependencies_of(i).len())
            .sum();
    }
    // Keep at most one previous pass, only within a single full calculation.
    let mut previous = BTreeMap::<CellKey, Value>::new();
    let mut costs = if registry.builtin_only
        && graph.has_dynamic_references()
        && overlays.is_empty()
        && graph
            .nodes()
            .iter()
            .any(|node| !node.dynamic && !node.volatile && !node.opaque)
    {
        vec![0u64; graph.node_count()]
    } else {
        Vec::new()
    };
    let base_diagnostics = bound.diagnostics.clone();
    let mut previous_state = SpillState::default();
    let mut dynamic_change_count = 0u32;
    let mut stabilization_change_count = 0u32;
    let mut pass_count = 0u32;
    let mut limit_diagnostics: Vec<Diagnostic> = Vec::new();
    loop {
        pass_count = pass_count.saturating_add(1);
        let pass_start = profile.as_ref().map_or(0., |p| (p.now)());
        let mut reused = 0;
        let schedule = graph.schedule();
        let settings = workbook.calc_settings();
        if !schedule.cycles.is_empty() {
            costs.clear();
            previous.clear();
        }
        let (
            pass_values,
            anchors,
            child_owner,
            dynamic_refs,
            dynamic_truncated,
            diagnostics,
            trace_cells,
            trace_truncated,
            iterative_reports,
        ) = {
            let mut evaluator = Evaluator::new(workbook, registry, environment, limits)
                .with_prebound(&prebound, &bound);
            evaluator.profile = profile.as_mut().map(|p| (p.now, &mut p.data));
            evaluator.set_track_evaluated(false);
            evaluator.set_overlays(overlays.clone());
            evaluator.set_spill_enabled(true);
            evaluator.set_spill_budget(options.max_spill_cells);
            evaluator.set_tracing(options.tracing, options.max_trace_entries);
            evaluator.set_max_dynamic_edges(options.max_dynamic_edges);
            evaluator.set_known_spill_owners(previous_state.child_owner.clone());
            let mut iterative_values = BTreeMap::new();
            let mut iterative_reports = Vec::new();
            for group in &schedule.groups {
                if group.cyclic && settings.iterate() {
                    let report = run_iterative_scc(
                        &mut evaluator,
                        &graph,
                        &group.nodes,
                        settings,
                        &mut iterative_values,
                    )?;
                    iterative_reports.push(report);
                } else {
                    for &node_id in &group.nodes {
                        let Some(node) = graph.node(node_id) else {
                            continue;
                        };
                        let key = node.cell_key();
                        let before = evaluator.remaining_fuel();
                        let value = if !previous.is_empty()
                            && costs[node_id] != 0
                            && let Some(value) = previous.remove(&key)
                            && evaluator.replay(&key, costs[node_id])?
                        {
                            reused += 1;
                            value
                        } else {
                            evaluator.evaluate_prebound_formula(
                                node_id,
                                &node.sheet_id,
                                node.address,
                            )?
                        };
                        if pass_count == 1
                            && !costs.is_empty()
                            && matches!(value, Value::Number(_) | Value::Bool(_) | Value::Empty)
                        {
                            costs[node_id] = before - evaluator.remaining_fuel();
                        }
                        evaluator.scheduled_values.insert(key, value);
                    }
                }
            }
            let mut node_values = std::mem::take(&mut evaluator.scheduled_values);
            node_values.append(&mut iterative_values);
            let anchors = evaluator.spill_anchors().clone();
            let child_values = evaluator.spill_child_values().clone();
            let child_owner = evaluator.spill_child_owner().clone();
            for (key, value) in &child_values {
                node_values.insert(key.clone(), value.clone());
            }
            let dynamic_refs = evaluator.dynamic_references().clone();
            let dynamic_truncated = evaluator.dynamic_truncated();
            let diagnostics = evaluator.take_all_diagnostics();
            let trace_cells = evaluator.take_trace_cells();
            let trace_truncated = evaluator.trace_truncated();
            (
                node_values,
                anchors,
                child_owner,
                dynamic_refs,
                dynamic_truncated,
                diagnostics,
                trace_cells,
                trace_truncated,
                iterative_reports,
            )
        };

        let new_state = SpillState {
            anchors: anchors.clone(),
            child_values: BTreeMap::new(),
            child_owner: child_owner.clone(),
        };
        let spill_layout_changed = new_state.anchors != previous_state.anchors
            || new_state.child_owner != previous_state.child_owner;
        let dyn_changed = graph.update_pass(dynamic_refs, None);
        let graph_spill_changed = if anchors.is_empty() && !graph.has_spill_layout() {
            false
        } else {
            graph.update_spill_layout(&anchors)
        };
        let mut continue_loop = dyn_changed || spill_layout_changed || graph_spill_changed;
        if dyn_changed {
            dynamic_change_count = dynamic_change_count.saturating_add(1);
            if dynamic_change_count > options.max_dynamic_passes {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_DYNAMIC_PASS_LIMIT,
                    Severity::Warning,
                    workbook,
                    graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    format!(
                        "dynamic reference resolution exceeded {} passes",
                        options.max_dynamic_passes
                    ),
                ));
                continue_loop = false;
            }
        }
        let spill_activity = spill_layout_changed || graph_spill_changed;
        if spill_activity {
            stabilization_change_count = stabilization_change_count.saturating_add(1);
            if stabilization_change_count > options.max_stabilization_passes {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_STABILIZATION_LIMIT,
                    Severity::Warning,
                    workbook,
                    graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    format!(
                        "spill/dependency stabilization exceeded {} passes",
                        options.max_stabilization_passes
                    ),
                ));
                continue_loop = false;
            }
        }
        if dynamic_truncated {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_DYNAMIC_PASS_LIMIT,
                Severity::Warning,
                workbook,
                graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                "dynamic dependency edge cap was reached; some dynamic edges were not tracked",
            ));
        }
        if pass_count > 64 {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_STABILIZATION_LIMIT,
                Severity::Warning,
                workbook,
                graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                "evaluation exceeded hard stabilization safety cap",
            ));
            continue_loop = false;
        }

        let mut pass_trace = build_trace(
            trace_cells,
            trace_truncated,
            options,
            &graph,
            &iterative_reports,
            pass_count,
            dynamic_change_count,
            stabilization_change_count,
        );
        attach_spill_trace(&mut pass_trace, &anchors);
        let mut pass_diagnostics = base_diagnostics.clone();
        pass_diagnostics.extend(diagnostics);
        pass_diagnostics.extend(limit_diagnostics.iter().cloned());
        pass_diagnostics.sort();
        pass_diagnostics.dedup();
        let current_evaluation = WorkbookEvaluation {
            values: pass_values,
            diagnostics: pass_diagnostics,
            spills: anchors,
            spill_owners: child_owner,
            trace: pass_trace,
            dynamic_edges: graph.dynamic_edges(),
            iterative: iterative_reports,
        };
        if let Some(p) = profile.as_mut() {
            p.data
                .pass_stats
                .push(((p.now)() - pass_start, reused, dyn_changed, spill_activity));
        }
        if !continue_loop {
            if let Some(p) = profile {
                p.data.passes = pass_count;
                p.data.total_ms = (p.now)() - start;
            }
            return Ok(FullEvaluationOutput {
                evaluation: current_evaluation,
                graph,
                bound,
                prebound,
            });
        }
        previous.clear();
        // Re-evaluate the dynamic and volatile roots and their complete dependent
        // closure. Unresolved names, host calls and spill changes use normal evaluation.
        if pass_count == 1
            && !costs.is_empty()
            && dyn_changed
            && !dynamic_truncated
            && current_evaluation.spills.is_empty()
            && current_evaluation.diagnostics.is_empty()
        {
            let seeds = graph
                .nodes()
                .iter()
                .enumerate()
                .filter_map(|(id, node)| {
                    let unsafe_input = node.dynamic
                        || node.volatile
                        || node.opaque
                        || graph.dependencies_of(id).iter().any(|d| {
                            !d.is_static()
                                || matches!(
                                    d,
                                    crate::deps::Dependency::Name { .. }
                                        | crate::deps::Dependency::External { .. }
                                )
                        });
                    unsafe_input.then_some(id)
                })
                .collect();
            for id in graph.dependent_closure(&seeds) {
                costs[id] = 0;
            }
            previous = current_evaluation.values;
        }
        previous_state = SpillState {
            anchors: current_evaluation.spills.clone(),
            child_values: BTreeMap::new(),
            child_owner: current_evaluation.spill_owners.clone(),
        };
    }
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
