//! Configure and construct workbook calculation sessions.

use super::{
    BTreeMap, BTreeSet, CalcEnvironment, EngineOptions, FunctionRegistry, Limits, MockEnvironment,
    RecalcStats, Workbook, WorkbookEvaluation, WorkbookSession, bind_state, fmt,
};

/// Builder for [`WorkbookSession`] / [`super::IncrementalWorkbookEngine`].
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
    /// Creates a builder with an explicit function registry.
    #[must_use]
    pub fn new(workbook: Workbook, registry: FunctionRegistry) -> Self {
        Self {
            workbook,
            registry,
            environment: None,
            limits: Limits::default(),
            options: EngineOptions::default(),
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
pub fn workbook_session_builder<'a>(
    workbook: Workbook,
    registry: FunctionRegistry,
) -> WorkbookSessionBuilder<'a> {
    WorkbookSessionBuilder::new(workbook, registry)
}
