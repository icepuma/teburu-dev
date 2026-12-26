//! Keep a calculation session between edits without its environment.

use super::{
    BTreeMap, BTreeSet, CalcEnvironment, CalcGraph, CellKey, CompiledWorkbook, EngineOptions,
    FunctionRegistry, LazyBound, Limits, PersistentIndexes, RecalcStats, Value, Workbook,
    WorkbookEvaluation, WorkbookSession,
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
    compiled: CompiledWorkbook,
    graph: CalcGraph,
    indexes: PersistentIndexes,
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
            compiled: self.compiled,
            bound: LazyBound::default(),
            graph: self.graph,
            indexes: self.indexes,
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
            compiled: self.compiled,
            graph: self.graph,
            indexes: self.indexes,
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
}
