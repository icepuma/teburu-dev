//! Metadata-driven worksheet-function ABI and registry.
//!
//! Functions registered here carry explicit [`FunctionMetadata`] describing
//! canonical name, aliases, arity (including optional/omitted arguments),
//! category, volatility, argument evaluation mode, array behavior, capability
//! requirements, prefixes, and version metadata. Built-in pilot functions are
//! registered by [`FunctionRegistry::with_builtins`]; host/custom/VBA functions
//! register through the same API ([`FunctionRegistry::register`],
//! [`FunctionRegistry::register_closure`], [`FunctionRegistry::register_arc`],
//! and [`FunctionRegistry::register_factory`]).
//!
//! # Argument evaluation modes
//!
//! - [`ArgMode::Value`]: the evaluator eagerly evaluates each argument and
//!   dereferences references into scalar/array values before calling the
//!   function. Error values are passed as data so functions like `ISERROR` can
//!   inspect them.
//! - [`ArgMode::Reference`]: arguments are evaluated but references stay
//!   [`Value::Reference`], allowing range-aware functions (`SUM`, `ROW`,
//!   `ISREF`, `INDEX`, ...) to inspect geometry or iterate sparse cells.
//! - [`ArgMode::Lazy`]: unevaluated argument expressions are handed to the
//!   function as [`CallArg::Lazy`] so short-circuiting functions (`IF`,
//!   `IFERROR`, `IFS`, `SWITCH`, `CHOOSE`, `XLOOKUP`) evaluate only selected
//!   branches.
//!
//! Array lifting is performed by operators and by function helpers according to
//! [`ArrayBehavior`]; metadata is advisory for function authors and available
//! to hosts/catalogs.
//!
//! # Errors
//!
//! Unknown functions evaluate to `#NAME?` plus a diagnostic in the evaluator.
//! Wrong arity yields `#VALUE!` plus `TB-CALC-FUNCTION-ARITY`. Duplicate
//! canonical names or alias collisions are rejected at registration time with a
//! typed [`RegistryError`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use teburu_core::address::CellAddr;
use teburu_core::date::DateSystem;
use teburu_core::ids::SheetId;
use teburu_core::value::ExcelError;
use teburu_core::workbook::Workbook;

use crate::builtins as builtins_module;
use crate::coerce::Locale;
use crate::env::CalcEnvironment;
use crate::error::{EvalError, FunctionResult};
use crate::functions::{FunctionOrigin, canonical_function_name};
use crate::ir::BoundExpr;
use crate::value::{Array, Reference, Value};

/// High-level category of a worksheet function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FunctionCategory {
    /// Logical and conditional functions (`IF`, `AND`, ...).
    Logical,
    /// Information functions (`ISERROR`, `TYPE`, ...).
    Information,
    /// Mathematical and trigonometric functions.
    Math,
    /// Statistical, distribution, and regression functions.
    Statistical,
    /// Text functions.
    Text,
    /// Date and time functions.
    Date,
    /// Lookup and reference functions.
    Lookup,
    /// Dynamic-array and lambda-helper functions.
    Array,
    /// Financial functions.
    Financial,
    /// Engineering functions.
    Engineering,
    /// Database functions.
    Database,
    /// Cube/OLAP functions.
    Cube,
    /// Web and external capability functions.
    Web,
    /// Host/custom/VBA user-defined functions.
    UserDefined,
    /// Any other category.
    Other,
}

impl FunctionCategory {
    /// Returns the stable lowercase identifier for this category.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Logical => "logical",
            Self::Information => "information",
            Self::Math => "math",
            Self::Statistical => "statistical",
            Self::Text => "text",
            Self::Date => "date",
            Self::Lookup => "lookup",
            Self::Array => "array",
            Self::Financial => "financial",
            Self::Engineering => "engineering",
            Self::Database => "database",
            Self::Cube => "cube",
            Self::Web => "web",
            Self::UserDefined => "user_defined",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for FunctionCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Volatility classification for recalculation scheduling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Volatility {
    /// Deterministic given arguments and workbook state.
    NonVolatile,
    /// Depends on time, randomness, or environment state and must be
    /// recalculated each calculation pass.
    Volatile,
}

impl Volatility {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NonVolatile => "non_volatile",
            Self::Volatile => "volatile",
        }
    }
}

