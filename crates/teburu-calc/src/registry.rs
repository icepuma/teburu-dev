//! Metadata-driven worksheet-function ABI and registry.
//!
//! Functions registered here carry explicit [`FunctionMetadata`] describing
//! canonical name, aliases, arity (including optional/omitted arguments),
//! category, volatility, argument evaluation mode, array behavior, capability
//! requirements, prefixes, and version metadata. Built-in pilot functions are
//! registered by `teburu_functions::builtin_registry`; host/custom/VBA functions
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

mod metadata;

pub use metadata::{ArgMode, ArrayBehavior, FunctionCategory, FunctionMetadata, Volatility};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use teburu_core::address::CellAddr;
use teburu_core::date::DateSystem;
use teburu_core::ids::SheetId;
use teburu_core::value::ExcelError;
use teburu_core::workbook::Workbook;

use crate::coerce::Locale;
use crate::env::CalcEnvironment;
use crate::error::{EvalError, FunctionResult};
use crate::functions::{FunctionOrigin, canonical_function_name};
use crate::ir::BoundExpr;
use crate::value::{Array, Reference, Value};

/// Aggregate operation supported by [`FunctionContext::eval_criteria_aggregate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CriteriaAggregateOp {
    /// Count matching cells (`COUNTIF`/`COUNTIFS`).
    Count,
    /// Sum numeric target cells where criteria match (`SUMIF`/`SUMIFS`).
    Sum,
    /// Average numeric target cells where criteria match (`AVERAGEIF`/`AVERAGEIFS`).
    Average,
    /// Minimum numeric target cell where criteria match (`MINIFS`).
    Min,
    /// Maximum numeric target cell where criteria match (`MAXIFS`).
    Max,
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

    /// Returns whether the result of this call is an operand of a reference
    /// operator, as in `A1:INDEX(B1:B9,3)`. `INDEX` then returns a reference
    /// instead of a value. Read this before evaluating other arguments.
    ///
    /// The default implementation returns `false`.
    fn wants_reference(&self) -> bool {
        false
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

    /// Returns the exact-match sum across `sum_area` where `criteria_area` equals
    /// `key` using a bounded index. Returns `None` to fall back to a scan.
    fn indexed_sum_if(
        &mut self,
        _criteria_area: &crate::value::Area,
        _sum_area: &crate::value::Area,
        _key: &Value,
    ) -> Option<f64> {
        None
    }

    /// Evaluates a conditional aggregate (`COUNTIF`/`COUNTIFS`/`SUMIF`/`SUMIFS`/
    /// `AVERAGEIF`/`AVERAGEIFS`/`MINIFS`/`MAXIFS`) over equally shaped single-area
    /// references using bounded repeat-query indexing or direct cell streaming.
    ///
    /// Returns `Ok(None)` when the caller should use ordinary evaluation.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when fuel or resource limits are exhausted.
    fn eval_criteria_aggregate(
        &mut self,
        _op: CriteriaAggregateOp,
        _target: Option<&crate::value::Area>,
        _pairs: &[(&crate::value::Area, &crate::criteria::Criteria)],
        _omitted_blanks: u64,
    ) -> Result<Option<Value>, EvalError> {
        Ok(None)
    }

    /// Sum pairwise products of two dense numeric ranges in row-major order.
    /// Return None when the caller must use ordinary array evaluation.
    fn stored_dot_product(&mut self, _left: &Reference, _right: &Reference) -> Option<f64> {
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

    pub(crate) fn function_ref(&self) -> &dyn Function {
        &*self.function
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
    #[expect(
        clippy::new_without_default,
        reason = "Callers must explicitly select an empty or built-in registry"
    )]
    #[must_use]
    pub fn new() -> Self {
        Self {
            builtin_only: false,
            entries: BTreeMap::new(),
            aliases: BTreeMap::new(),
        }
    }

    /// Installs a trusted built-in table with calculation optimizations enabled.
    ///
    /// Only use this for deterministic built-ins with standard lookup semantics.
    /// Register host functions afterwards to disable built-in optimizations.
    ///
    /// # Errors
    ///
    /// Returns any error from the registration function.
    pub fn from_builtins(
        register: fn(&mut Self) -> Result<(), RegistryError>,
    ) -> Result<Self, RegistryError> {
        let mut registry = Self::new();
        register(&mut registry)?;
        registry.builtin_only = true;
        Ok(registry)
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
