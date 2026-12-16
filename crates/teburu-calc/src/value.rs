//! Runtime values, bounded arrays, references, and lambda closures.
//!
//! [`Value`] is the calculation-engine value model. It extends the scalar
//! [`teburu_core::value::CellValue`] model with runtime-only forms:
//!
//! | Variant | Meaning |
//! |---|---|
//! | [`Value::Empty`] | Blank cell/empty value (distinct from `Text("")`) |
//! | [`Value::Number`] | Finite IEEE-754 `f64` (`NaN`/infinities are forbidden by constructors) |
//! | [`Value::Text`] | Excel text value (empty string is distinct from `Empty`) |
//! | [`Value::Bool`] | `TRUE`/`FALSE` |
//! | [`Value::Error`] | Excel error value as data |
//! | [`Value::Array`] | Bounded 2D array of values |
//! | [`Value::Missing`] | Omitted/missing argument placeholder |
//! | [`Value::Reference`] | One or more worksheet areas (including 3D spans and unions) |
//! | [`Value::Lambda`] | `LAMBDA` closure with captured lexical locals |
//!
//! # Equality
//!
//! `PartialEq` is structural and distinguishes empty from empty text:
//!
//! - numbers compare with IEEE-754 `==` (`-0.0 == 0.0`, and a directly
//!   constructed non-finite `Value::Number` compares unequal to itself, while
//!   the public constructors reject non-finite values);
//! - text compares case-sensitively; Excel case-insensitive formula comparison
//!   lives in [`crate::operators`];
//! - arrays compare dimensions and elements; references compare areas;
//! - lambdas compare their parameters, body, sheet context, and captured
//!   locals structurally.
//!
//! # Limits
//!
//! Array constructors validate shape and dimensions. The evaluator uses
//! [`Array::new_bounded`] with `Limits::max_array_cells` from
//! [`teburu_core::limits::Limits`] so no runtime array can exceed the configured
//! budget; violating the limit returns a typed [`crate::error::EvalError`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use teburu_core::address::{CellAddr, CellRef, ColumnRef, RangeRef, RowRef};
use teburu_core::ids::SheetId;
use teburu_core::value::{CellValue, ExcelError};
use teburu_formula::ErrorLiteral;

use crate::ir::{BoundExpr, FormulaContext, LambdaParam, LocalId};

/// Error constructing an [`Array`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArrayError {
    /// An array must have at least one row and one column.
    Empty,
    /// The element count does not match `rows * cols`, or a row had a
    /// different width than the first row.
    ShapeMismatch {
        /// Expected element count.
        expected: usize,
        /// Actual element count.
        actual: usize,
    },
    /// The array exceeds the configured maximum cell budget.
    LimitExceeded {
        /// Requested number of cells.
        cells: u64,
        /// Configured maximum number of cells.
        limit: u64,
    },
}

impl fmt::Display for ArrayError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("array must have at least one cell"),
            Self::ShapeMismatch { expected, actual } => write!(
                formatter,
                "array shape mismatch: expected {expected} values, got {actual}"
            ),
            Self::LimitExceeded { cells, limit } => {
                write!(formatter, "array of {cells} cells exceeds limit {limit}")
            }
        }
    }
}

impl std::error::Error for ArrayError {}

/// A bounded, row-major 2D array of runtime values.
///
/// The `rows * cols` product is always equal to `values.len()` for arrays
/// created through the public constructors. Dimensions are non-zero.
#[derive(Debug, Clone, PartialEq)]
pub struct Array {
    rows: usize,
    cols: usize,
    values: Arc<Vec<Value>>,
}

impl Array {
    /// Creates a 1x1 array containing `value` without fallible construction.
    #[must_use]
    pub fn single(value: Value) -> Self {
        Self {
            rows: 1,
            cols: 1,
            values: Arc::new(vec![value]),
        }
    }