impl fmt::Display for Volatility {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Argument evaluation strategy requested by a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArgMode {
    /// Eagerly evaluate arguments to dereferenced values.
    Value,
    /// Evaluate arguments preserving worksheet references.
    Reference,
    /// Pass unevaluated argument expressions for lazy/short-circuit evaluation.
    Lazy,
}

impl ArgMode {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Reference => "reference",
            Self::Lazy => "lazy",
        }
    }
}

impl fmt::Display for ArgMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Declared array behavior of a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArrayBehavior {
    /// Operates on scalars only; callers may lift elementwise or return
    /// `#VALUE!`.
    Scalar,
    /// Supports elementwise array lifting/broadcasting.
    ElementwiseLifted,
    /// Accepts arrays/references directly and shapes its own result.
    ArrayAware,
}

impl ArrayBehavior {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::ElementwiseLifted => "elementwise_lifted",
            Self::ArrayAware => "array_aware",
        }
    }
}

impl fmt::Display for ArrayBehavior {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Complete metadata record for a registered worksheet function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionMetadata {
    /// Canonical uppercase prefix-stripped name.
    pub canonical_name: String,
    /// Alternative/legacy names resolving to this function.
    pub aliases: Vec<String>,
    /// Minimum number of arguments (including omitted placeholders).
    pub min_args: usize,
    /// Maximum number of arguments, or `None` for variadic functions.
    pub max_args: Option<usize>,
    /// Function category.
    pub category: FunctionCategory,
    /// Volatility classification.
    pub volatility: Volatility,
    /// Argument evaluation strategy.
    pub arg_mode: ArgMode,
    /// Declared array behavior.
    pub array_behavior: ArrayBehavior,
    /// Capability/provider requirement names (empty for pure functions).
    pub capabilities: Vec<String>,
    /// OOXML/future-function prefix chain (for example `_xlfn.`), when any.
    pub prefix: Option<String>,
    /// Function/ABI version metadata string.
    pub version: String,
    /// Origin classification (built-in, host, VBA, custom).
    pub origin: FunctionOrigin,
}

impl FunctionMetadata {
    /// Creates metadata with defaults: no aliases, `Value` arg mode,
    /// `ElementwiseLifted`? No: `Scalar` array behavior, non-volatile, no
    /// capabilities, version `"1.0"`, and [`FunctionOrigin::Builtin`].
    ///
    /// `canonical_name` is normalized through
    /// [`crate::functions::canonical_function_name`] (recognized `_xlfn`/
    /// `_xlws`/`_xlpm` prefixes stripped and uppercased).
    #[must_use]
    pub fn new(
        canonical_name: impl AsRef<str>,
        min_args: usize,
        max_args: Option<usize>,
        category: FunctionCategory,
    ) -> Self {
        let canonical = canonical_function_name(canonical_name.as_ref());
        let prefix = teburu_formula::lookup_function_metadata(&canonical).and_then(|meta| {
            if meta.name.eq_ignore_ascii_case(&canonical) && !meta.future_prefixes.is_empty() {
                Some(
                    meta.future_prefixes
                        .iter()
                        .map(|prefix| prefix.as_str())
                        .collect::<String>(),
                )
            } else {
                None
            }
        });
        Self {
            canonical_name: canonical,
            aliases: Vec::new(),
            min_args,
            max_args,
            category,
            volatility: Volatility::NonVolatile,
            arg_mode: ArgMode::Value,
            array_behavior: ArrayBehavior::Scalar,
            capabilities: Vec::new(),
            prefix,
            version: "1.0".to_owned(),
            origin: FunctionOrigin::Builtin,
        }
    }

