//! Calculation testkit: synthetic formula fixtures, deterministic environments,
//! value/array/error assertions, and spill/dynamic/iterative assertion helpers.
//!
//! The helpers here are built exclusively on the lower-level workspace crates
//! (`teburu-calc`, `teburu-core`, `teburu-runtime`). They never depend on the
//! `teburu` facade, so production crates can depend on `teburu-testkit` only
//! from `[dev-dependencies]` without creating dependency cycles.
//!
//! # Example
//!
//! ```
//! use teburu_testkit::calc::{FormulaFixture, assert_number};
//!
//! let fixture = FormulaFixture::new()
//!     .with_number("A1", 2.0)?
//!     .with_number("A2", 3.5)?;
//! let evaluation = fixture.evaluate_formula("=SUM(A1:A2)")?;
//! assert_number(&evaluation.value, 5.5, 1e-12);
//! # Ok::<(), teburu_testkit::calc::FormulaError>(())
//! ```

use std::collections::BTreeMap;
use std::fmt;

use teburu_calc::coerce::Locale;
use teburu_calc::{
    CalcEnvironment, CellKey, EngineOptions, EvalError, Evaluation, FunctionRegistry,
    IterativeReport, MockEnvironment, SpillInfo, SpillStatus, Value, WorkbookEvaluation,
    evaluate_formula, evaluate_workbook_with_options,
};
use teburu_core::address::{AddressError, CellAddr, RangeRef, SheetName, SheetNameError};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::sheet::{Cell, Formula, Sheet, SheetKind};
use teburu_core::value::{CellValue, ValueError};
use teburu_core::workbook::{CalcSettings, DefinedName, DefinedNameScope, Workbook, WorkbookError};

pub use teburu_calc::MockEnvironment as FakeCalcEnvironment;
pub use teburu_calc::coerce::{Locale as CalcLocale, LocaleId};
pub use teburu_runtime::MockHost as FakeHost;
pub use teburu_runtime::host::HostProviderDescriptor;
pub use teburu_runtime::request::{
    CapabilityKind, CapabilityRequest, CapabilityResult, InputRequest, InputResponse,
};
pub use teburu_runtime::value::InputValue;

/// Default worksheet name used by [`FormulaFixture`].
pub const DEFAULT_SHEET_NAME: &str = "Sheet1";

/// Error returned while constructing a [`FormulaFixture`] or evaluating it.
#[derive(Debug)]
pub enum FormulaError {
    /// A cell/range address failed to parse.
    Address(AddressError),
    /// A sheet name was invalid.
    SheetName(SheetNameError),
    /// A numeric cell value was non-finite or otherwise invalid.
    Value(ValueError),
    /// Workbook validation failed (for example a defined name or calc setting).
    Workbook(WorkbookError),
    /// Calculation evaluation failed (for example fuel exhaustion).
    Eval(EvalError),
    /// A fixture helper was given an invalid argument.
    Invalid(String),
}

impl fmt::Display for FormulaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address(error) => write!(formatter, "invalid address: {error}"),
            Self::SheetName(error) => write!(formatter, "invalid sheet name: {error}"),
            Self::Value(error) => write!(formatter, "invalid cell value: {error}"),
            Self::Workbook(error) => write!(formatter, "invalid workbook: {error}"),
            Self::Eval(error) => write!(formatter, "evaluation failed: {error}"),
            Self::Invalid(message) => write!(formatter, "invalid fixture: {message}"),
        }
    }
}

impl std::error::Error for FormulaError {}

impl From<AddressError> for FormulaError {
    fn from(error: AddressError) -> Self {
        Self::Address(error)
    }
}

impl From<SheetNameError> for FormulaError {
    fn from(error: SheetNameError) -> Self {
        Self::SheetName(error)
    }
}

impl From<ValueError> for FormulaError {
    fn from(error: ValueError) -> Self {
        Self::Value(error)
    }
}

impl From<WorkbookError> for FormulaError {
    fn from(error: WorkbookError) -> Self {
        Self::Workbook(error)
    }
}

impl From<EvalError> for FormulaError {
    fn from(error: EvalError) -> Self {
        Self::Eval(error)
    }
}

/// Builder for a deterministic [`MockEnvironment`] used by calc tests.
///
/// The clock, RNG seed, locale, capability text map, and hidden/filtered row
/// hooks are all explicit: no ambient host clock, locale, or randomness leaks
/// into formula results.
#[derive(Debug, Clone)]
pub struct TestEnvironmentBuilder {
    environment: MockEnvironment,
}

