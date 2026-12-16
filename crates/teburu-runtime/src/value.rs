//! Typed boundary values and explicit host <-> Excel conversions.
//!
//! Host applications exchange [`InputValue`] and [`OutputValue`] values with
//! the runtime. Both enums carry explicit scalar kinds (number, integer,
//! boolean, text, date/date-time, empty, Excel error) plus rectangular
//! [`Matrix`] values. [`InputValue`] additionally represents structured form
//! submissions and file/blob handles so the input-request protocol can carry
//! every host-provided value; those forms are rejected by cell-target
//! conversion with a typed [`ConversionError`].
//!
//! Excel errors (`#DIV/0!`, `#NAME?`, ...) are preserved as
//! [`OutputValue::Error`] data and never conflated with [`ConversionError`] or
//! [`crate::RuntimeError`]. Dates are typed [`CivilDate`]/[`CivilTime`] values
//! converted through [`DateSystem`] using `teburu-core`'s date implementation
//! (including the 1900 fictional leap day and 1904 epoch rules).
//!
//! Conversion is strict: no implicit string-to-number coercion happens at the
//! boundary. Use `BindingType::Number` with `InputValue::Number` (or an integral
//! `Integer`), `BindingType::Date` with a date/serial, and `BindingType::Any`
//! when the host deliberately wants to forward an arbitrary cell scalar.
//!
//! All conversion functions re-validate constraint definitions and reject
//! non-finite numbers, ragged matrices, unsafe integers, and shape mismatches
//! with typed errors; no conversion path panics on host input.

mod constraints;
mod output;

use constraints::{check_fixed_shape_bounds, shape_description};
pub use constraints::{convert_input_to_cells, validate_input_value};
pub use output::{
    convert_cell_to_output_scalar, convert_output_value, raw_output_from_calc, raw_output_from_cell,
};

use std::collections::BTreeMap;
use std::fmt;

use teburu_calc::Value as CalcValue;
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::value::{CellValue, ExcelError};

use crate::binding::{BindingConstraints, BindingShape, BindingType};
use crate::errors::ConversionError;

/// Largest integer magnitude that an IEEE-754 double represents exactly.
pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_992;

/// A host-provided binary blob/file handle passed through the input protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobValue {
    /// Suggested file name or handle label.
    pub name: String,
    /// Optional media type (`text/plain`, `application/octet-stream`, ...).
    pub media_type: Option<String>,
    /// Raw blob bytes.
    pub data: Vec<u8>,
}

impl BlobValue {
    /// Creates a blob value.
    #[must_use]
    pub fn new(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            media_type: None,
            data: data.into(),
        }
    }

    /// Sets the media type.
    #[must_use]
    pub fn with_media_type(mut self, media_type: impl Into<String>) -> Self {
        self.media_type = Some(media_type.into());
        self
    }

    /// Returns the blob byte length.
    #[must_use]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns whether the blob is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
}

/// A dense, row-major, rectangular matrix of border values.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix<T> {
    rows: usize,
    cols: usize,
    values: Vec<T>,
}

impl<T> Matrix<T> {
    /// Creates a matrix from dimensions and row-major values.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError::EmptyMatrix`] when a dimension is zero and
    /// [`ConversionError::MatrixShape`] when `values.len() != rows * cols`.
    pub fn new(rows: usize, cols: usize, values: Vec<T>) -> Result<Self, ConversionError> {
        if rows == 0 || cols == 0 {
            return Err(ConversionError::EmptyMatrix);
        }
        let expected = rows.checked_mul(cols).ok_or(ConversionError::MatrixShape {
            rows,
            cols,
            values: values.len(),
        })?;
        if expected != values.len() {
            return Err(ConversionError::MatrixShape {
                rows,
                cols,
                values: values.len(),
            });
        }
        Ok(Self { rows, cols, values })
    }