    /// Adds aliases to this metadata record.
    #[must_use]
    pub fn with_aliases<I, S>(mut self, aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for alias in aliases {
            let canonical_alias = canonical_function_name(alias.as_ref());
            if !self.aliases.contains(&canonical_alias) {
                self.aliases.push(canonical_alias);
            }
        }
        self
    }

    /// Adds one alias to this metadata record.
    #[must_use]
    pub fn with_alias(mut self, alias: impl AsRef<str>) -> Self {
        let canonical_alias = canonical_function_name(alias.as_ref());
        if !self.aliases.contains(&canonical_alias) {
            self.aliases.push(canonical_alias);
        }
        self
    }

    /// Sets the volatility classification.
    #[must_use]
    pub const fn with_volatility(mut self, volatility: Volatility) -> Self {
        self.volatility = volatility;
        self
    }

    /// Sets the argument evaluation mode.
    #[must_use]
    pub const fn with_arg_mode(mut self, arg_mode: ArgMode) -> Self {
        self.arg_mode = arg_mode;
        self
    }

    /// Sets the declared array behavior.
    #[must_use]
    pub const fn with_array_behavior(mut self, array_behavior: ArrayBehavior) -> Self {
        self.array_behavior = array_behavior;
        self
    }

    /// Adds a capability/provider requirement name.
    #[must_use]
    pub fn with_capability(mut self, capability: impl Into<String>) -> Self {
        let capability = capability.into();
        if !self.capabilities.contains(&capability) {
            self.capabilities.push(capability);
        }
        self
    }

    /// Sets the version metadata string.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Sets the OOXML/future prefix chain.
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Sets the function origin classification.
    #[must_use]
    pub const fn with_origin(mut self, origin: FunctionOrigin) -> Self {
        self.origin = origin;
        self
    }

    /// Validates the metadata arity bounds and non-empty canonical name.
    ///
    /// # Errors
    ///
    /// Returns [`RegistryError::InvalidMetadata`] when the canonical name is
    /// empty or `min_args > max_args`.
    pub fn validate(&self) -> Result<(), RegistryError> {
        if self.canonical_name.is_empty() {
            return Err(RegistryError::InvalidMetadata {
                name: self.canonical_name.clone(),
                reason: "canonical name must not be empty",
            });
        }
        if let Some(max_args) = self.max_args
            && self.min_args > max_args
        {
            return Err(RegistryError::InvalidMetadata {
                name: self.canonical_name.clone(),
                reason: "min_args must not exceed max_args",
            });
        }
        let mut seen_aliases = BTreeSet::new();
        for alias in &self.aliases {
            if alias == &self.canonical_name {
                continue;
            }
            if !seen_aliases.insert(alias.as_str()) {
                return Err(RegistryError::InvalidMetadata {
                    name: self.canonical_name.clone(),
                    reason: "duplicate alias within function metadata",
                });
            }
        }
        Ok(())
    }

    /// Returns whether the function accepts variadic trailing arguments.
    #[must_use]
    pub const fn is_variadic(&self) -> bool {
        self.max_args.is_none()
    }