impl Default for TestEnvironmentBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TestEnvironmentBuilder {
    /// Creates a builder with the deterministic default environment
    /// (2026-01-01 00:00:00, `en-US`, fixed seed, no capabilities).
    #[must_use]
    pub fn new() -> Self {
        Self {
            environment: MockEnvironment::default(),
        }
    }

    /// Sets the fake clock to the supplied civil date/time.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Invalid`] when the date or time components are
    /// out of range.
    pub fn with_clock(
        mut self,
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<Self, FormulaError> {
        let date = teburu_core::date::CivilDate::new(year, month, day)
            .map_err(|error| FormulaError::Invalid(format!("invalid date: {error}")))?;
        let time = teburu_core::date::CivilTime::from_hms(hour, minute, second)
            .map_err(|error| FormulaError::Invalid(format!("invalid time: {error}")))?;
        self.environment = self.environment.with_date(date).with_time(time);
        Ok(self)
    }

    /// Sets the deterministic RNG seed.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.environment = self.environment.with_seed(seed);
        self
    }

    /// Sets the injected numeric locale.
    #[must_use]
    pub fn with_locale(mut self, locale: Locale) -> Self {
        self.environment = self.environment.with_locale(locale);
        self
    }

    /// Adds a host capability/provider text value.
    #[must_use]
    pub fn with_capability(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment = self.environment.with_capability(name, value);
        self
    }

    /// Marks a 1-based worksheet row as manually hidden.
    #[must_use]
    pub fn with_hidden_row(mut self, sheet: impl Into<String>, row: u32) -> Self {
        self.environment = self.environment.with_hidden_row(sheet, row);
        self
    }

    /// Marks a 1-based worksheet row as hidden by an active filter.
    #[must_use]
    pub fn with_filtered_row(mut self, sheet: impl Into<String>, row: u32) -> Self {
        self.environment = self.environment.with_filtered_row(sheet, row);
        self
    }

    /// Builds the deterministic mock environment.
    #[must_use]
    pub fn build(self) -> MockEnvironment {
        self.environment
    }
}

/// Convenience constructor for the default deterministic calc environment.
#[must_use]
pub fn deterministic_calc_environment() -> MockEnvironment {
    MockEnvironment::default()
}

/// Convenience constructor for the default deterministic runtime host mock.
#[must_use]
pub fn deterministic_host() -> FakeHost {
    FakeHost::new()
}

#[derive(Debug, Clone)]
enum FixtureCell {
    Value(CellValue),
    Formula(String),
}

/// Deterministic synthetic formula workbook fixture.
///
/// The fixture owns a single worksheet (named [`DEFAULT_SHEET_NAME`] by
/// default) plus optional workbook-scoped defined names, calculation settings,
/// limits, and a deterministic [`MockEnvironment`]. Building and evaluating it
/// is pure and repeatable.
#[derive(Debug, Clone)]
pub struct FormulaFixture {
    sheet_name: String,
    cells: BTreeMap<CellAddr, FixtureCell>,
    names: Vec<(String, String)>,
    calc_settings: CalcSettings,
    environment: MockEnvironment,
    limits: Limits,
    options: EngineOptions,
}

impl Default for FormulaFixture {
    fn default() -> Self {
        Self::new()
    }
}

