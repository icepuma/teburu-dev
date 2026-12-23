//! Workbook-level formula evaluation with deterministic scheduling and
//! memoization.
//!
//! [`WorkbookEvaluator`] binds every formula in a [`Workbook`] once, evaluates
//! formula cells on demand in deterministic sheet-tab/row-major order with
//! shared memoization, resolves referenced cells/ranges/names/tables, and
//! returns computed values plus sorted, deduplicated diagnostics. Runtime input
//! overlays can be supplied to model what-if inputs without mutating the
//! workbook.
//!
//! Dynamic-array results are materialized into spill anchors and owned spill
//! children with obstruction (`#SPILL!`), `A1#` spill-range resolution, and
//! deterministic stabilization passes. Circular references follow workbook
//! iterative-calculation settings (`iterate`, `iterateCount`, `iterateDelta`);
//! non-iterative cycles yield `#REF!` plus a `TB-CALC-CYCLE` diagnostic.
//! Bounded evaluation traces, dynamic edges, and iterative reports are exposed
//! on [`WorkbookEvaluation`].

use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::diagnostic::{Diagnostic, DiagnosticLocation};
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::workbook::Workbook;

use crate::engine::{EngineOptions, IterativeReport, evaluate_workbook_full};
use crate::env::CalcEnvironment;
use crate::error::EvalError;
use crate::eval::{CellKey, Evaluation};
use crate::registry::FunctionRegistry;
use crate::spill::SpillInfo;
use crate::trace::{DynamicEdge, EvaluationTrace};
use crate::value::Value;

/// Anonymous totals for one complete calculation, including stabilization passes.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct CalculationProfile {
    /// Time finding affected formulas and preparing previous state for an edit.
    pub invalidation_ms: f64,
    /// Time preparing the edit cache and obtaining the calculation order.
    pub scheduling_ms: f64,
    /// Time evaluating affected groups, including worksheet functions.
    pub evaluation_ms: f64,
    /// Time updating results, references and diagnostics after evaluation.
    pub merge_ms: f64,
    /// Time spent parsing ordinary formula text during binding, in milliseconds.
    pub parse_ms: f64,
    /// Time constructing the calculation graph, in milliseconds.
    pub graph_ms: f64,
    /// Number of bindings instantiated from a neighbouring formula.
    pub template_hits: usize,
    /// Elapsed milliseconds, reused formulas, dynamic changes and spill changes for each pass.
    pub pass_stats: Vec<(f64, usize, bool, bool)>,
    /// Number of formula anchors.
    pub formulas: usize,
    /// Static dependency descriptors. Each range counts once.
    pub dependencies: usize,
    /// Completed evaluation passes.
    pub passes: u32,
    /// Parsing, binding and graph construction time.
    pub prepare_ms: f64,
    /// Complete engine time in milliseconds.
    pub total_ms: f64,
    /// Time in each built-in excluding nested built-in calls, in milliseconds.
    pub exclusive_ms: BTreeMap<String, f64>,
    /// Number of numeric prefix cache hits.
    pub sum_hits: u64,
    /// Number of lookup indexes constructed.
    pub lookup_builds: u64,
    /// Number of probes of previously constructed indexes.
    pub lookup_hits: u64,
    /// Lookups that fell back to a scan, by reason such as `pending_formula` or `build_budget`.
    pub lookup_refusals: BTreeMap<String, u64>,
    /// Number of slots materialized for reference arrays.
    pub array_cells: u64,
    /// Built-in function names with actual calls and inclusive milliseconds.
    pub functions: BTreeMap<String, (u64, f64)>,
}

impl CalculationProfile {
    /// Returns whether the session behind this calculation can take the next
    /// edit and still give the results of a new calculation.
    ///
    /// Blocked spills and incomplete dynamic dependency sets need a new
    /// calculation. After random functions, attach a new environment for each
    /// edit. A new calculation draws the same numbers only if it needs a single
    /// pass, so random functions together with spills or dynamic references
    /// need a new calculation too.
    #[must_use]
    pub fn is_reusable(&self, evaluation: &WorkbookEvaluation) -> bool {
        let random = ["RAND", "RANDARRAY", "RANDBETWEEN"]
            .iter()
            .any(|name| self.functions.contains_key(*name));
        let single_pass =
            self.passes <= 1 && evaluation.spills.is_empty() && evaluation.dynamic_edges.is_empty();
        evaluation.spills.values().all(SpillInfo::is_spilled)
            && (!random || single_pass)
            && !evaluation.diagnostics.iter().any(|diagnostic| {
                matches!(
                    diagnostic.code.as_str(),
                    crate::DIAG_DYNAMIC_PASS_LIMIT | crate::DIAG_STABILIZATION_LIMIT
                )
            })
    }
}