    /// Creates a rectangular matrix from rows of equal length.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError::EmptyMatrix`] for no rows or empty rows and
    /// [`ConversionError::RaggedMatrix`] when rows have different lengths.
    pub fn from_rows(rows: Vec<Vec<T>>) -> Result<Self, ConversionError> {
        let Some(first) = rows.first() else {
            return Err(ConversionError::EmptyMatrix);
        };
        let cols = first.len();
        if cols == 0 {
            return Err(ConversionError::EmptyMatrix);
        }
        let row_count = rows.len();
        let mut values = Vec::with_capacity(row_count.saturating_mul(cols));
        for (index, row) in rows.into_iter().enumerate() {
            if row.len() != cols {
                return Err(ConversionError::RaggedMatrix {
                    row: index.saturating_add(1),
                    expected: cols,
                    actual: row.len(),
                });
            }
            values.extend(row);
        }
        Self::new(row_count, cols, values)
    }

    /// Creates a 1x1 matrix containing `value`.
    #[must_use]
    pub fn single(value: T) -> Self {
        Self {
            rows: 1,
            cols: 1,
            values: vec![value],
        }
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
        self.values.len()
    }

    /// Returns whether the matrix has no cells (never true for valid matrices).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Returns all values in row-major order.
    #[must_use]
    pub fn values(&self) -> &[T] {
        &self.values
    }

    /// Consumes the matrix and returns its row-major values.
    #[must_use]
    pub fn into_values(self) -> Vec<T> {
        self.values
    }

    /// Returns the value at zero-based `(row, col)`.
    #[must_use]
    pub fn get(&self, row: usize, col: usize) -> Option<&T> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.values.get(row * self.cols + col)
    }

    /// Iterates values in row-major order.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.values.iter()
    }
}

impl<T: Clone> Matrix<T> {
    /// Returns the matrix as cloned rows.
    #[must_use]
    pub fn to_rows(&self) -> Vec<Vec<T>> {
        (0..self.rows)
            .map(|row| self.values[row * self.cols..(row + 1) * self.cols].to_vec())
            .collect()
    }
}

/// Typed host input value accepted at the runtime boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum InputValue {
    /// Blank/empty value (clears a target cell).
    Empty,
    /// Finite numeric value.
    Number(f64),
    /// Signed integer value.
    Integer(i64),
    /// Boolean value.
    Bool(bool),
    /// UTF-8 text value.
    Text(String),
    /// Civil date (converted to a serial using the workbook date system).
    Date(CivilDate),
    /// Civil date and time of day (converted to a fractional serial).
    DateTime(CivilDate, CivilTime),
    /// Explicit Excel error literal.
    Error(ExcelError),
    /// Rectangular matrix of input values.
    Matrix(Matrix<InputValue>),
    /// Structured form response keyed by field name.
    Form(BTreeMap<String, InputValue>),
    /// File/blob handle.
    Blob(BlobValue),
}

impl InputValue {
    /// Creates an empty input value.
    #[must_use]
    pub const fn empty() -> Self {
        Self::Empty
    }

    /// Creates a finite numeric input value.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError::NonFiniteNumber`] for `NaN`/infinity.
    pub fn number(value: f64) -> Result<Self, ConversionError> {
        if value.is_finite() {
            Ok(Self::Number(value))
        } else {
            Err(ConversionError::NonFiniteNumber)
        }
    }

    /// Creates an integer input value.
    #[must_use]
    pub const fn integer(value: i64) -> Self {
        Self::Integer(value)
    }