impl FormulaFixture {
    /// Creates an empty fixture with one worksheet named [`DEFAULT_SHEET_NAME`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            sheet_name: DEFAULT_SHEET_NAME.to_owned(),
            cells: BTreeMap::new(),
            names: Vec::new(),
            calc_settings: CalcSettings::default(),
            environment: MockEnvironment::default(),
            limits: Limits::default(),
            options: EngineOptions::default(),
        }
    }

    /// Returns the fixture worksheet name.
    #[must_use]
    pub fn sheet_name(&self) -> &str {
        &self.sheet_name
    }

    /// Sets the fixture worksheet name.
    ///
    /// The name is validated when the workbook is built.
    #[must_use]
    pub fn with_sheet_name(mut self, name: impl Into<String>) -> Self {
        self.sheet_name = name.into();
        self
    }

    /// Sets a cell value at an A1 address.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn set_value(&mut self, a1: &str, value: CellValue) -> Result<(), FormulaError> {
        let addr = CellAddr::parse_a1(a1)?;
        self.cells.insert(addr, FixtureCell::Value(value));
        Ok(())
    }

    /// Builder-style version of [`Self::set_value`].
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn with_value(mut self, a1: &str, value: CellValue) -> Result<Self, FormulaError> {
        self.set_value(a1, value)?;
        Ok(self)
    }

    /// Sets a finite numeric cell value.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid address or non-finite number.
    pub fn with_number(self, a1: &str, value: f64) -> Result<Self, FormulaError> {
        self.with_value(a1, CellValue::number(value)?)
    }

    /// Sets a text cell value.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn with_text(self, a1: &str, value: impl Into<String>) -> Result<Self, FormulaError> {
        self.with_value(a1, CellValue::text(value))
    }

    /// Sets a boolean cell value.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn with_bool(self, a1: &str, value: bool) -> Result<Self, FormulaError> {
        self.with_value(a1, CellValue::Bool(value))
    }

    /// Sets an Excel error cell value.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn with_error(
        self,
        a1: &str,
        error: teburu_core::value::ExcelError,
    ) -> Result<Self, FormulaError> {
        self.with_value(a1, CellValue::Error(error))
    }

    /// Sets a formula cell at an A1 address.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn set_formula(
        &mut self,
        a1: &str,
        formula: impl Into<String>,
    ) -> Result<(), FormulaError> {
        let addr = CellAddr::parse_a1(a1)?;
        self.cells
            .insert(addr, FixtureCell::Formula(formula.into()));
        Ok(())
    }

    /// Builder-style version of [`Self::set_formula`].
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid address.
    pub fn with_formula(
        mut self,
        a1: &str,
        formula: impl Into<String>,
    ) -> Result<Self, FormulaError> {
        self.set_formula(a1, formula)?;
        Ok(self)
    }

    /// Adds a workbook-scoped defined name.
    #[must_use]
    pub fn with_defined_name(
        mut self,
        name: impl Into<String>,
        refers_to: impl Into<String>,
    ) -> Self {
        self.names.push((name.into(), refers_to.into()));
        self
    }

    /// Replaces the workbook calculation settings (including iterative calc).
    #[must_use]
    pub fn with_calc_settings(mut self, settings: CalcSettings) -> Self {
        self.calc_settings = settings;
        self
    }

    /// Enables iterative calculation with the supplied iteration count and
    /// maximum change threshold.
    #[must_use]
    pub fn with_iterative(mut self, max_iterations: u32, max_change: f64) -> Self {
        self.calc_settings = self
            .calc_settings
            .with_iterate(true)
            .with_iterate_count(max_iterations)
            .with_iterate_delta(max_change);
        self
    }

    /// Replaces the injected deterministic calc environment.
    #[must_use]
    pub fn with_environment(mut self, environment: MockEnvironment) -> Self {
        self.environment = environment;
        self
    }

    /// Sets the deterministic RNG seed on the embedded environment.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.environment = self.environment.with_seed(seed);
        self
    }

    /// Sets the injected locale on the embedded environment.
    #[must_use]
    pub fn with_locale(mut self, locale: Locale) -> Self {
        self.environment = self.environment.with_locale(locale);
        self
    }

    /// Adds a capability text value to the embedded environment.
    #[must_use]
    pub fn with_capability(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment = self.environment.with_capability(name, value);
        self
    }

    /// Replaces the shared resource limits used for evaluation.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Replaces engine options used for workbook evaluation.
    #[must_use]
    pub fn with_options(mut self, options: EngineOptions) -> Self {
        self.options = options;
        self
    }

    /// Builds the semantic workbook represented by this fixture.
    ///
    /// # Errors
    ///
    /// Returns a typed error for an invalid sheet name, defined name, calc
    /// setting, or workbook invariant.
    pub fn build_workbook(&self) -> Result<Workbook, FormulaError> {
        let workbook_id = WorkbookId::derive(&[b"teburu-testkit-formula-fixture"]);
        let sheet_id = SheetId::derive_for_workbook(&workbook_id, &self.sheet_name);
        let sheet_name = SheetName::new(self.sheet_name.clone())?;
        let mut sheet = Sheet::new(sheet_id.clone(), sheet_name, SheetKind::Worksheet);
        for (addr, cell) in &self.cells {
            let cell = match cell {
                FixtureCell::Value(value) => Cell::from_value(value.clone()),
                FixtureCell::Formula(text) => Cell::from_formula(Formula::normal(text.clone())),
            };
            sheet.data_mut().insert(*addr, cell);
        }
        let mut workbook =
            Workbook::new(workbook_id).with_calc_settings(self.calc_settings.clone());
        workbook.add_sheet(sheet)?;
        for (name, refers_to) in &self.names {
            let defined =
                DefinedName::new(name.clone(), DefinedNameScope::Workbook, refers_to.clone())?;
            workbook.add_defined_name(defined)?;
        }
        Ok(workbook)
    }

    /// Binds and evaluates a single raw formula against the fixture workbook.
    ///
    /// The embedded environment state (RNG seed, clock, capabilities) is cloned
    /// per call so repeated evaluations are deterministic.
    ///
    /// # Errors
    ///
    /// Returns a typed error if the fixture cannot be built or evaluation hits
    /// a resource limit.
    pub fn evaluate_formula(&self, formula: &str) -> Result<Evaluation, FormulaError> {
        let workbook = self.build_workbook()?;
        let sheet_id = workbook
            .sheet_by_name(&self.sheet_name)
            .ok_or_else(|| FormulaError::Invalid("fixture sheet missing".to_owned()))?
            .id()
            .clone();
        let registry = FunctionRegistry::with_builtins();
        let mut environment = self.environment.clone();
        let limits = self.limits.clone();
        evaluate_formula(
            &workbook,
            &registry,
            &mut environment,
            &limits,
            &sheet_id,
            formula,
        )
        .map_err(FormulaError::from)
    }

    /// Evaluates every formula in the fixture workbook.
    ///
    /// # Errors
    ///
    /// Returns a typed error if the fixture cannot be built or evaluation hits
    /// a resource limit.
    pub fn evaluate(&self) -> Result<FormulaOutcome, FormulaError> {
        let workbook = self.build_workbook()?;
        let registry = FunctionRegistry::with_builtins();
        let mut environment = self.environment.clone();
        let limits = self.limits.clone();
        let overlays = BTreeMap::new();
        let evaluation = evaluate_workbook_with_options(
            &workbook,
            &registry,
            &mut environment,
            &limits,
            &overlays,
            &self.options,
        )?;
        Ok(FormulaOutcome {
            workbook,
            evaluation,
        })
    }
}