    /// Creates an array from row-major values without applying a size limit.
    ///
    /// # Errors
    ///
    /// Returns [`ArrayError::Empty`] when either dimension is zero and
    /// [`ArrayError::ShapeMismatch`] when `values.len() != rows * cols`.
    pub fn new(rows: usize, cols: usize, values: Vec<Value>) -> Result<Self, ArrayError> {
        if rows == 0 || cols == 0 {
            return Err(ArrayError::Empty);
        }
        let expected = rows.checked_mul(cols).ok_or(ArrayError::ShapeMismatch {
            expected: usize::MAX,
            actual: values.len(),
        })?;
        if expected != values.len() {
            return Err(ArrayError::ShapeMismatch {
                expected,
                actual: values.len(),
            });
        }
        Ok(Self {
            rows,
            cols,
            values: Arc::new(values),
        })
    }

    /// Creates an array and rejects it when it exceeds `max_cells`.
    ///
    /// # Errors
    ///
    /// Returns [`ArrayError::LimitExceeded`] when `rows * cols` exceeds
    /// `max_cells`, plus the shape errors of [`Array::new`].
    pub fn new_bounded(
        rows: usize,
        cols: usize,
        values: Vec<Value>,
        max_cells: u64,
    ) -> Result<Self, ArrayError> {
        if rows == 0 || cols == 0 {
            return Err(ArrayError::Empty);
        }
        let cells = u64::try_from(rows)
            .ok()
            .and_then(|rows| {
                u64::try_from(cols)
                    .ok()
                    .and_then(|cols| rows.checked_mul(cols))
            })
            .ok_or(ArrayError::LimitExceeded {
                cells: u64::MAX,
                limit: max_cells,
            })?;
        if cells > max_cells {
            return Err(ArrayError::LimitExceeded {
                cells,
                limit: max_cells,
            });
        }
        Self::new(rows, cols, values)
    }

    /// Creates a rectangular array from rows of values.
    ///
    /// # Errors
    ///
    /// Returns [`ArrayError::Empty`] for no rows or empty rows and
    /// [`ArrayError::ShapeMismatch`] for ragged rows.
    pub fn from_rows(rows: Vec<Vec<Value>>) -> Result<Self, ArrayError> {
        let Some(first) = rows.first() else {
            return Err(ArrayError::Empty);
        };
        let cols = first.len();
        if cols == 0 {
            return Err(ArrayError::Empty);
        }
        let row_count = rows.len();
        let mut values = Vec::with_capacity(row_count.saturating_mul(cols));
        for row in rows {
            if row.len() != cols {
                return Err(ArrayError::ShapeMismatch {
                    expected: cols,
                    actual: row.len(),
                });
            }
            values.extend(row);
        }
        Self::new(row_count, cols, values)
    }

    /// Returns the number of rows.
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Returns the number of columns.
    #[must_use]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Returns the total number of cells.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.rows * self.cols
    }

    /// Returns whether the array has zero cells (never true for valid arrays).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns all values in row-major order.
    #[must_use]
    pub fn values(&self) -> &[Value] {
        &self.values
    }

    /// Consumes the array and returns its row-major values.
    #[must_use]
    pub fn into_values(self) -> Vec<Value> {
        Arc::unwrap_or_clone(self.values)
    }

    /// Returns the value at zero-based `(row, col)`.
    #[must_use]
    pub fn get(&self, row: usize, col: usize) -> Option<&Value> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.values.get(row * self.cols + col)
    }

    /// Returns one row as a slice.
    #[must_use]
    pub fn row(&self, row: usize) -> Option<&[Value]> {
        if row >= self.rows {
            return None;
        }
        let start = row * self.cols;
        self.values.get(start..start + self.cols)
    }

    /// Iterates values in row-major order.
    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.values.iter()
    }
}

/// A single rectangular worksheet area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    /// Owning sheet identifier.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Range geometry (absolute `$` flags are preserved from binding but
    /// ignored geometrically).
    pub bounds: RangeRef,
}

impl Area {
    /// Creates a worksheet area.
    #[must_use]
    pub fn new(sheet_id: SheetId, sheet_name: impl Into<String>, bounds: RangeRef) -> Self {
        Self {
            sheet_id,
            sheet_name: sheet_name.into(),
            bounds,
        }
    }