    /// Creates a text input value.
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }

    /// Creates a boolean input value.
    #[must_use]
    pub const fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }

    /// Creates a date input value.
    #[must_use]
    pub const fn date(value: CivilDate) -> Self {
        Self::Date(value)
    }

    /// Creates a date-time input value.
    #[must_use]
    pub const fn date_time(date: CivilDate, time: CivilTime) -> Self {
        Self::DateTime(date, time)
    }

    /// Creates an explicit Excel error input value.
    #[must_use]
    pub const fn error(error: ExcelError) -> Self {
        Self::Error(error)
    }

    /// Creates a matrix input value from dimensions and row-major values.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError`] when the dimensions are empty or do not
    /// match the value count.
    pub fn matrix(rows: usize, cols: usize, values: Vec<Self>) -> Result<Self, ConversionError> {
        Matrix::new(rows, cols, values).map(Self::Matrix)
    }

    /// Creates a matrix input value from rows.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError`] for empty or ragged rows.
    pub fn matrix_from_rows(rows: Vec<Vec<Self>>) -> Result<Self, ConversionError> {
        Matrix::from_rows(rows).map(Self::Matrix)
    }

    /// Returns whether this value is [`InputValue::Empty`].
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Returns whether this value is [`InputValue::Error`].
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Returns the Excel error payload, if this is an error value.
    #[must_use]
    pub const fn as_error(&self) -> Option<ExcelError> {
        match self {
            Self::Error(error) => Some(*error),
            _ => None,
        }
    }

    /// Returns the numeric payload for `Number` or `Integer`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Integer(value) => Some(*value as f64),
            _ => None,
        }
    }

    /// Returns the text payload, if this is text.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the boolean payload, if this is a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns a stable lowercase kind name used in diagnostics/errors.
    #[must_use]
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Number(_) => "number",
            Self::Integer(_) => "integer",
            Self::Bool(_) => "bool",
            Self::Text(_) => "text",
            Self::Date(_) => "date",
            Self::DateTime(..) => "date_time",
            Self::Error(_) => "error",
            Self::Matrix(_) => "matrix",
            Self::Form(_) => "form",
            Self::Blob(_) => "blob",
        }
    }

    /// Returns whether this value is a scalar (non-matrix, non-form, non-blob).
    #[must_use]
    pub const fn is_scalar(&self) -> bool {
        !matches!(self, Self::Matrix(_) | Self::Form(_) | Self::Blob(_))
    }
}

impl From<i64> for InputValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<bool> for InputValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<String> for InputValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for InputValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<CivilDate> for InputValue {
    fn from(value: CivilDate) -> Self {
        Self::Date(value)
    }
}

impl TryFrom<f64> for InputValue {
    type Error = ConversionError;

    fn try_from(value: f64) -> Result<Self, ConversionError> {
        Self::number(value)
    }
}

/// Typed output value read from the workbook runtime.
///
/// Excel errors are preserved as [`OutputValue::Error`] data, separate from
/// API/conversion errors.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputValue {
    /// Blank/empty value.
    Empty,
    /// Finite numeric value.
    Number(f64),
    /// Signed integer value (converted from an integral numeric cell).
    Integer(i64),
    /// Boolean value.
    Bool(bool),
    /// UTF-8 text value.
    Text(String),
    /// Civil date decoded using the workbook date system.
    Date(CivilDate),
    /// Civil date and time decoded using the workbook date system.
    DateTime(CivilDate, CivilTime),
    /// Excel error value preserved as data.
    Error(ExcelError),
    /// Rectangular matrix of output values.
    Matrix(Matrix<OutputValue>),
}

impl OutputValue {
    /// Returns whether this value is [`OutputValue::Empty`].
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Returns whether this value is an Excel error value.
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Returns the Excel error payload, if this is an error value.
    #[must_use]
    pub const fn as_error(&self) -> Option<ExcelError> {
        match self {
            Self::Error(error) => Some(*error),
            _ => None,
        }
    }

    /// Returns the numeric payload for `Number` or `Integer`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Integer(value) => Some(*value as f64),
            _ => None,
        }
    }

    /// Returns the text payload, if this is text.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the boolean payload, if this is a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns a stable lowercase kind name used in diagnostics/errors.
    #[must_use]
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Number(_) => "number",
            Self::Integer(_) => "integer",
            Self::Bool(_) => "bool",
            Self::Text(_) => "text",
            Self::Date(_) => "date",
            Self::DateTime(..) => "date_time",
            Self::Error(_) => "error",
            Self::Matrix(_) => "matrix",
        }
    }

    /// Returns whether this value is scalar (not a matrix).
    #[must_use]
    pub const fn is_scalar(&self) -> bool {
        !matches!(self, Self::Matrix(_))
    }
}

impl fmt::Display for OutputValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => Ok(()),
            Self::Number(value) => write!(formatter, "{value}"),
            Self::Integer(value) => write!(formatter, "{value}"),
            Self::Bool(true) => formatter.write_str("TRUE"),
            Self::Bool(false) => formatter.write_str("FALSE"),
            Self::Text(value) => formatter.write_str(value),
            Self::Date(date) => write!(formatter, "{date}"),
            Self::DateTime(date, time) => write!(formatter, "{date} {time}"),
            Self::Error(error) => write!(formatter, "{error}"),
            Self::Matrix(matrix) => {
                write!(formatter, "[{}x{} matrix]", matrix.rows(), matrix.cols())
            }
        }
    }
}