    /// Returns whether a call with `arg_count` arguments satisfies arity.
    #[must_use]
    pub const fn accepts_arity(&self, arg_count: usize) -> bool {
        if arg_count < self.min_args {
            return false;
        }
        match self.max_args {
            Some(max_args) => arg_count <= max_args,
            None => true,
        }
    }
}

/// An evaluated or lazily deferred function argument.
#[derive(Debug, Clone, PartialEq)]
pub enum CallArg<'a> {
    /// Argument position was omitted or is a synthetic missing marker.
    Missing,
    /// Eagerly evaluated value (dereferenced in `Value` mode, reference kept in
    /// `Reference` mode).
    Value(Value),
    /// Unevaluated expression passed in `Lazy` mode.
    Lazy(&'a BoundExpr),
}

/// Runtime services exposed to worksheet functions during invocation.
///
/// This trait is implemented by the evaluator. Custom functions receive a
/// `&mut dyn FunctionContext` and can evaluate lazy arguments, query the
/// current cell context, read cell values (recursively evaluating formulas),
/// materialize references, build bounded arrays, invoke lambdas, consume fuel,
/// and access injected environment services.
pub trait FunctionContext {
    /// Evaluates an argument lazily, returning a clone for an already evaluated
    /// argument and [`Value::Missing`] for a missing argument.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when resource limits are exhausted.
    fn evaluate(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError>;

    /// Evaluates an argument and dereferences worksheet references into scalar
    /// values or bounded arrays.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when resource limits are exhausted.
    fn evaluate_value(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError>;

    /// Consumes `steps` of evaluation fuel.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::FuelExhausted`] if the budget is exceeded.
    fn consume_fuel(&mut self, steps: u64) -> Result<(), EvalError>;

    /// Returns the active locale.
    fn locale(&self) -> &Locale;

    /// Returns the active workbook date system.
    fn date_system(&self) -> DateSystem;

    /// Returns the evaluated workbook.
    fn workbook(&self) -> &Workbook;

    /// Returns the sheet identifier of the formula being evaluated.
    fn current_sheet_id(&self) -> &SheetId;

    /// Returns the sheet name of the formula being evaluated.
    fn current_sheet_name(&self) -> &str;

    /// Returns the formula cell anchor, when known.
    fn current_address(&self) -> Option<CellAddr>;

    /// Returns the value of a cell, recursively evaluating formula cells with
    /// memoization and cycle detection.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when resource limits are exhausted.
    fn cell_value(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<Value, EvalError>;

    /// Returns whether `addr` on `sheet_id` stores a formula.
    fn is_formula_cell(&self, sheet_id: &SheetId, addr: CellAddr) -> bool;

    /// Returns the raw formula text of a cell, when it stores a formula.
    fn formula_text(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<String>;

    /// Materializes a single-area reference into a bounded 2D array.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::ArrayLimitExceeded`] when the area exceeds
    /// `max_array_cells` or [`EvalError::RecursionLimitExceeded`] on recursion
    /// limits.
    fn reference_to_array(&mut self, reference: &Reference) -> Result<Array, EvalError>;

    /// Creates a bounded array, enforcing `max_array_cells`.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::ArrayLimitExceeded`] when the array exceeds the
    /// configured cell limit.
    fn make_array(&self, rows: usize, cols: usize, values: Vec<Value>) -> Result<Array, EvalError>;

    /// Invokes a lambda value with evaluated arguments.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] on recursion/limit exhaustion, or `#VALUE!`
    /// behaviour represented as a value result for non-lambda callables.
    fn call_lambda(&mut self, callable: &Value, args: Vec<Value>) -> Result<Value, EvalError>;

    /// Returns the injected environment immutably.
    fn environment(&self) -> &dyn CalcEnvironment;

    /// Returns the injected environment mutably.
    fn environment_mut(&mut self) -> &mut dyn CalcEnvironment;

    /// Returns an optional host capability/provider text value.
    fn capability(&self, name: &str) -> Option<String>;

    /// Returns the configured maximum array cell budget.
    fn max_array_cells(&self) -> u64;

    /// Records a resolved dynamic reference (used by `INDIRECT`/`OFFSET`) for
    /// dependency tracking and bounded tracing.
    ///
    /// The default implementation ignores the call so existing custom
    /// [`FunctionContext`] implementations remain source compatible.
    fn record_dynamic_reference(&mut self, function: &str, reference: &Reference) {
        let _ = (function, reference);
    }

    /// Resolves reference text for `INDIRECT` (A1 syntax, sheet-qualified
    /// references, ranges, and defined names).
    ///
    /// Returns [`Value::Reference`] when `text` resolves to a reference and an
    /// error value (`#REF!`/`#NAME?`/...) otherwise. The default implementation
    /// always returns `#REF!`.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when resource limits are exhausted while binding
    /// or evaluating the textual reference.
    fn resolve_reference_text(&mut self, text: &str) -> Result<Value, EvalError> {
        let _ = text;
        Ok(Value::Error(ExcelError::Ref))
    }

    /// Records a host-capability unavailability/permission diagnostic for the
    /// current formula evaluation.
    ///
    /// The default implementation is a no-op so custom
    /// [`FunctionContext`] implementations remain source compatible. The
    /// built-in evaluator emits a `TB-CALC-CAPABILITY-UNAVAILABLE` diagnostic
    /// (category `capability`, severity `warning`) for capability-gated
    /// functions when their host capability is absent or denied.
    fn record_capability_issue(&mut self, function: &str, capability: &str) {
        let _ = (function, capability);
    }

    /// Returns whether a worksheet row is manually hidden according to the
    /// injected environment.
    ///
    /// Defaults to [`CalcEnvironment::is_row_hidden`]; rows are 1-based Excel
    /// row numbers and `sheet_name` is the canonical sheet name. Used by
    /// `SUBTOTAL`/`AGGREGATE` hidden-row behavior.
    fn row_hidden(&self, sheet_name: &str, row: u32) -> bool {
        self.environment().is_row_hidden(sheet_name, row)
    }

    /// Returns whether a worksheet row is hidden by an active filter according
    /// to the injected environment.
    fn row_filtered(&self, sheet_name: &str, row: u32) -> bool {
        self.environment().is_row_filtered(sheet_name, row)
    }

    /// Returns whether the formula stored at `(sheet_id, addr)` calls any of
    /// the named worksheet functions.
    ///
    /// Defaults to scanning [`FunctionContext::formula_text`] with
    /// [`crate::functions::formula_mentions_function`]. Used by `SUBTOTAL` and
    /// `AGGREGATE` to suppress nested aggregate cells.
    fn cell_formula_mentions(
        &self,
        sheet_id: &SheetId,
        addr: CellAddr,
        function_names: &[&str],
    ) -> bool {
        self.formula_text(sheet_id, addr)
            .is_some_and(|text| crate::functions::formula_mentions_function(&text, function_names))
    }

    /// Search a stable first row or column. Return the axis length for a miss,
    /// or None when the caller must use ordinary evaluation. A table read
    /// accounts for extra fuel if its formula cells require individual reads.
    fn indexed_position(
        &mut self,
        _area: &crate::value::Area,
        _horizontal: bool,
        _key: &Value,
        _approximate: bool,
        _table_read: bool,
    ) -> Option<usize> {
        None
    }

    /// Optional fast path for SUM over stored numbers. Return None to use ordinary evaluation.
    ///
    /// # Errors
    /// Returns a fuel error when the equivalent cell reads exceed the budget.
    fn stored_sum(&mut self, _reference: &Reference) -> Result<Option<f64>, EvalError> {
        Ok(None)
    }

    /// Returns populated cell coordinates inside `reference` in deterministic
    /// sheet/row-major order.
    ///
    /// The evaluator overrides this to include spill children and runtime
    /// overlays in addition to stored workbook cells so sparse aggregations see
    /// dynamic-array results without materializing whole columns.
    fn populated_cells_in_reference(&self, reference: &Reference) -> Vec<(SheetId, CellAddr)> {
        let workbook = self.workbook();
        let mut targets = Vec::new();
        for area in reference.areas() {
            if let Some(sheet) = workbook.sheet(&area.sheet_id) {
                for addr in sheet.data().keys_range(area.bounds) {
                    targets.push((area.sheet_id.clone(), addr));
                }
            }
        }
        targets
    }
}

/// Object-safe interface implemented by every worksheet function.
pub trait Function: Send + Sync + fmt::Debug {
    /// Invokes the function with evaluated/lazy arguments.
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::FunctionError::Excel`] for an Excel error result
    /// or [`crate::error::FunctionError::Eval`] for hard engine/resource
    /// failures.
    fn call(&self, ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value>;
}

type ClosureFn = dyn for<'ctx, 'arg> Fn(&'ctx mut dyn FunctionContext, &[CallArg<'arg>]) -> FunctionResult<Value>
    + Send
    + Sync;

/// Adapter implementing [`Function`] for a Rust closure.
struct ClosureFunction {
    name: String,
    func: Box<ClosureFn>,
}

impl fmt::Debug for ClosureFunction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClosureFunction")
            .field("name", &self.name)
            .finish()
    }
}

impl Function for ClosureFunction {
    fn call(&self, ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
        (self.func)(ctx, args)
    }
}

/// Adapter implementing [`Function`] for a plain function pointer.
struct NativeFunction {
    name: &'static str,
    func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
}

impl fmt::Debug for NativeFunction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NativeFunction")
            .field("name", &self.name)
            .finish()
    }
}

impl Function for NativeFunction {
    fn call(&self, ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
        (self.func)(ctx, args)
    }
}

/// A metadata + implementation pair registered in a [`FunctionRegistry`].
#[derive(Debug, Clone)]
pub struct RegisteredFunction {
    metadata: FunctionMetadata,
    function: Arc<dyn Function>,
}

impl RegisteredFunction {
    /// Returns the function metadata.
    #[must_use]
    pub const fn metadata(&self) -> &FunctionMetadata {
        &self.metadata
    }

    /// Returns the function implementation handle.
    #[must_use]
    pub fn function(&self) -> Arc<dyn Function> {
        Arc::clone(&self.function)
    }
}

/// A function definition produced by a [`FunctionFactory`].
#[derive(Debug, Clone)]
pub struct FunctionDefinition {
    /// Metadata for the function.
    pub metadata: FunctionMetadata,
    /// Function implementation.
    pub function: Arc<dyn Function>,
}

impl FunctionDefinition {
    /// Creates a function definition.
    #[must_use]
    pub fn new(metadata: FunctionMetadata, function: Arc<dyn Function>) -> Self {
        Self { metadata, function }
    }
}

/// Provider/factory hook for registering groups of host/custom functions.
pub trait FunctionFactory {
    /// Creates the function definitions to register.
    fn create(&self) -> Vec<FunctionDefinition>;
}

/// Errors produced when registering a function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// Metadata is invalid (empty name or inverted arity bounds).
    InvalidMetadata {
        /// Offending function/name.
        name: String,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// A function with the same canonical name is already registered.
    DuplicateFunction {
        /// Duplicated canonical name.
        name: String,
    },
    /// An alias collides with another alias.
    DuplicateAlias {
        /// Colliding alias spelling.
        alias: String,
        /// Canonical name already owning the alias.
        existing: String,
    },
    /// An alias collides with a registered canonical function name.
    AliasCollidesWithFunction {
        /// Colliding alias spelling.
        alias: String,
        /// Existing canonical function name.
        existing: String,
    },
    /// A canonical function name collides with an existing alias.
    FunctionCollidesWithAlias {
        /// Canonical function name.
        name: String,
        /// Canonical function owning the alias.
        existing: String,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMetadata { name, reason } => {
                write!(
                    formatter,
                    "invalid metadata for function {name:?}: {reason}"
                )
            }
            Self::DuplicateFunction { name } => {
                write!(formatter, "function {name:?} is already registered")
            }
            Self::DuplicateAlias { alias, existing } => write!(
                formatter,
                "alias {alias:?} is already registered for function {existing:?}"
            ),
            Self::AliasCollidesWithFunction { alias, existing } => write!(
                formatter,
                "alias {alias:?} collides with registered function {existing:?}"
            ),
            Self::FunctionCollidesWithAlias { name, existing } => write!(
                formatter,
                "function {name:?} collides with alias owned by {existing:?}"
            ),
        }
    }
}

impl std::error::Error for RegistryError {}

/// Deterministic metadata-driven function registry.
///
/// Lookup is case-insensitive, strips recognized `_xlfn`/`_xlws` prefixes
/// through [`canonical_function_name`], and resolves registered aliases.
/// Registration rejects duplicate canonical names and alias/name collisions.
/// Iteration is ordered by canonical name (no hash-map iteration in outputs).
#[derive(Debug, Clone)]
pub struct FunctionRegistry {
    pub(crate) builtin_only: bool,
    entries: BTreeMap<String, RegisteredFunction>,
    aliases: BTreeMap<String, String>,
}

impl FunctionRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            builtin_only: false,
            entries: BTreeMap::new(),
            aliases: BTreeMap::new(),
        }
    }

    /// Creates a registry pre-populated with the pilot built-in function set.
    ///
    /// # Panics
    ///
    /// Never panics for the checked-in built-in table; duplicate metadata is
    /// covered by unit tests.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        if let Err(error) = builtins_module::register_all(&mut registry) {
            panic!("built-in function metadata must be unique: {error}");
        }
        registry.builtin_only = true;
        registry
    }

    /// Registers a metadata + `Arc<dyn Function>` pair.
    ///
    /// # Errors
    ///
    /// Returns [`RegistryError`] for invalid metadata, duplicate canonical
    /// names, or alias/name collisions.
    pub fn register_arc(
        &mut self,
        metadata: FunctionMetadata,
        function: Arc<dyn Function>,
    ) -> Result<(), RegistryError> {
        metadata.validate()?;
        let canonical = metadata.canonical_name.clone();
        if let Some(existing) = self.aliases.get(&canonical) {
            return Err(RegistryError::FunctionCollidesWithAlias {
                name: canonical,
                existing: existing.clone(),
            });
        }
        if self.entries.contains_key(&canonical) {
            return Err(RegistryError::DuplicateFunction { name: canonical });
        }
        for alias in &metadata.aliases {
            if alias.is_empty() {
                return Err(RegistryError::InvalidMetadata {
                    name: canonical,
                    reason: "alias must not be empty",
                });
            }
            if alias == &canonical {
                continue;
            }
            if self.entries.contains_key(alias) {
                return Err(RegistryError::AliasCollidesWithFunction {
                    alias: alias.clone(),
                    existing: alias.clone(),
                });
            }
            if let Some(existing) = self.aliases.get(alias) {
                return Err(RegistryError::DuplicateAlias {
                    alias: alias.clone(),
                    existing: existing.clone(),
                });
            }
        }
        for alias in &metadata.aliases {
            if alias != &canonical {
                self.aliases.insert(alias.clone(), canonical.clone());
            }
        }
        self.builtin_only = false;
        self.entries
            .insert(canonical, RegisteredFunction { metadata, function });
        Ok(())
    }

    /// Registers a concrete [`Function`] implementation.
    ///
    /// # Errors
    ///
    /// See [`FunctionRegistry::register_arc`].
    pub fn register<F>(
        &mut self,
        metadata: FunctionMetadata,
        function: F,
    ) -> Result<(), RegistryError>
    where
        F: Function + 'static,
    {
        self.register_arc(metadata, Arc::new(function))
    }

    /// Registers a Rust closure as a host/custom function.
    ///
    /// The closure receives the function context and call arguments exactly
    /// like a [`Function`] implementation.
    ///
    /// # Errors
    ///
    /// See [`FunctionRegistry::register_arc`].
    pub fn register_closure<F>(
        &mut self,
        metadata: FunctionMetadata,
        func: F,
    ) -> Result<(), RegistryError>
    where
        F: for<'ctx, 'arg> Fn(
                &'ctx mut dyn FunctionContext,
                &[CallArg<'arg>],
            ) -> FunctionResult<Value>
            + Send
            + Sync
            + 'static,
    {
        let name = metadata.canonical_name.clone();
        self.register_arc(
            metadata,
            Arc::new(ClosureFunction {
                name,
                func: Box::new(func),
            }),
        )
    }

    /// Registers a built-in/native function pointer.
    ///
    /// # Errors
    ///
    /// See [`FunctionRegistry::register_arc`].
    pub fn register_native(
        &mut self,
        metadata: FunctionMetadata,
        name: &'static str,
        func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
    ) -> Result<(), RegistryError> {
        self.register_arc(metadata, Arc::new(NativeFunction { name, func }))
    }

    /// Registers all definitions produced by a [`FunctionFactory`].
    ///
    /// Registration is atomic on metadata/duplicate errors: earlier definitions
    /// from the same factory are applied in deterministic order; on error the
    /// caller may inspect [`RegistryError`].
    ///
    /// # Errors
    ///
    /// Returns the first registration error.
    pub fn register_factory(&mut self, factory: &dyn FunctionFactory) -> Result<(), RegistryError> {
        for definition in factory.create() {
            self.register_arc(definition.metadata, definition.function)?;
        }
        Ok(())
    }

    /// Returns the canonical registered name for `name`, resolving recognized
    /// prefixes and aliases.
    #[must_use]
    pub fn resolve_canonical(&self, name: &str) -> Option<String> {
        let canonical = canonical_function_name(name);
        if self.entries.contains_key(&canonical) {
            return Some(canonical);
        }
        self.aliases.get(&canonical).cloned()
    }

    /// Looks up a registered function by canonical name, prefix variant, or
    /// alias.
    #[must_use]
    pub fn lookup(&self, name: &str) -> Option<&RegisteredFunction> {
        let canonical = canonical_function_name(name);
        if let Some(entry) = self.entries.get(&canonical) {
            return Some(entry);
        }
        self.aliases
            .get(&canonical)
            .and_then(|target| self.entries.get(target))
    }

    /// Returns the metadata for `name`, if registered.
    #[must_use]
    pub fn metadata(&self, name: &str) -> Option<&FunctionMetadata> {
        self.lookup(name).map(RegisteredFunction::metadata)
    }

    /// Returns whether `name` resolves to a registered function.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }

    /// Returns the number of registered canonical functions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the registry is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates registered functions in deterministic canonical-name order.
    pub fn functions(&self) -> impl Iterator<Item = &RegisteredFunction> {
        self.entries.values()
    }

    /// Returns metadata of registered functions in a category, sorted by
    /// canonical name.
    #[must_use]
    pub fn by_category(&self, category: FunctionCategory) -> Vec<&FunctionMetadata> {
        self.entries
            .values()
            .map(RegisteredFunction::metadata)
            .filter(|metadata| metadata.category == category)
            .collect()
    }

    /// Creates a filtered registry containing entries matching `predicate`.
    ///
    /// Useful for category/feature-pack trimmed builds; aliases are rebuilt so
    /// only aliases of retained functions remain.
    #[must_use]
    pub fn filter<F>(&self, predicate: F) -> Self
    where
        F: Fn(&FunctionMetadata) -> bool,
    {
        let mut filtered = Self::new();
        for entry in self.entries.values() {
            if predicate(entry.metadata()) {
                let _ =
                    filtered.register_arc(entry.metadata().clone(), Arc::clone(&entry.function));
            }
        }
        filtered
    }

    /// Returns all canonical names and aliases sorted deterministically.
    #[must_use]
    pub fn function_names(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for (canonical, entry) in &self.entries {
            names.insert(canonical.clone());
            for alias in &entry.metadata.aliases {
                names.insert(alias.clone());
            }
        }
        names.into_iter().collect()
    }

    /// Returns registered canonical names and aliases for binder options.
    ///
    /// The binder baseline already recognizes pilot built-ins; returning all
    /// registry names ensures host/custom/VBA functions bind without spurious
    /// unknown-function diagnostics regardless of their metadata origin.
    #[must_use]
    pub fn extra_function_names(&self) -> Vec<String> {
        self.function_names()
    }
}

impl Default for FunctionRegistry {
    /// Returns a registry pre-populated with the pilot built-in functions.
    fn default() -> Self {
        Self::with_builtins()
    }
}