    /// Returns whether this area covers exactly one cell.
    #[must_use]
    pub fn is_single_cell(&self) -> bool {
        matches!(
            self.bounds,
            RangeRef::Cells { start, end } if start.addr() == end.addr()
        )
    }

    /// Returns the top-left cell of this area.
    #[must_use]
    pub fn top_left(&self) -> CellAddr {
        self.bounds.top_left()
    }

    /// Returns the bottom-right cell of this area.
    #[must_use]
    pub fn bottom_right(&self) -> CellAddr {
        self.bounds.bottom_right()
    }

    /// Returns the number of cells in this area.
    #[must_use]
    pub fn cell_count(&self) -> u64 {
        self.bounds.cell_count()
    }
}

/// A runtime reference made of one or more worksheet areas.
///
/// A normal cell/range/3D reference has one area per sheet; a union reference
/// has multiple areas. No cells are copied until a value context dereferences
/// the reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// Referenced areas in deterministic order.
    areas: Vec<Area>,
}

impl Reference {
    /// Creates a reference from a single area.
    #[must_use]
    pub fn single(sheet_id: SheetId, sheet_name: impl Into<String>, bounds: RangeRef) -> Self {
        Self {
            areas: vec![Area::new(sheet_id, sheet_name, bounds)],
        }
    }

    /// Creates a reference from one or more areas.
    #[must_use]
    pub fn from_areas(areas: Vec<Area>) -> Self {
        Self { areas }
    }

    /// Returns the areas in order.
    #[must_use]
    pub fn areas(&self) -> &[Area] {
        &self.areas
    }

    /// Returns the first area, if any.
    #[must_use]
    pub fn first_area(&self) -> Option<&Area> {
        self.areas.first()
    }

    /// Returns whether the reference has no areas.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    /// Returns the area when the reference has exactly one area.
    #[must_use]
    pub fn single_area(&self) -> Option<&Area> {
        match self.areas.as_slice() {
            [area] => Some(area),
            _ => None,
        }
    }

    /// Returns the total number of cells across all areas (saturating).
    #[must_use]
    pub fn cell_count(&self) -> u64 {
        self.areas
            .iter()
            .fold(0u64, |total, area| total.saturating_add(area.cell_count()))
    }
}

/// A `LAMBDA` closure value: parameters, body, sheet context, and captured
/// lexical locals.
#[derive(Debug, Clone, PartialEq)]
pub struct LambdaClosure {
    /// Parameter locals in source order.
    pub params: Vec<LambdaParam>,
    /// Bound body expression.
    pub body: BoundExpr,
    /// Sheet context in which the lambda was created.
    pub sheet_id: SheetId,
    /// Sheet name matching [`Self::sheet_id`].
    pub sheet_name: String,
    /// Formula anchor active when the lambda was created.
    pub anchor: Option<CellAddr>,
    /// Formula context active when the lambda was created.
    pub context: FormulaContext,
    /// Captured lexical locals keyed by [`LocalId`].
    pub captured: BTreeMap<LocalId, Value>,
}

impl LambdaClosure {
    /// Creates a lambda closure.
    #[must_use]
    pub fn new(
        params: Vec<LambdaParam>,
        body: BoundExpr,
        sheet_id: SheetId,
        sheet_name: impl Into<String>,
        anchor: Option<CellAddr>,
        context: FormulaContext,
        captured: BTreeMap<LocalId, Value>,
    ) -> Self {
        Self {
            params,
            body,
            sheet_id,
            sheet_name: sheet_name.into(),
            anchor,
            context,
            captured,
        }
    }

    /// Returns the number of declared parameters.
    #[must_use]
    pub fn arity(&self) -> usize {
        self.params.len()
    }
}