/// Estimates the serialized/payload size of an input value in bytes, used for
/// deterministic `max_input_bytes` enforcement.
#[must_use]
pub fn input_value_size_bytes(value: &InputValue) -> u64 {
    let base: u64 = 8;
    let extra: u64 = match value {
        InputValue::Empty | InputValue::Bool(_) | InputValue::Integer(_) => 0,
        InputValue::Number(_) => 8,
        InputValue::Text(text) => u64::try_from(text.len()).unwrap_or(u64::MAX),
        InputValue::Date(_) => 4,
        InputValue::DateTime(..) => 12,
        InputValue::Error(_) => 2,
        InputValue::Matrix(matrix) => matrix.values().iter().fold(0u64, |total, element| {
            total.saturating_add(input_value_size_bytes(element))
        }),
        InputValue::Form(fields) => fields.iter().fold(0u64, |total, (name, field)| {
            total
                .saturating_add(u64::try_from(name.len()).unwrap_or(u64::MAX))
                .saturating_add(input_value_size_bytes(field))
        }),
        InputValue::Blob(blob) => u64::try_from(blob.data.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(blob.name.len()).unwrap_or(u64::MAX))
            .saturating_add(
                blob.media_type
                    .as_ref()
                    .map_or(0, |media| u64::try_from(media.len()).unwrap_or(u64::MAX)),
            ),
    };
    base.saturating_add(extra)
}

fn actual_input_kind(value: &InputValue) -> &'static str {
    value.kind_name()
}

fn check_numeric_constraints(
    constraints: &BindingConstraints,
    value: f64,
) -> Result<(), ConversionError> {
    if !value.is_finite() {
        return Err(ConversionError::NonFiniteNumber);
    }
    if let Some(min) = constraints.min
        && value < min
    {
        return Err(ConversionError::constraint(
            "min",
            format!("value {value} is below minimum {min}"),
        ));
    }
    if let Some(max) = constraints.max
        && value > max
    {
        return Err(ConversionError::constraint(
            "max",
            format!("value {value} is above maximum {max}"),
        ));
    }
    Ok(())
}

fn check_text_constraints(
    constraints: &BindingConstraints,
    text: &str,
) -> Result<(), ConversionError> {
    let length = text.chars().count();
    if let Some(min) = constraints.min_length
        && length < min
    {
        return Err(ConversionError::constraint(
            "min_length",
            format!("text length {length} is below minimum {min}"),
        ));
    }
    if let Some(max) = constraints.max_length
        && length > max
    {
        return Err(ConversionError::constraint(
            "max_length",
            format!("text length {length} is above maximum {max}"),
        ));
    }
    if !constraints.allowed_values.is_empty()
        && !constraints
            .allowed_values
            .iter()
            .any(|allowed| allowed == text)
    {
        return Err(ConversionError::constraint(
            "allowed_values",
            format!("value {text:?} is not in the allowed values list"),
        ));
    }
    Ok(())
}

fn safe_integer_from_f64(value: f64) -> Result<i64, ConversionError> {
    if !value.is_finite() {
        return Err(ConversionError::NonFiniteNumber);
    }
    if value.fract() != 0.0 {
        return Err(ConversionError::NotAnInteger { value });
    }
    if value.abs() > MAX_SAFE_INTEGER as f64 {
        return Err(ConversionError::IntegerOutOfRange { value: i64::MAX });
    }
    // The finite, integral, bounded value converts exactly.
    Ok(value as i64)
}

fn checked_safe_integer(value: i64) -> Result<i64, ConversionError> {
    if value.abs() > MAX_SAFE_INTEGER {
        return Err(ConversionError::IntegerOutOfRange { value });
    }
    Ok(value)
}