pub(crate) struct Profiler<'a> {
    pub(crate) now: &'a dyn Fn() -> f64,
    pub(crate) data: CalculationProfile,
}

/// Results of evaluating all formula cells in a workbook.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkbookEvaluation {
    /// Computed cell values keyed by deterministic `(sheet, address)`. This
    /// includes formula anchors (scalar top-left values for spilled dynamic
    /// arrays, `#SPILL!` for obstructed spills) and owned spill child cells.
    pub values: BTreeMap<CellKey, Value>,
    /// Deterministically sorted and deduplicated binding + runtime diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Spill metadata keyed by anchor cell.
    pub spills: BTreeMap<CellKey, SpillInfo>,
    /// Owned spill child cell -> anchor cell mapping.
    pub spill_owners: BTreeMap<CellKey, CellKey>,
    /// Bounded per-cell/cycle/dynamic/spill trace.
    pub trace: EvaluationTrace,
    /// Resolved dynamic dependency edges (deterministic order).
    pub dynamic_edges: Vec<DynamicEdge>,
    /// Iterative-calculation SCC reports.
    pub iterative: Vec<IterativeReport>,
}

impl WorkbookEvaluation {
    /// Returns the computed cell value for a formula cell or spill child.
    #[must_use]
    pub fn formula_value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Value> {
        self.values.get(&(sheet_id.clone(), addr))
    }

    /// Returns the computed cell value for a cell (formula anchor or spill
    /// child), if present.
    #[must_use]
    pub fn cell_value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Value> {
        self.values.get(&(sheet_id.clone(), addr))
    }

    /// Returns the number of computed cells (formula anchors + spill children).
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Returns whether no cells were evaluated.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Returns spill metadata for an anchor cell, if the cell produced an array.
    #[must_use]
    pub fn spill_info(&self, sheet_id: &SheetId, anchor: CellAddr) -> Option<&SpillInfo> {
        self.spills.get(&(sheet_id.clone(), anchor))
    }

    /// Returns the anchor owning `addr` when `addr` is an owned spill child.
    #[must_use]
    pub fn spill_owner(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&CellKey> {
        self.spill_owners.get(&(sheet_id.clone(), addr))
    }

    /// Returns the spilled range bounds for an anchor when it spilled
    /// successfully.
    #[must_use]
    pub fn spill_range(&self, sheet_id: &SheetId, anchor: CellAddr) -> Option<RangeRef> {
        let info = self.spills.get(&(sheet_id.clone(), anchor))?;
        info.is_spilled().then_some(info.bounds)
    }

    /// Returns dynamic edges resolved for `sheet_id`/`addr`.
    #[must_use]
    pub fn dynamic_edges_for(&self, sheet_id: &SheetId, addr: CellAddr) -> Vec<&DynamicEdge> {
        let key = (sheet_id.clone(), addr);
        self.dynamic_edges
            .iter()
            .filter(|edge| edge.dependent == key)
            .collect()
    }
}

/// Workbook evaluation engine holding references to the workbook, registry,
/// injected environment, limits, and runtime overlays.
pub struct WorkbookEvaluator<'a> {
    workbook: &'a Workbook,
    registry: &'a FunctionRegistry,
    environment: &'a mut dyn CalcEnvironment,
    limits: &'a Limits,
    overlays: BTreeMap<CellKey, Value>,
    options: EngineOptions,
}

impl std::fmt::Debug for WorkbookEvaluator<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkbookEvaluator")
            .field("overlay_count", &self.overlays.len())
            .field("options", &self.options)
            .finish()
    }
}

impl<'a> WorkbookEvaluator<'a> {
    /// Creates a workbook evaluator.
    #[must_use]
    pub fn new(
        workbook: &'a Workbook,
        registry: &'a FunctionRegistry,
        environment: &'a mut dyn CalcEnvironment,
        limits: &'a Limits,
    ) -> Self {
        Self {
            workbook,
            registry,
            environment,
            limits,
            overlays: BTreeMap::new(),
            options: EngineOptions::default(),
        }
    }