/// Result of evaluating a [`FormulaFixture`] workbook, retaining both the
/// semantic workbook and the calculation snapshot for assertion helpers.
#[derive(Debug, Clone)]
pub struct FormulaOutcome {
    /// Evaluated workbook.
    pub workbook: Workbook,
    /// Calculation values, spills, diagnostics, traces, and dynamic edges.
    pub evaluation: WorkbookEvaluation,
}

impl FormulaOutcome {
    /// Resolves a worksheet id by case-sensitive canonical name.
    #[must_use]
    pub fn sheet_id(&self, sheet_name: &str) -> Option<SheetId> {
        self.workbook
            .sheet_by_name(sheet_name)
            .map(|sheet| sheet.id().clone())
    }

    /// Returns the computed value for a formula cell or spill child.
    #[must_use]
    pub fn value(&self, sheet_name: &str, a1: &str) -> Option<&Value> {
        let sheet_id = self.sheet_id(sheet_name)?;
        let addr = CellAddr::parse_a1(a1).ok()?;
        self.evaluation.cell_value(&sheet_id, addr)
    }

    /// Returns the parsed error if a cell address is invalid.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError::Address`] for an invalid A1 address.
    pub fn value_or_err(&self, sheet_name: &str, a1: &str) -> Result<&Value, FormulaError> {
        let sheet_id = self
            .sheet_id(sheet_name)
            .ok_or_else(|| FormulaError::Invalid(format!("unknown sheet {sheet_name:?}")))?;
        let addr = CellAddr::parse_a1(a1)?;
        self.evaluation.cell_value(&sheet_id, addr).ok_or_else(|| {
            FormulaError::Invalid(format!("cell {sheet_name}!{a1} was not evaluated"))
        })
    }
}

/// Asserts that `actual` is a number within `tolerance` of `expected`.
///
/// # Panics
///
/// Panics with a descriptive message when the assertion fails.
#[track_caller]
pub fn assert_number(actual: &Value, expected: f64, tolerance: f64) {
    match actual {
        Value::Number(value) if (value - expected).abs() <= tolerance => {}
        Value::Number(value) => panic!(
            "expected number {expected} +/- {tolerance}, got {value} (delta {})",
            (value - expected).abs()
        ),
        other => panic!("expected number {expected} +/- {tolerance}, got {other:?}"),
    }
}