fn scalar_input_to_cell(
    value: &InputValue,
    ty: &BindingType,
    constraints: &BindingConstraints,
    system: DateSystem,
) -> Result<CellValue, ConversionError> {
    match value {
        InputValue::Matrix(_) => {
            return Err(ConversionError::TypeMismatch {
                expected: ty.describe(),
                actual: "matrix",
            });
        }
        InputValue::Form(_) => return Err(ConversionError::UnsupportedValue { kind: "form" }),
        InputValue::Blob(_) => return Err(ConversionError::UnsupportedValue { kind: "blob" }),
        InputValue::Empty => return Ok(CellValue::Empty),
        _ => {}
    }

    if let InputValue::Error(error) = value {
        if matches!(ty, BindingType::Any) {
            return Ok(CellValue::Error(*error));
        }
        return Err(ConversionError::TypeMismatch {
            expected: ty.describe(),
            actual: "error",
        });
    }

    match ty {
        BindingType::Any => match value {
            InputValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                Ok(CellValue::Number(*number))
            }
            InputValue::Integer(integer) => {
                let integer = checked_safe_integer(*integer)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(CellValue::Number(integer as f64))
            }
            InputValue::Bool(boolean) => Ok(CellValue::Bool(*boolean)),
            InputValue::Text(text) => {
                check_text_constraints(constraints, text)?;
                Ok(CellValue::Text(text.clone()))
            }
            InputValue::Date(date) => {
                let serial = system.date_to_serial(*date)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(CellValue::Number(serial))
            }
            InputValue::DateTime(date, time) => {
                let serial = system.date_time_to_serial(*date, *time)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(CellValue::Number(serial))
            }
            InputValue::Error(error) => Ok(CellValue::Error(*error)),
            InputValue::Empty => Ok(CellValue::Empty),
            InputValue::Matrix(_) => Err(ConversionError::TypeMismatch {
                expected: ty.describe(),
                actual: "matrix",
            }),
            InputValue::Form(_) => Err(ConversionError::UnsupportedValue { kind: "form" }),
            InputValue::Blob(_) => Err(ConversionError::UnsupportedValue { kind: "blob" }),
        },
        BindingType::Number => match value {
            InputValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                Ok(CellValue::Number(*number))
            }
            InputValue::Integer(integer) => {
                let integer = checked_safe_integer(*integer)?;
                let number = integer as f64;
                check_numeric_constraints(constraints, number)?;
                Ok(CellValue::Number(number))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "number".to_owned(),
                actual: actual_input_kind(other),
            }),
        },
        BindingType::Integer => match value {
            InputValue::Integer(integer) => {
                let integer = checked_safe_integer(*integer)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(CellValue::Number(integer as f64))
            }
            InputValue::Number(number) => {
                let integer = safe_integer_from_f64(*number)?;
                let integer = checked_safe_integer(integer)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(CellValue::Number(integer as f64))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "integer".to_owned(),
                actual: actual_input_kind(other),
            }),
        },
        BindingType::Bool => match value {
            InputValue::Bool(boolean) => Ok(CellValue::Bool(*boolean)),
            other => Err(ConversionError::TypeMismatch {
                expected: "bool".to_owned(),
                actual: actual_input_kind(other),
            }),
        },
        BindingType::Text => match value {
            InputValue::Text(text) => {
                check_text_constraints(constraints, text)?;
                Ok(CellValue::Text(text.clone()))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "text".to_owned(),
                actual: actual_input_kind(other),
            }),
        },
        BindingType::Date => match value {
            InputValue::Date(date) => {
                let serial = system.date_to_serial(*date)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(CellValue::Number(serial))
            }
            InputValue::DateTime(date, time) => {
                let serial = system.date_time_to_serial(*date, *time)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(CellValue::Number(serial))
            }
            InputValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                system.serial_to_date(*number)?;
                check_numeric_constraints(constraints, *number)?;
                Ok(CellValue::Number(*number))
            }
            InputValue::Integer(integer) => {
                let serial = *integer as f64;
                system.serial_to_date(serial)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(CellValue::Number(serial))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "date".to_owned(),
                actual: actual_input_kind(other),
            }),
        },
        BindingType::Matrix(_) => Err(ConversionError::TypeMismatch {
            expected: ty.describe(),
            actual: actual_input_kind(value),
        }),
    }
}

#[cfg(test)]
mod tests;
