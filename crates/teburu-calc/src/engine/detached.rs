//! Keep a calculation session between edits without its environment.

use super::{
    BTreeMap, BTreeSet, BoundWorkbook, CalcEnvironment, CalcGraph, CalculationProfile, CellKey,
    DIAG_DYNAMIC_PASS_LIMIT, DIAG_STABILIZATION_LIMIT, EngineOptions, FunctionRegistry, Limits,
    PreboundCell, RecalcStats, Value, Workbook, WorkbookEvaluation, WorkbookSession,
};

/// A [`WorkbookSession`] without its calculation environment.
///
/// Hosts can clone it, send it to another thread and give each recalculation a
/// new environment.
#[derive(Debug, Clone)]
pub struct DetachedSession {
    workbook: Workbook,
    registry: FunctionRegistry,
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

// Recalculation takes the session by value, so a panic cannot leave a partly
// updated one behind. Registered functions are shared and immutable.
impl std::panic::UnwindSafe for DetachedSession {}

impl DetachedSession {
    /// Continues the session with `environment`.
    #[must_use]
    pub fn attach<'a>(self, environment: Box<dyn CalcEnvironment + 'a>) -> WorkbookSession<'a> {
        WorkbookSession {
            workbook: self.workbook,
            registry: self.registry,
            environment,
            limits: self.limits,
            options: self.options,
            bound: self.bound,
            prebound: self.prebound,
            graph: self.graph,
            overlays: self.overlays,
            evaluation: self.evaluation,
            revision: self.revision,
            epoch: self.epoch,
            pending_edits: self.pending_edits,
            pending_formula_change: self.pending_formula_change,
            has_calculated: self.has_calculated,
            last_stats: self.last_stats,
        }
    }

    /// Returns the results of the last successful recalculation.
    #[must_use]
    pub fn evaluation(&self) -> &WorkbookEvaluation {
        &self.evaluation
    }
}

impl WorkbookSession<'_> {
    /// Drops the environment and keeps the rest of the session.
    #[must_use]
    pub fn detach(self) -> DetachedSession {
        DetachedSession {
            workbook: self.workbook,
            registry: self.registry,
            limits: self.limits,
            options: self.options,
            bound: self.bound,
            prebound: self.prebound,
            graph: self.graph,
            overlays: self.overlays,
            evaluation: self.evaluation,
            revision: self.revision,
            epoch: self.epoch,
            pending_edits: self.pending_edits,
            pending_formula_change: self.pending_formula_change,
            has_calculated: self.has_calculated,
            last_stats: self.last_stats,
        }
    }

    /// Returns whether the next edit can reuse this session and still give the
    /// results of a new calculation. `profile` belongs to the last recalculation.
    ///
    /// A new calculation resets the deterministic random stream. It also finds
    /// spill obstructions and incomplete dynamic dependency sets from scratch.
    #[must_use]
    pub fn is_reusable(&self, profile: &CalculationProfile) -> bool {
        self.evaluation.spills.is_empty()
            && !self.evaluation.diagnostics.iter().any(|diagnostic| {
                matches!(
                    diagnostic.code.as_str(),
                    DIAG_DYNAMIC_PASS_LIMIT | DIAG_STABILIZATION_LIMIT
                )
            })
            && !["RAND", "RANDARRAY", "RANDBETWEEN"]
                .iter()
                .any(|name| profile.functions.contains_key(*name))
    }
}
