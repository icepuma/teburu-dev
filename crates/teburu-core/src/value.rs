//! Excel scalar value model and exhaustive Excel error literals.
//!
//! [`CellValue`] (also aliased as [`ScalarValue`]) models a single Excel cell
//! value. The representation is intentionally compact (`String` for text) and
//! avoids external dependencies:
//!
//! - [`CellValue::Empty`] — a blank cell with no value.
//! - [`CellValue::Number`] — a finite IEEE-754 `f64`. `NaN` and infinities are
//!   forbidden by the value model; use [`CellValue::number`] (or `TryFrom<f64>`)
//!   to construct numbers with validation. `-0.0` and `0.0` compare equal, matching
//!   Excel numeric equality. The `Number` variant is public for pattern matching
//!   and ergonomics; all public constructors, codecs, and runtime paths maintain
//!   the finiteness invariant. Direct construction with a non-finite `f64` is
//!   outside the type's contract.
//! - [`CellValue::Text`] — UTF-8 text (UTF-16 Excel string semantics are applied
//!   by the calculation kernel, not by this primitive).
//! - [`CellValue::Bool`] — `TRUE`/`FALSE`.
//! - [`CellValue::Error`] — an [`ExcelError`] literal.
//!
//! Excel errors are data, not API exceptions (see the architecture plan §2.5):
//! errors like `#DIV/0!` or `#SPILL!` are represented as [`CellValue::Error`] so
//! they propagate through calculations and appear as error-typed outputs. The
//! [`ExcelError`] enum covers classic errors plus modern dynamic-array, calc, and
//! linked-data errors.

use std::fmt;
use std::str::FromStr;

/// Exhaustive Excel error literal.
///
/// Covers the classic worksheet errors (`#NULL!`, `#DIV/0!`, `#VALUE!`, `#REF!`,
/// `#NAME?`, `#NUM!`, `#N/A`) and modern/dynamic-array/linked-data errors
/// (`#SPILL!`, `#CALC!`, `#CONNECT!`, `#BLOCKED!`, `#FIELD!`, `#UNKNOWN!`,
/// `#BUSY!`, and the transient `#GETTING_DATA` placeholder).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExcelError {
    /// `#NULL!` — intersection of two ranges that do not intersect.
    Null,
    /// `#DIV/0!` — division by zero.
    Div0,
    /// `#VALUE!` — wrong type of argument or operand.
    Value,
    /// `#REF!` — invalid cell reference.
    Ref,
    /// `#NAME?` — unrecognized name or function.
    Name,
    /// `#NUM!` — invalid numeric value or overflow.
    Num,
    /// `#N/A` — value not available.
    Na,
    /// `#SPILL!` — dynamic array spill range is obstructed or invalid.
    Spill,
    /// `#CALC!` — calculation error (for example an empty array where not allowed).
    Calc,
    /// `#CONNECT!` — linked-data connection error.
    Connect,
    /// `#BLOCKED!` — linked data type blocked by policy.
    Blocked,
    /// `#FIELD!` — linked data type field error.
    Field,
    /// `#UNKNOWN!` — linked data type unknown error.
    Unknown,
    /// `#BUSY!` — linked data type busy / still refreshing.
    Busy,
    /// `#GETTING_DATA` — transient placeholder while data is being fetched.
    GettingData,
    /// `#PYTHON!` — error raised by Python in Excel cells/scripts.
    Python,
}

impl ExcelError {
    /// All error variants in declaration order.
    pub const ALL: [Self; 16] = [
        Self::Null,
        Self::Div0,
        Self::Value,
        Self::Ref,
        Self::Name,
        Self::Num,
        Self::Na,
        Self::Spill,
        Self::Calc,
        Self::Connect,
        Self::Blocked,
        Self::Field,
        Self::Unknown,
        Self::Busy,
        Self::GettingData,
        Self::Python,
    ];