/// Runtime calculation value.
///
/// See the [module documentation](self) for representation, equality, and
/// invariant details.
#[derive(Debug, Clone, Default)]
pub enum Value {
    /// Blank/empty value.
    #[default]
    Empty,
    /// Finite numeric value.
    Number(f64),
    /// Text value.
    Text(String),
    /// Boolean value.
    Bool(bool),
    /// Excel error value.
    Error(ExcelError),
    /// Bounded 2D array value.
    Array(Array),
    /// Omitted/missing argument marker.
    Missing,
    /// Worksheet reference (cell, range, 3D span, or union).
    Reference(Reference),
    /// Lambda closure value.
    Lambda(Arc<LambdaClosure>),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) | (Self::Missing, Self::Missing) => true,
            (Self::Number(left), Self::Number(right)) => left == right,
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Error(left), Self::Error(right)) => left == right,
            (Self::Array(left), Self::Array(right)) => left == right,
            (Self::Reference(left), Self::Reference(right)) => left == right,
            (Self::Lambda(left), Self::Lambda(right)) => left == right,
            _ => false,
        }
    }
}

impl Value {
    /// Returns the blank [`Value::Empty`] value.
    #[must_use]
    pub const fn empty() -> Self {
        Self::Empty
    }

    /// Creates a finite numeric value.
    ///
    /// # Errors
    ///
    /// Returns [`teburu_core::value::ValueError::NonFiniteNumber`] when `value`
    /// is `NaN` or infinite.
    pub fn number(value: f64) -> Result<Self, teburu_core::value::ValueError> {
        if value.is_finite() {
            Ok(Self::Number(value))
        } else {
            Err(teburu_core::value::ValueError::NonFiniteNumber)
        }
    }

    /// Creates a text value.
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }

    /// Creates a boolean value.
    #[must_use]
    pub const fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }

    /// Creates an Excel error value.
    #[must_use]
    pub const fn error(error: ExcelError) -> Self {
        Self::Error(error)
    }

    /// Returns the omitted/missing marker.
    #[must_use]
    pub const fn missing() -> Self {
        Self::Missing
    }

    /// Creates an array value.
    #[must_use]
    pub fn array(array: Array) -> Self {
        Self::Array(array)
    }

    /// Creates a reference value.
    #[must_use]
    pub fn reference(reference: Reference) -> Self {
        Self::Reference(reference)
    }

    /// Creates a lambda value from a closure.
    #[must_use]
    pub fn lambda(closure: LambdaClosure) -> Self {
        Self::Lambda(Arc::new(closure))
    }

    /// Returns whether this is [`Value::Empty`].
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Returns whether this is [`Value::Missing`].
    #[must_use]
    pub const fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }

    /// Returns whether this is an error value.
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Returns the numeric payload if this is a number.
    #[must_use]
    pub const fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the text payload if this is text.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the boolean payload if this is a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the error payload if this is an error.
    #[must_use]
    pub const fn as_error(&self) -> Option<ExcelError> {
        match self {
            Self::Error(error) => Some(*error),
            _ => None,
        }
    }

    /// Returns the array payload if this is an array.
    #[must_use]
    pub const fn as_array(&self) -> Option<&Array> {
        match self {
            Self::Array(array) => Some(array),
            _ => None,
        }
    }

    /// Returns the reference payload if this is a reference.
    #[must_use]
    pub const fn as_reference(&self) -> Option<&Reference> {
        match self {
            Self::Reference(reference) => Some(reference),
            _ => None,
        }
    }

    /// Returns the lambda closure if this is a lambda.
    #[must_use]
    pub fn as_lambda(&self) -> Option<&LambdaClosure> {
        match self {
            Self::Lambda(closure) => Some(closure.as_ref()),
            _ => None,
        }
    }

    /// Converts a scalar runtime value to a core [`CellValue`].
    ///
    /// `Empty`, `Number`, `Text`, `Bool`, and `Error` convert directly;
    /// `Missing` converts to [`CellValue::Empty`]; arrays, references, lambdas,
    /// and non-finite numbers return `None`.
    #[must_use]
    pub fn to_scalar_cell_value(&self) -> Option<CellValue> {
        match self {
            Self::Empty | Self::Missing => Some(CellValue::Empty),
            Self::Number(value) if value.is_finite() => Some(CellValue::Number(*value)),
            Self::Text(value) => Some(CellValue::Text(value.clone())),
            Self::Bool(value) => Some(CellValue::Bool(*value)),
            Self::Error(error) => Some(CellValue::Error(*error)),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => Ok(()),
            Self::Number(value) => write!(formatter, "{value}"),
            Self::Text(value) => formatter.write_str(value),
            Self::Bool(true) => formatter.write_str("TRUE"),
            Self::Bool(false) => formatter.write_str("FALSE"),
            Self::Error(error) => formatter.write_str(error.as_str()),
            Self::Array(array) => write!(formatter, "[{}x{} array]", array.rows(), array.cols()),
            Self::Missing => formatter.write_str("<missing>"),
            Self::Reference(reference) => write!(
                formatter,
                "[reference: {} area(s)]",
                reference.areas().len()
            ),
            Self::Lambda(closure) => write!(formatter, "LAMBDA/{}", closure.arity()),
        }
    }
}