/// Asserts exact structural equality of two calculation values.
///
/// # Panics
///
/// Panics with a descriptive message when the values differ.
#[track_caller]
pub fn assert_value_eq(actual: &Value, expected: &Value) {
    assert_eq!(actual, expected, "calculation value mismatch");
}

/// Asserts that `actual` is the exact text `expected`.
///
/// # Panics
///
/// Panics with a descriptive message when the assertion fails.
#[track_caller]
pub fn assert_text(actual: &Value, expected: &str) {
    match actual {
        Value::Text(text) if text == expected => {}
        Value::Text(text) => panic!("expected text {expected:?}, got {text:?}"),
        other => panic!("expected text {expected:?}, got {other:?}"),
    }
}

/// Asserts that `actual` is the exact boolean `expected`.
///
/// # Panics
///
/// Panics with a descriptive message when the assertion fails.
#[track_caller]
pub fn assert_bool(actual: &Value, expected: bool) {
    match actual {
        Value::Bool(value) if *value == expected => {}
        other => panic!("expected bool {expected}, got {other:?}"),
    }
}

/// Asserts that `actual` is exactly [`Value::Empty`].
///
/// # Panics
///
/// Panics with a descriptive message when the assertion fails.
#[track_caller]
pub fn assert_empty(actual: &Value) {
    match actual {
        Value::Empty => {}
        other => panic!("expected empty value, got {other:?}"),
    }
}

/// Asserts that `actual` is the expected Excel error value.
///
/// # Panics
///
/// Panics with a descriptive message when the assertion fails.
#[track_caller]
pub fn assert_error(actual: &Value, expected: teburu_core::value::ExcelError) {
    match actual {
        Value::Error(error) if *error == expected => {}
        other => panic!("expected error {}, got {other:?}", expected.as_str()),
    }
}

/// Returns the shared array values and shape, panicking when `actual` is not
/// an array of the expected shape.
///
/// # Panics
///
/// Panics with a descriptive message when the value is not an array or has a
/// different shape.
#[track_caller]
pub fn assert_array_shape(actual: &Value, rows: usize, cols: usize) -> &[Value] {
    match actual {
        Value::Array(array) if array.rows() == rows && array.cols() == cols => array.values(),
        Value::Array(array) => panic!(
            "expected array shape {rows}x{cols}, got {}x{}",
            array.rows(),
            array.cols()
        ),
        other => panic!("expected array {rows}x{cols}, got {other:?}"),
    }
}

/// Asserts that an array value has the expected shape and every numeric element
/// is within `tolerance` of the corresponding expected value.
///
/// Non-numeric expected entries are compared structurally.
///
/// # Panics
///
/// Panics with a descriptive message when shape or values differ.
#[track_caller]
pub fn assert_array(actual: &Value, expected: &[&[Value]], tolerance: f64) {
    let rows = expected.len();
    let cols = expected.first().map_or(0, |row| row.len());
    let values = assert_array_shape(actual, rows, cols);
    let mut index = 0;
    for &expected_row in expected {
        assert_eq!(
            expected_row.len(),
            cols,
            "ragged expected array in assertion fixture"
        );
        for expected_value in expected_row {
            let actual_value = &values[index];
            index += 1;
            match (actual_value, expected_value) {
                (Value::Number(a), Value::Number(e)) if (a - e).abs() <= tolerance => {}
                (Value::Number(a), Value::Number(e)) => {
                    panic!("array element {index}: expected {e} +/- {tolerance}, got {a}")
                }
                (a, e) => assert_value_eq(a, e),
            }
        }
    }
}

/// Asserts that a dynamic-array anchor spilled to the expected dimensions.
///
/// # Panics
///
/// Panics when the sheet/anchor is missing, the spill is not successful, or the
/// dimensions differ.
#[track_caller]
pub fn assert_spilled(
    outcome: &FormulaOutcome,
    sheet_name: &str,
    anchor_a1: &str,
    rows: u32,
    cols: u32,
) {
    let (sheet_id, anchor) = resolve_cell(outcome, sheet_name, anchor_a1);
    let info = outcome
        .evaluation
        .spill_info(&sheet_id, anchor)
        .unwrap_or_else(|| panic!("no spill record for {sheet_name}!{anchor_a1}"));
    assert_eq!(
        info.status,
        SpillStatus::Spilled,
        "expected spilled status for {sheet_name}!{anchor_a1}, got {:?}",
        info.status
    );
    assert_eq!(
        (info.rows, info.cols),
        (rows, cols),
        "unexpected spill shape for {sheet_name}!{anchor_a1}"
    );
}