    /// Sets engine options (dynamic/spill pass budgets, spill budget, tracing
    /// cap, and dynamic-edge cap) for subsequent evaluations.
    #[must_use]
    pub fn with_options(mut self, options: EngineOptions) -> Self {
        self.options = options;
        self
    }

    /// Returns the configured engine options.
    #[must_use]
    pub const fn options(&self) -> &EngineOptions {
        &self.options
    }

    /// Sets one runtime input/overlay value for a cell.
    pub fn set_overlay(&mut self, sheet_id: SheetId, addr: CellAddr, value: Value) {
        self.overlays.insert((sheet_id, addr), value);
    }

    /// Replaces all runtime overlays.
    pub fn set_overlays(&mut self, overlays: BTreeMap<CellKey, Value>) {
        self.overlays = overlays;
    }

    /// Clears all runtime overlays.
    pub fn clear_overlays(&mut self) {
        self.overlays.clear();
    }

    /// Returns whether any runtime overlays are set.
    #[must_use]
    pub fn has_overlays(&self) -> bool {
        !self.overlays.is_empty()
    }

    /// Evaluates every formula cell in the workbook in deterministic order.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit (fuel, array cells,
    /// recursion depth) is exhausted.
    pub fn evaluate_all(&mut self) -> Result<WorkbookEvaluation, EvalError> {
        evaluate_workbook_full(
            self.workbook,
            self.registry,
            &mut *self.environment,
            self.limits,
            &self.overlays,
            &self.options,
        )
    }

    /// Recalculate every formula with an injected monotonic millisecond clock.
    /// Function times include argument evaluation and can overlap for nested calls.
    ///
    /// # Errors
    /// Returns the same resource errors as [`Self::evaluate_all`].
    pub fn evaluate_profiled(
        &mut self,
        now: &dyn Fn() -> f64,
    ) -> Result<(WorkbookEvaluation, CalculationProfile), EvalError> {
        let mut profile = Profiler {
            now,
            data: CalculationProfile::default(),
        };
        let output = crate::engine::run_full_evaluation(
            self.workbook,
            self.registry,
            &mut *self.environment,
            self.limits,
            &self.overlays,
            &self.options,
            Some(&mut profile),
        )?;
        Ok((output.evaluation, profile.data))
    }

    /// Evaluates one cell (value, overlay, formula anchor, or spill child)
    /// with full workbook context so spill layout, iterative calculation, and
    /// dynamic references are resolved consistently.
    ///
    /// Diagnostics are filtered to the requested cell.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_cell(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Evaluation, EvalError> {
        let out = evaluate_workbook_full(
            self.workbook,
            self.registry,
            &mut *self.environment,
            self.limits,
            &self.overlays,
            &self.options,
        )?;
        let key = (sheet_id.clone(), addr);
        let value = if let Some(value) = self.overlays.get(&key) {
            value.clone()
        } else if let Some(value) = out.values.get(&key) {
            value.clone()
        } else {
            self.workbook
                .sheet(sheet_id)
                .and_then(|sheet| sheet.cell(addr))
                .and_then(|cell| cell.value())
                .map_or(Value::Empty, Value::from)
        };
        let sheet_name = self
            .workbook
            .sheet(sheet_id)
            .map(|sheet| sheet.name().as_str().to_owned());
        let diagnostics = out
            .diagnostics
            .into_iter()
            .filter(|diagnostic| diagnostic_matches_cell(diagnostic, sheet_name.as_deref(), addr))
            .collect();
        Ok(Evaluation { value, diagnostics })
    }
}

fn diagnostic_matches_cell(
    diagnostic: &Diagnostic,
    sheet_name: Option<&str>,
    addr: CellAddr,
) -> bool {
    let sheet_matches = |sheet: &Option<String>| match (sheet.as_deref(), sheet_name) {
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
        (None, _) => true,
        (Some(_), None) => false,
    };
    match &diagnostic.primary {
        DiagnosticLocation::Cell { sheet, cell } => sheet_matches(sheet) && *cell == addr,
        DiagnosticLocation::FormulaSpan { sheet, cell, .. } => {
            sheet_matches(sheet) && *cell == Some(addr)
        }
        DiagnosticLocation::Sheet { sheet } => {
            sheet_name.is_some_and(|name| sheet.eq_ignore_ascii_case(name))
        }
        _ => false,
    }
}

/// Convenience: evaluate every formula in `workbook` with no runtime overlays.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_workbook(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
) -> Result<WorkbookEvaluation, EvalError> {
    let mut evaluator = WorkbookEvaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_all()
}
