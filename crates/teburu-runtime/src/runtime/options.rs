//! Recalculation modes and runtime configuration.

use super::{BTreeMap, CapabilityResult, InputValue, Limits, LintConfig, ValidationPolicy, fmt};

/// Recalculation mode for input mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RecalcMode {
    /// Explicit recalculation required after input changes (default).
    #[default]
    Manual,
    /// Each input mutation triggers at most one recalculation, rolling back on
    /// failure.
    Auto,
}

impl RecalcMode {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

impl fmt::Display for RecalcMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Runtime construction and session options.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeOptions {
    /// Shared resource limits (fuel, input sizes/counts, capability sizes,
    /// array cells). Validated at construction.
    pub limits: Limits,
    /// Manual or automatic recalculation on input mutation.
    pub recalc_mode: RecalcMode,
    /// Policy used by [`super::WorkbookRuntime::validate`].
    pub validation_policy: ValidationPolicy,
    /// Default lint configuration used by validation.
    pub lints: LintConfig,
    /// Maximum message outputs retained per workflow run.
    pub max_messages: usize,
    /// Maximum workflow step/auto-resolution iterations per host call.
    pub max_workflow_iterations: usize,
    /// Input responses supplied before requests appear (keyed by request id or
    /// spec name).
    pub prefilled_inputs: BTreeMap<String, InputValue>,
    /// Capability results supplied before requests appear (keyed by request
    /// id).
    pub prefilled_capabilities: BTreeMap<String, CapabilityResult>,
    /// Whether direct cell inputs may overlay formula cells.
    pub allow_direct_formula_overwrite: bool,
}

impl Default for RuntimeOptions {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            recalc_mode: RecalcMode::Manual,
            validation_policy: ValidationPolicy::Strict,
            lints: LintConfig::recommended(),
            max_messages: 256,
            max_workflow_iterations: 256,
            prefilled_inputs: BTreeMap::new(),
            prefilled_capabilities: BTreeMap::new(),
            allow_direct_formula_overwrite: false,
        }
    }
}

impl RuntimeOptions {
    /// Creates default options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets limits.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the recalculation mode.
    #[must_use]
    pub const fn with_recalc_mode(mut self, mode: RecalcMode) -> Self {
        self.recalc_mode = mode;
        self
    }

    /// Sets the validation policy.
    #[must_use]
    pub const fn with_validation_policy(mut self, policy: ValidationPolicy) -> Self {
        self.validation_policy = policy;
        self
    }

    /// Sets the lint configuration.
    #[must_use]
    pub fn with_lints(mut self, lints: LintConfig) -> Self {
        self.lints = lints;
        self
    }

    /// Sets the maximum retained messages per run.
    #[must_use]
    pub const fn with_max_messages(mut self, max_messages: usize) -> Self {
        self.max_messages = max_messages;
        self
    }

    /// Sets the maximum workflow iterations per host call.
    #[must_use]
    pub const fn with_max_workflow_iterations(mut self, max_iterations: usize) -> Self {
        self.max_workflow_iterations = max_iterations;
        self
    }

    /// Prefills an input response (keyed by request id or spec name).
    #[must_use]
    pub fn with_prefilled_input(mut self, key: impl Into<String>, value: InputValue) -> Self {
        self.prefilled_inputs.insert(key.into(), value);
        self
    }

    /// Prefills a capability result (keyed by request id).
    #[must_use]
    pub fn with_prefilled_capability(
        mut self,
        key: impl Into<String>,
        result: CapabilityResult,
    ) -> Self {
        self.prefilled_capabilities.insert(key.into(), result);
        self
    }

    /// Allows direct cell inputs to overlay formula cells.
    #[must_use]
    pub const fn with_allow_direct_formula_overwrite(mut self, allow: bool) -> Self {
        self.allow_direct_formula_overwrite = allow;
        self
    }
}