    /// Returns the canonical Excel display string for this error.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Null => "#NULL!",
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::Na => "#N/A",
            Self::Spill => "#SPILL!",
            Self::Calc => "#CALC!",
            Self::Connect => "#CONNECT!",
            Self::Blocked => "#BLOCKED!",
            Self::Field => "#FIELD!",
            Self::Unknown => "#UNKNOWN!",
            Self::Busy => "#BUSY!",
            Self::GettingData => "#GETTING_DATA",
            Self::Python => "#PYTHON!",
        }
    }

    /// Parses an error literal using exact canonical spelling.
    pub fn parse(input: &str) -> Result<Self, ExcelErrorParseError> {
        if let Some(found) = Self::ALL.iter().find(|error| error.as_str() == input) {
            return Ok(*found);
        }
        Err(ExcelErrorParseError {
            input: input.to_owned(),
        })
    }
}

impl fmt::Display for ExcelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ExcelError {
    type Err = ExcelErrorParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// Error returned when an Excel error literal cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcelErrorParseError {
    input: String,
}

impl ExcelErrorParseError {
    /// Returns the rejected input text.
    #[must_use]
    pub fn input(&self) -> &str {
        &self.input
    }
}

impl fmt::Display for ExcelErrorParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unknown Excel error literal {:?}", self.input)
    }
}

impl std::error::Error for ExcelErrorParseError {}

/// Error returned when a value cannot be constructed under the cell-value invariants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueError {
    /// A numeric cell value was `NaN` or infinite.
    NonFiniteNumber,
}

impl fmt::Display for ValueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteNumber => {
                formatter.write_str("Excel numeric values must be finite (no NaN or infinity)")
            }
        }
    }
}

impl std::error::Error for ValueError {}

/// An Excel scalar cell value.
///
/// See the [module documentation](self) for representation and equality rules.
#[derive(Debug, Clone, Default)]
pub enum CellValue {
    /// Blank cell.
    #[default]
    Empty,
    /// Finite numeric value (see the module-level invariant documentation).
    Number(f64),
    /// Text value.
    Text(String),
    /// Boolean value.
    Bool(bool),
    /// Excel error value.
    Error(ExcelError),
}

impl PartialEq for CellValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) => true,
            (Self::Number(left), Self::Number(right)) => left == right,
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Error(left), Self::Error(right)) => left == right,
            _ => false,
        }
    }
}

impl CellValue {
    /// Returns the blank [`CellValue::Empty`] value.
    #[must_use]
    pub const fn empty() -> Self {
        Self::Empty
    }

    /// Creates a finite numeric value.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError::NonFiniteNumber`] if `value` is `NaN`, positive
    /// infinity, or negative infinity.
    pub fn number(value: f64) -> Result<Self, ValueError> {
        if value.is_finite() {
            Ok(Self::Number(value))
        } else {
            Err(ValueError::NonFiniteNumber)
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

    /// Creates an error value.
    #[must_use]
    pub const fn error(error: ExcelError) -> Self {
        Self::Error(error)
    }

    /// Returns whether this value is [`CellValue::Empty`].
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Returns whether this value is a number.
    #[must_use]
    pub const fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }

    /// Returns whether this value is text.
    #[must_use]
    pub const fn is_text(&self) -> bool {
        matches!(self, Self::Text(_))
    }

    /// Returns whether this value is a boolean.
    #[must_use]
    pub const fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    /// Returns whether this value is an error.
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Returns the numeric payload, if this value is a number.
    #[must_use]
    pub const fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the text payload, if this value is text.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the boolean payload, if this value is a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the error payload, if this value is an error.
    #[must_use]
    pub const fn as_error(&self) -> Option<ExcelError> {
        match self {
            Self::Error(error) => Some(*error),
            _ => None,
        }
    }
}

/// Alias emphasizing that [`CellValue`] represents an Excel scalar value.
pub type ScalarValue = CellValue;

impl fmt::Display for CellValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => Ok(()),
            Self::Number(value) => write!(formatter, "{value}"),
            Self::Text(value) => formatter.write_str(value),
            Self::Bool(true) => formatter.write_str("TRUE"),
            Self::Bool(false) => formatter.write_str("FALSE"),
            Self::Error(error) => formatter.write_str(error.as_str()),
        }
    }
}