/// Asserts that a dynamic-array anchor was obstructed by the given cell.
///
/// # Panics
///
/// Panics when the spill record is missing, not obstructed, or the obstructing
/// cell differs.
#[track_caller]
pub fn assert_spill_obstructed(
    outcome: &FormulaOutcome,
    sheet_name: &str,
    anchor_a1: &str,
    obstructed_by_a1: Option<&str>,
) {
    let (sheet_id, anchor) = resolve_cell(outcome, sheet_name, anchor_a1);
    let info = outcome
        .evaluation
        .spill_info(&sheet_id, anchor)
        .unwrap_or_else(|| panic!("no spill record for {sheet_name}!{anchor_a1}"));
    assert_eq!(
        info.status,
        SpillStatus::Obstructed,
        "expected obstructed spill for {sheet_name}!{anchor_a1}"
    );
    if let Some(expected) = obstructed_by_a1 {
        let expected_addr = CellAddr::parse_a1(expected)
            .unwrap_or_else(|error| panic!("invalid cell {expected}: {error}"));
        assert_eq!(
            info.obstructed_by,
            Some(expected_addr),
            "unexpected obstructing cell for {sheet_name}!{anchor_a1}"
        );
    }
}

/// Returns the spill info for an anchor cell, panicking if absent.
///
/// # Panics
///
/// Panics when the sheet or spill record is missing.
#[track_caller]
pub fn spill_info<'a>(
    outcome: &'a FormulaOutcome,
    sheet_name: &str,
    anchor_a1: &str,
) -> &'a SpillInfo {
    let (sheet_id, anchor) = resolve_cell(outcome, sheet_name, anchor_a1);
    outcome
        .evaluation
        .spill_info(&sheet_id, anchor)
        .unwrap_or_else(|| panic!("no spill record for {sheet_name}!{anchor_a1}"))
}

/// Asserts that the outcome contains a resolved dynamic edge for `dependent`
/// pointing at the expected function and target range.
///
/// # Panics
///
/// Panics when the cell/range cannot be resolved or no matching edge exists.
#[track_caller]
pub fn assert_dynamic_edge(
    outcome: &FormulaOutcome,
    dependent_sheet: &str,
    dependent_a1: &str,
    function: &str,
    target_sheet: &str,
    target_range_a1: &str,
) {
    let (dependent_sheet_id, dependent_addr) = resolve_cell(outcome, dependent_sheet, dependent_a1);
    let target_range = RangeRef::parse_a1(target_range_a1)
        .unwrap_or_else(|error| panic!("invalid range {target_range_a1}: {error}"));
    let matches = outcome.evaluation.dynamic_edges.iter().any(|edge| {
        edge.dependent == (dependent_sheet_id.clone(), dependent_addr)
            && edge.function.eq_ignore_ascii_case(function)
            && edge.sheet_name == target_sheet
            && edge.bounds == target_range
    });
    assert!(
        matches,
        "missing dynamic edge {dependent_sheet}!{dependent_a1} --{function}--> {target_sheet}!{target_range_a1}; edges: {:?}",
        outcome.evaluation.dynamic_edges
    );
}

/// Finds the iterative-calculation report containing the given cell.
///
/// # Panics
///
/// Panics when the sheet/cell cannot be resolved or no iterative report covers
/// the cell.
#[track_caller]
pub fn iterative_report<'a>(
    outcome: &'a FormulaOutcome,
    sheet_name: &str,
    cell_a1: &str,
) -> &'a IterativeReport {
    let key = resolve_cell(outcome, sheet_name, cell_a1);
    outcome
        .evaluation
        .iterative
        .iter()
        .find(|report| report.members.contains(&key))
        .unwrap_or_else(|| {
            panic!(
                "no iterative report for {sheet_name}!{cell_a1}; reports: {:?}",
                outcome.evaluation.iterative
            )
        })
}

