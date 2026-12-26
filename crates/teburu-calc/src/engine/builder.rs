//! Configure and construct workbook calculation sessions.

use super::{
    BTreeMap, BTreeSet, CalcEnvironment, CellKey, EngineOptions, FunctionRegistry, Limits,
    MockEnvironment, Value, Workbook, WorkbookEvaluation, WorkbookSession, bind_state, fmt,
};
use crate::workbook_eval::{CalculationProfile, Profiler};

/// Builder for [`WorkbookSession`] / [`super::IncrementalWorkbookEngine`].
pub struct WorkbookSessionBuilder<'a> {
    workbook: Workbook,
    registry: FunctionRegistry,
    environment: Option<Box<dyn CalcEnvironment + 'a>>,
    limits: Limits,
    options: EngineOptions,
    overlays: BTreeMap<CellKey, Value>,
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
    /// Creates a builder with an explicit function registry.
    #[must_use]
    pub fn new(workbook: Workbook, registry: FunctionRegistry) -> Self {
        Self {
            workbook,
            registry,
            environment: None,
            limits: Limits::default(),
            options: EngineOptions::default(),
            overlays: BTreeMap::new(),
        }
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

    /// Installs runtime overlays.
    #[must_use]
    pub fn with_overlays(mut self, overlays: BTreeMap<CellKey, Value>) -> Self {
        self.overlays = overlays;
        self
    }

    /// Builds the session.
    #[must_use]
    pub fn build(self) -> WorkbookSession<'a> {
        let (compiled, graph) = bind_state(&self.workbook, &self.registry, &self.limits);
        self.finish(
            super::FullEvaluationOutput {
                compiled,
                graph,
                evaluation: WorkbookEvaluation::default(),
                indexes: super::PersistentIndexes::default(),
            },
            false,
        )
    }

    /// Build and calculate once, retaining the graph and results for subsequent edits.
    ///
    /// # Errors
    /// Returns an evaluation error if a resource limit is exceeded.
    pub fn build_profiled(
        mut self,
        now: &dyn Fn() -> f64,
    ) -> Result<(WorkbookSession<'a>, CalculationProfile), super::EvalError> {
        let mut profile = Profiler {
            now,
            data: CalculationProfile::default(),
        };
        let environment = self
            .environment
            .get_or_insert_with(|| Box::new(MockEnvironment::default()));
        let output = super::run_full_evaluation(
            &self.workbook,
            &self.registry,
            environment.as_mut(),
            &self.limits,
            &self.overlays,
            &self.options,
            Some(&mut profile),
        )?;
        Ok((self.finish(output, true), profile.data))
    }

    fn finish(self, output: super::FullEvaluationOutput, calculated: bool) -> WorkbookSession<'a> {
        let super::FullEvaluationOutput {
            compiled,
            graph,
            evaluation,
            indexes,
        } = output;
        let environment = self
            .environment
            .unwrap_or_else(|| Box::new(MockEnvironment::default()));
        let count = if calculated { graph.node_count() } else { 0 };
        let epoch = u64::from(calculated);
        let last_stats =
            super::stats_from_evaluation(calculated, 0, epoch, 0, &evaluation, count, count);
        WorkbookSession {
            workbook: self.workbook,
            registry: self.registry,
            environment,
            limits: self.limits,
            options: self.options,
            compiled,
            bound: super::LazyBound::default(),
            graph,
            indexes,
            overlays: self.overlays,
            evaluation,
            revision: 0,
            epoch,
            pending_edits: BTreeSet::new(),
            pending_formula_change: false,
            has_calculated: calculated,
            last_stats,
        }
    }
}

/// Creates a [`WorkbookSessionBuilder`] for `workbook`.
#[must_use]
pub fn workbook_session_builder<'a>(
    workbook: Workbook,
    registry: FunctionRegistry,
) -> WorkbookSessionBuilder<'a> {
    WorkbookSessionBuilder::new(workbook, registry)
}