impl TryFrom<f64> for CellValue {
    type Error = ValueError;

    fn try_from(value: f64) -> Result<Self, ValueError> {
        Self::number(value)
    }
}

impl From<bool> for CellValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<String> for CellValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for CellValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<ExcelError> for CellValue {
    fn from(error: ExcelError) -> Self {
        Self::Error(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{CellValue, ExcelError, ExcelErrorParseError, ScalarValue, ValueError};
    use std::str::FromStr;

    #[test]
    fn excel_error_display_strings_are_exact() {
        let expected = [
            (ExcelError::Null, "#NULL!"),
            (ExcelError::Div0, "#DIV/0!"),
            (ExcelError::Value, "#VALUE!"),
            (ExcelError::Ref, "#REF!"),
            (ExcelError::Name, "#NAME?"),
            (ExcelError::Num, "#NUM!"),
            (ExcelError::Na, "#N/A"),
            (ExcelError::Spill, "#SPILL!"),
            (ExcelError::Calc, "#CALC!"),
            (ExcelError::Connect, "#CONNECT!"),
            (ExcelError::Blocked, "#BLOCKED!"),
            (ExcelError::Field, "#FIELD!"),
            (ExcelError::Unknown, "#UNKNOWN!"),
            (ExcelError::Busy, "#BUSY!"),
            (ExcelError::GettingData, "#GETTING_DATA"),
            (ExcelError::Python, "#PYTHON!"),
        ];
        assert_eq!(ExcelError::ALL.len(), expected.len());
        for (error, text) in expected {
            assert_eq!(error.as_str(), text);
            assert_eq!(error.to_string(), text);
            assert!(ExcelError::ALL.contains(&error));
        }
    }

    #[test]
    fn excel_error_all_variants_are_unique() {
        let mut seen: Vec<&str> = ExcelError::ALL.iter().map(|e| e.as_str()).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ExcelError::ALL.len());
    }

    #[test]
    fn excel_error_parse_round_trips_all_variants() {
        for error in ExcelError::ALL {
            assert_eq!(ExcelError::parse(error.as_str()), Ok(error));
            assert_eq!(ExcelError::from_str(error.as_str()), Ok(error));
            assert_eq!(ExcelError::parse(&error.to_string()), Ok(error));
        }
    }

    #[test]
    fn excel_error_parse_rejects_unknown_and_non_canonical() {
        let error = ExcelError::parse("#FOO!").expect_err("unknown literal");
        assert_eq!(error.input(), "#FOO!");
        assert!(error.to_string().contains("#FOO!"));
        assert!(ExcelError::parse("").is_err());
        assert!(ExcelError::parse("#div/0!").is_err());
        assert!(ExcelError::parse("#N/A!").is_err());
        assert!(ExcelError::parse("DIV/0!").is_err());
        assert_eq!("#N/A".parse::<ExcelError>(), Ok(ExcelError::Na));
        let parse_error = "#BAD".parse::<ExcelError>().expect_err("bad literal");
        assert!(!parse_error.input().is_empty());
        let _: ExcelErrorParseError = parse_error;
    }

    #[test]
    fn empty_value_behaviour() {
        let empty = CellValue::empty();
        assert_eq!(empty, CellValue::Empty);
        assert_eq!(empty, CellValue::default());
        assert_eq!(empty, ScalarValue::Empty);
        assert!(empty.is_empty());
        assert!(!empty.is_number());
        assert!(!empty.is_text());
        assert!(!empty.is_bool());
        assert!(!empty.is_error());
        assert_eq!(empty.as_number(), None);
        assert_eq!(empty.as_text(), None);
        assert_eq!(empty.as_bool(), None);
        assert_eq!(empty.as_error(), None);
        assert_eq!(empty.to_string(), "");
    }

    #[test]
    fn number_constructor_rejects_non_finite_values() {
        assert_eq!(
            CellValue::number(0.0).expect("zero"),
            CellValue::Number(0.0)
        );
        assert_eq!(
            CellValue::number(-0.0).expect("-0"),
            CellValue::Number(-0.0)
        );
        assert_eq!(
            CellValue::number(123.456).expect("float"),
            CellValue::Number(123.456)
        );
        assert_eq!(
            CellValue::number(1e308).expect("large finite"),
            CellValue::Number(1e308)
        );
        assert_eq!(
            CellValue::number(f64::NAN),
            Err(ValueError::NonFiniteNumber)
        );
        assert_eq!(
            CellValue::number(f64::INFINITY),
            Err(ValueError::NonFiniteNumber)
        );
        assert_eq!(
            CellValue::number(f64::NEG_INFINITY),
            Err(ValueError::NonFiniteNumber)
        );
        assert_eq!(
            CellValue::try_from(f64::NAN),
            Err(ValueError::NonFiniteNumber)
        );
        assert_eq!(CellValue::try_from(7.5), Ok(CellValue::Number(7.5)));
        assert!(ValueError::NonFiniteNumber.to_string().contains("finite"));
    }

    #[test]
    fn number_accessors_and_equality() {
        let number = CellValue::number(42.5).expect("finite");
        assert!(number.is_number());
        assert!(!number.is_text());
        assert_eq!(number.as_number(), Some(42.5));
        assert_eq!(number.as_text(), None);
        assert_eq!(number.to_string(), "42.5");
        assert_eq!(
            CellValue::number(-0.0).expect("neg zero"),
            CellValue::number(0.0).expect("zero"),
            "negative zero equals positive zero"
        );
        assert_ne!(
            CellValue::number(1.0).expect("one"),
            CellValue::number(2.0).expect("two")
        );
        assert_ne!(CellValue::Number(1.0), CellValue::Bool(true));
    }

    #[test]
    fn text_bool_and_error_values() {
        let text = CellValue::text("hello");
        assert!(text.is_text());
        assert_eq!(text.as_text(), Some("hello"));
        assert_eq!(text.to_string(), "hello");
        assert_eq!(text, CellValue::from("hello"));
        assert_eq!(text, CellValue::from(String::from("hello")));
        assert_eq!(text, CellValue::Text(String::from("hello")));
        assert_ne!(text, CellValue::text("world"));
        assert_eq!(CellValue::from("x"), CellValue::text("x"));

        let truthy = CellValue::boolean(true);
        assert!(truthy.is_bool());
        assert_eq!(truthy.as_bool(), Some(true));
        assert_eq!(truthy.to_string(), "TRUE");
        assert_eq!(CellValue::from(true), truthy);
        assert_eq!(CellValue::from(false).to_string(), "FALSE");

        let error = CellValue::error(ExcelError::Div0);
        assert!(error.is_error());
        assert_eq!(error.as_error(), Some(ExcelError::Div0));
        assert_eq!(error.to_string(), "#DIV/0!");
        assert_eq!(
            CellValue::from(ExcelError::Spill),
            CellValue::error(ExcelError::Spill)
        );
        assert_eq!(CellValue::error(ExcelError::Ref).to_string(), "#REF!");
        assert_eq!(CellValue::error(ExcelError::Spill).to_string(), "#SPILL!");
        assert_eq!(CellValue::error(ExcelError::Calc).to_string(), "#CALC!");
        assert_eq!(CellValue::error(ExcelError::Na).to_string(), "#N/A");
    }

    #[test]
    fn cross_variant_equality_is_false() {
        let values = [
            CellValue::Empty,
            CellValue::Number(0.0),
            CellValue::Bool(false),
            CellValue::Text(String::new()),
            CellValue::Error(ExcelError::Na),
        ];
        for (left_index, left) in values.iter().enumerate() {
            for (right_index, right) in values.iter().enumerate() {
                assert_eq!(
                    left == right,
                    left_index == right_index,
                    "equality for variants {left_index} and {right_index}"
                );
            }
        }
    }
}