impl From<CellValue> for Value {
    fn from(value: CellValue) -> Self {
        match value {
            CellValue::Empty => Self::Empty,
            CellValue::Number(number) => Self::Number(number),
            CellValue::Text(text) => Self::Text(text),
            CellValue::Bool(boolean) => Self::Bool(boolean),
            CellValue::Error(error) => Self::Error(error),
        }
    }
}

impl From<&CellValue> for Value {
    fn from(value: &CellValue) -> Self {
        value.clone().into()
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<ExcelError> for Value {
    fn from(error: ExcelError) -> Self {
        Self::Error(error)
    }
}

/// Maps a parsed formula error literal to the core [`ExcelError`] value.
///
/// `#EXTERNAL!` has no distinct core error variant yet and maps to
/// [`ExcelError::Ref`].
#[must_use]
pub fn excel_error_from_literal(literal: ErrorLiteral) -> ExcelError {
    match literal {
        ErrorLiteral::Div0 => ExcelError::Div0,
        ErrorLiteral::NA => ExcelError::Na,
        ErrorLiteral::Value => ExcelError::Value,
        ErrorLiteral::Ref | ErrorLiteral::External => ExcelError::Ref,
        ErrorLiteral::Name => ExcelError::Name,
        ErrorLiteral::Num => ExcelError::Num,
        ErrorLiteral::Null => ExcelError::Null,
        ErrorLiteral::Spill => ExcelError::Spill,
        ErrorLiteral::Calc => ExcelError::Calc,
        ErrorLiteral::Connect => ExcelError::Connect,
        ErrorLiteral::Blocked => ExcelError::Blocked,
        ErrorLiteral::Field => ExcelError::Field,
        ErrorLiteral::Unknown => ExcelError::Unknown,
        ErrorLiteral::Busy => ExcelError::Busy,
        ErrorLiteral::GettingData => ExcelError::GettingData,
        ErrorLiteral::Python => ExcelError::Python,
    }
}

/// Returns `range` with all `$` absolute flags cleared.
///
/// Geometry, ordering, and range kind are preserved; this matches dependency
/// identity normalization in [`crate::deps`].
#[must_use]
pub(crate) fn normalize_range(range: RangeRef) -> RangeRef {
    match range {
        RangeRef::Cells { start, end } => RangeRef::Cells {
            start: CellRef::new(start.addr()),
            end: CellRef::new(end.addr()),
        },
        RangeRef::WholeColumns { start, end } => RangeRef::WholeColumns {
            start: ColumnRef::with_absolute(start.col(), false).unwrap_or(start),
            end: ColumnRef::with_absolute(end.col(), false).unwrap_or(end),
        },
        RangeRef::WholeRows { start, end } => RangeRef::WholeRows {
            start: RowRef::with_absolute(start.row(), false).unwrap_or(start),
            end: RowRef::with_absolute(end.row(), false).unwrap_or(end),
        },
    }
}