/// Asserts that an iterative calculation SCC covering `cell_a1` converged (or
/// did not) and optionally matches oscillation/iteration expectations.
///
/// # Panics
///
/// Panics when no matching iterative report exists or the expectations fail.
#[track_caller]
pub fn assert_iterative(
    outcome: &FormulaOutcome,
    sheet_name: &str,
    cell_a1: &str,
    converged: bool,
) {
    let report = iterative_report(outcome, sheet_name, cell_a1);
    assert_eq!(
        report.converged, converged,
        "unexpected iterative convergence for {sheet_name}!{cell_a1}: {report:?}"
    );
}

/// Asserts that no evaluation diagnostics were produced.
///
/// # Panics
///
/// Panics listing the unexpected diagnostic codes.
#[track_caller]
pub fn assert_no_diagnostics(outcome: &FormulaOutcome) {
    assert!(
        outcome.evaluation.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        outcome
            .evaluation
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect::<Vec<_>>()
    );
}

/// Asserts that a trace entry exists for a cell.
///
/// # Panics
///
/// Panics when the sheet/cell cannot be resolved or no trace entry was recorded.
#[track_caller]
pub fn assert_trace_present(outcome: &FormulaOutcome, sheet_name: &str, cell_a1: &str) {
    let key = resolve_cell(outcome, sheet_name, cell_a1);
    assert!(
        outcome.evaluation.trace.cell(&key).is_some(),
        "missing trace entry for {sheet_name}!{cell_a1}"
    );
}

fn resolve_cell(outcome: &FormulaOutcome, sheet_name: &str, cell_a1: &str) -> CellKey {
    let sheet_id = outcome
        .sheet_id(sheet_name)
        .unwrap_or_else(|| panic!("unknown sheet {sheet_name:?}"));
    let addr = CellAddr::parse_a1(cell_a1)
        .unwrap_or_else(|error| panic!("invalid cell {cell_a1:?}: {error}"));
    (sheet_id, addr)
}

/// Evaluates `formula` against `fixture` and asserts the numeric result.
///
/// # Panics
///
/// Panics if fixture construction/evaluation fails or the result is not a
/// number within `tolerance` of `expected`.
#[macro_export]
macro_rules! assert_formula_number {
    ($fixture:expr, $formula:expr, $expected:expr) => {
        $crate::assert_formula_number!($fixture, $formula, $expected, 1e-9)
    };
    ($fixture:expr, $formula:expr, $expected:expr, $tolerance:expr) => {{
        let fixture = &$fixture;
        let evaluation = fixture
            .evaluate_formula($formula)
            .expect("formula fixture evaluation failed");
        $crate::calc::assert_number(&evaluation.value, $expected, $tolerance);
    }};
}

/// Evaluates `formula` against `fixture` and asserts the exact text result.
///
/// # Panics
///
/// Panics if evaluation fails or the result is not the expected text.
#[macro_export]
macro_rules! assert_formula_text {
    ($fixture:expr, $formula:expr, $expected:expr) => {{
        let fixture = &$fixture;
        let evaluation = fixture
            .evaluate_formula($formula)
            .expect("formula fixture evaluation failed");
        $crate::calc::assert_text(&evaluation.value, $expected);
    }};
}

/// Evaluates `formula` against `fixture` and asserts the exact boolean result.
///
/// # Panics
///
/// Panics if evaluation fails or the result is not the expected boolean.
#[macro_export]
macro_rules! assert_formula_bool {
    ($fixture:expr, $formula:expr, $expected:expr) => {{
        let fixture = &$fixture;
        let evaluation = fixture
            .evaluate_formula($formula)
            .expect("formula fixture evaluation failed");
        $crate::calc::assert_bool(&evaluation.value, $expected);
    }};
}

/// Evaluates `formula` against `fixture` and asserts the exact Excel error.
///
/// # Panics
///
/// Panics if evaluation fails or the result is not the expected error.
#[macro_export]
macro_rules! assert_formula_error {
    ($fixture:expr, $formula:expr, $expected:expr) => {{
        let fixture = &$fixture;
        let evaluation = fixture
            .evaluate_formula($formula)
            .expect("formula fixture evaluation failed");
        $crate::calc::assert_error(&evaluation.value, $expected);
    }};
}

/// Utility to format a [`Locale`] using its canonical tag (test diagnostics).
#[must_use]
pub fn locale_tag(locale: &Locale) -> &'static str {
    locale.id().tag()
}

#[allow(dead_code)]
fn _assert_env_trait_object_safe(_: &mut dyn CalcEnvironment) {}
