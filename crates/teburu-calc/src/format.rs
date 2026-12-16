//! Excel number-format code parser and evaluator shared by text coercion and
//! formatting worksheet functions.
//!
//! The engine is deliberately independent from host locale and clock state: the
//! caller supplies the invariant-style [`Locale`] separators and the workbook
//! [`DateSystem`]. No environment or locale globals are read.
//!
//! # Supported format codes
//!
//! - Up to four `;`-separated sections (`positive;negative;zero;text`), with
//!   `[>100]`, `[>=100]`, `[<0]`, `[<=0]`, `[=0]` and `[<>0]` conditions.
//! - Digit placeholders `0`, `#`, `?`, the decimal separator `.`, grouping and
//!   scaling commas, `%` scaling, scientific `E+`/`E-` notation, and simple
//!   fractions such as `# ?/?`, `# ??/??`, and `# ?/16`.
//! - Date/time tokens `y`/`yy`/`yyyy`, `m`/`mm`/`mmm`/`mmmm`/`mmmmm`,
//!   `d`/`dd`/`ddd`/`dddd`, `h`/`hh`, `n`/`nn`, `s`/`ss`, `AM/PM`, `A/P`, and
//!   elapsed `[h]`, `[m]`, `[s]` tokens.
//! - Currency symbols, quoted literals (`"..."`), backslash escapes (`\x`),
//!   `_x` spacing (approximated as one space), `*x` fill (approximated as one
//!   character), `General`, and the text placeholder `@`.
//! - Bracket colors (`[Red]`, `[Color10]`) and locale identifiers (`[$-409]`)
//!   are accepted and ignored for text output. `[$€-407]` and `[$$-409]` emit
//!   the currency symbol. Unknown bracket metadata is ignored.
//!
//! # Documented approximations and unsupported corners
//!
//! - Text output has no column width: `*x` fill emits the character once and
//!   `_x` emits a single space instead of the width of `x`.
//! - Month and weekday names come from the injected [`Locale`] matrix
//!   (`en-US`, `de-DE`, `fr-FR`, `es-ES`, `ja-JP`; custom locales default to
//!   English names). Full CLDR variations and non-Gregorian calendars remain out
//!   of scope.
//! - Number rounding uses Rust's deterministic fixed-decimal formatting
//!   (correctly rounded binary-to-decimal conversion). Excel's 15-digit decimal
//!   cleanup before display can differ at ties; see `docs/UNVERIFIED-PARITY.md`
//!   (`CALC-001`, `CALC-002`).
//! - Fraction denominators are searched up to the placeholder width (or use a
//!   fixed literal denominator); improper fractions are rendered as a whole
//!   part plus a proper fraction. Negative values are formatted from their
//!   magnitude and the section text controls signs.
//! - Date formatting rejects negative/out-of-range serials with
//!   [`FormatError::DateOutOfRange`] rather than emitting `#####`; worksheet
//!   functions translate that to `#VALUE!`. Serial `0` in the 1900 system is
//!   displayed as `1/0/1900` (day zero) to match the documented Excel zero-day
//!   display.
//! - `DBNum` and other East-Asian digit substitutions are not implemented and
//!   are treated as ignored bracket metadata.

mod numeric;
mod parse;

use numeric::render_number;

use parse::{parse_code, select_numeric_section};

use std::fmt;

use teburu_core::date::DateSystem;
use teburu_core::value::ExcelError;

use crate::coerce::{Locale, format_number_general};
use crate::value::Value;

/// Maximum number of `;`-separated format sections.
pub const MAX_FORMAT_SECTIONS: usize = 4;

/// Error returned when a number-format code cannot be parsed or evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatError {
    /// The format code is empty or contains no sections.
    EmptyCode,
    /// More than [`MAX_FORMAT_SECTIONS`] sections were supplied.
    TooManySections,
    /// A quoted literal was not terminated.
    UnterminatedQuote,
    /// A bracket (`[...]`) was not terminated.
    UnterminatedBracket,
    /// A condition bracket such as `[>100]` was malformed.
    InvalidCondition,
    /// A scientific-notation exponent token was malformed.
    InvalidExponent,
    /// A fraction pattern could not be interpreted.
    InvalidFraction,
    /// The input number was `NaN` or infinite.
    NonFinite,
    /// A date/time serial was negative or beyond the supported calendar range.
    DateOutOfRange,
}

impl FormatError {
    /// Returns the string value that worksheet formatting functions return for
    /// this error (always `#VALUE!` except `#NUM!` for non-finite input).
    #[must_use]
    pub const fn excel_error(self) -> ExcelError {
        match self {
            Self::NonFinite => ExcelError::Num,
            Self::EmptyCode
            | Self::TooManySections
            | Self::UnterminatedQuote
            | Self::UnterminatedBracket
            | Self::InvalidCondition
            | Self::InvalidExponent
            | Self::InvalidFraction
            | Self::DateOutOfRange => ExcelError::Value,
        }
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EmptyCode => "format code is empty",
            Self::TooManySections => "format code has too many sections",
            Self::UnterminatedQuote => "unterminated quoted literal in format code",
            Self::UnterminatedBracket => "unterminated bracket in format code",
            Self::InvalidCondition => "invalid condition in format code",
            Self::InvalidExponent => "invalid scientific exponent in format code",
            Self::InvalidFraction => "invalid fraction pattern in format code",
            Self::NonFinite => "cannot format a non-finite number",
            Self::DateOutOfRange => "date serial is outside the supported calendar range",
        })
    }
}

impl std::error::Error for FormatError {}

/// Returns whether `code` contains date/time tokens and would be evaluated in
/// date mode for a numeric value.
#[must_use]
pub fn is_date_format(code: &str) -> bool {
    match parse_code(code) {
        Ok(sections) => sections.iter().any(Section::is_date),
        Err(_) => false,
    }
}

/// Formats a finite number with an Excel format code.
///
/// # Errors
///
/// Returns [`FormatError`] for malformed codes, non-finite input, or
/// out-of-range date serials in date formats.
pub fn format_number_code(
    value: f64,
    code: &str,
    locale: &Locale,
    date_system: DateSystem,
) -> Result<String, FormatError> {
    if !value.is_finite() {
        return Err(FormatError::NonFinite);
    }
    let sections = parse_code(code)?;
    let Some((section, absolute, auto_sign)) = select_numeric_section(&sections, value) else {
        return Ok(String::new());
    };
    if section.is_empty() {
        return Ok(String::new());
    }
    if section.is_date() {
        return render_date(section, value, locale, date_system);
    }
    if section.is_general() {
        return Ok(format_number_general(value, locale));
    }
    if section.is_text_only() {
        return Ok(render_text(
            section,
            &format_number_general(value, locale),
            locale,
        ));
    }
    render_number(section, absolute, auto_sign, locale)
}

/// Formats a runtime scalar with an Excel format code.
///
/// `Empty`/`Missing` format as empty text, booleans as `TRUE`/`FALSE`, numbers
/// through [`format_number_code`], and text through the fourth/text section
/// (`@` placeholder). Arrays, references, lambdas, and errors are not formatted
/// here; callers handle errors and array lifting first.
///
/// # Errors
///
/// Returns [`FormatError`] for malformed codes, non-finite numbers, or
/// out-of-range date serials.
pub fn format_value_code(
    value: &Value,
    code: &str,
    locale: &Locale,
    date_system: DateSystem,
) -> Result<String, FormatError> {
    match value {
        Value::Empty | Value::Missing => Ok(String::new()),
        Value::Number(number) => format_number_code(*number, code, locale, date_system),
        Value::Bool(boolean) => {
            let text = if *boolean { "TRUE" } else { "FALSE" };
            Ok(format_text_code(code, text, locale))
        }
        Value::Text(text) => Ok(format_text_code(code, text, locale)),
        Value::Error(_) | Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
            Err(FormatError::NonFinite)
        }
    }
}

/// Formats text using the text section of `code` (or the unchanged text when
/// the code has no text section).
#[must_use]
pub fn format_text_code(code: &str, text: &str, locale: &Locale) -> String {
    let Ok(sections) = parse_code(code) else {
        return text.to_owned();
    };
    let section = if sections.len() >= MAX_FORMAT_SECTIONS {
        sections.get(3)
    } else {
        sections.iter().find(|section| {
            section
                .pieces
                .iter()
                .any(|piece| matches!(piece, Piece::At))
        })
    };
    match section {
        Some(section)
            if section
                .pieces
                .iter()
                .any(|piece| matches!(piece, Piece::At)) =>
        {
            render_text(section, text, locale)
        }
        Some(section) if section.pieces.is_empty() => String::new(),
        _ => text.to_owned(),
    }
}

#[derive(Debug, Clone)]
struct Section {
    condition: Option<Condition>,
    pieces: Vec<Piece>,
}

impl Section {
    fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    fn is_date(&self) -> bool {
        self.pieces
            .iter()
            .any(|piece| matches!(piece, Piece::Date(..) | Piece::AmPm(_) | Piece::Elapsed(..)))
    }

    fn is_general(&self) -> bool {
        self.pieces
            .iter()
            .any(|piece| matches!(piece, Piece::General))
            && !self.pieces.iter().any(|piece| {
                matches!(
                    piece,
                    Piece::Digit(_) | Piece::Date(..) | Piece::Elapsed(..)
                )
            })
    }

    fn is_text_only(&self) -> bool {
        self.pieces.iter().any(|piece| matches!(piece, Piece::At))
            && !self.pieces.iter().any(|piece| {
                matches!(
                    piece,
                    Piece::Digit(_)
                        | Piece::Date(..)
                        | Piece::Exponent { .. }
                        | Piece::Slash
                        | Piece::General
                )
            })
    }
}

#[derive(Debug, Clone, Copy)]
enum ConditionOp {
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    Equal,
    NotEqual,
}

#[derive(Debug, Clone, Copy)]
struct Condition {
    op: ConditionOp,
    value: f64,
}

impl Condition {
    fn matches(self, value: f64) -> bool {
        match self.op {
            ConditionOp::Greater => value > self.value,
            ConditionOp::GreaterEqual => value >= self.value,
            ConditionOp::Less => value < self.value,
            ConditionOp::LessEqual => value <= self.value,
            ConditionOp::Equal => value == self.value,
            ConditionOp::NotEqual => value != self.value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DigitKind {
    Zero,
    Hash,
    Question,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpSign {
    Plus,
    Minus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DatePart {
    Year(usize),
    Month(usize),
    Minute(usize),
    Day(usize),
    Hour(usize),
    Second(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElapsedUnit {
    Hours,
    Minutes,
    Seconds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AmPmStyle {
    AmPm,
    Ap,
    LowerAmPm,
    LowerAp,
}

#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Literal(String),
    Digit(DigitKind),
    Decimal,
    Comma,
    Percent,
    Slash,
    At,
    General,
    Date(DatePart),
    Elapsed(usize, ElapsedUnit),
    AmPm(AmPmStyle),
    Exponent { sign: ExpSign, digits: usize },
}

fn render_text(section: &Section, text: &str, locale: &Locale) -> String {
    let mut result = String::new();
    for piece in &section.pieces {
        match piece {
            Piece::At | Piece::General => result.push_str(text),
            Piece::Literal(literal) => result.push_str(literal),
            Piece::Decimal => result.push(locale.decimal_separator()),
            Piece::Percent => result.push('%'),
            Piece::Slash => result.push('/'),
            Piece::Digit(_)
            | Piece::Comma
            | Piece::Exponent { .. }
            | Piece::Date(..)
            | Piece::Elapsed(..)
            | Piece::AmPm(_) => {}
        }
    }
    result
}

#[derive(Debug, Clone, Copy)]
struct DateParts {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    weekday_sun0: u8,
}

fn date_parts(serial: f64, system: DateSystem) -> Result<DateParts, FormatError> {
    if !serial.is_finite() || serial < 0.0 {
        return Err(FormatError::DateOutOfRange);
    }
    let day = serial.floor();
    if day > system.max_serial() as f64 {
        return Err(FormatError::DateOutOfRange);
    }
    let mut day = day as i64;
    let fraction = serial - day as f64;
    let mut total_seconds = (fraction * 86_400.0).round() as i64;
    if total_seconds >= 86_400 {
        total_seconds -= 86_400;
        day += 1;
    }
    let (year, month, date_day) = if system.is_fake_1900_leap_day(day) {
        (1900, 2, 29)
    } else if system == DateSystem::Date1900 && day == 0 {
        (1900, 1, 0)
    } else {
        let date = system
            .serial_to_date_integer(day)
            .map_err(|_| FormatError::DateOutOfRange)?;
        (date.year(), date.month(), date.day())
    };
    let weekday = match system {
        DateSystem::Date1900 => (day + 6).rem_euclid(7),
        DateSystem::Date1904 => (day + 5).rem_euclid(7),
    };
    Ok(DateParts {
        year,
        month,
        day: date_day,
        hour: u8::try_from(total_seconds / 3600).unwrap_or(0),
        minute: u8::try_from((total_seconds % 3600) / 60).unwrap_or(0),
        second: u8::try_from(total_seconds % 60).unwrap_or(0),
        weekday_sun0: u8::try_from(weekday).unwrap_or(0),
    })
}

fn render_date(
    section: &Section,
    serial: f64,
    locale: &Locale,
    system: DateSystem,
) -> Result<String, FormatError> {
    let parts = date_parts(serial, system)?;
    let has_ampm = section
        .pieces
        .iter()
        .any(|piece| matches!(piece, Piece::AmPm(_)));
    let mut result = String::new();
    for piece in &section.pieces {
        match piece {
            Piece::Literal(text) => result.push_str(text),
            Piece::Date(part) => {
                let rendered = match part {
                    DatePart::Year(count) => {
                        if *count >= 3 {
                            format!("{:04}", parts.year)
                        } else {
                            format!("{:02}", parts.year.rem_euclid(100))
                        }
                    }
                    DatePart::Month(count) => match count {
                        1 => parts.month.to_string(),
                        2 => format!("{:02}", parts.month),
                        3 => locale.month_name(parts.month, 3).to_owned(),
                        4 => locale.month_name(parts.month, 4).to_owned(),
                        _ => locale.month_name(parts.month, 5).to_owned(),
                    },
                    DatePart::Minute(count) => {
                        if *count >= 2 {
                            format!("{:02}", parts.minute)
                        } else {
                            parts.minute.to_string()
                        }
                    }
                    DatePart::Day(count) => match count {
                        1 => parts.day.to_string(),
                        2 => format!("{:02}", parts.day),
                        3 => locale.weekday_name(parts.weekday_sun0, 3).to_owned(),
                        _ => locale.weekday_name(parts.weekday_sun0, 4).to_owned(),
                    },
                    DatePart::Hour(count) => {
                        let hour = if has_ampm {
                            let hour = parts.hour % 12;
                            if hour == 0 { 12 } else { hour }
                        } else {
                            parts.hour
                        };
                        if *count >= 2 {
                            format!("{hour:02}")
                        } else {
                            hour.to_string()
                        }
                    }
                    DatePart::Second(count) => {
                        if *count >= 2 {
                            format!("{:02}", parts.second)
                        } else {
                            parts.second.to_string()
                        }
                    }
                };
                result.push_str(&rendered);
            }
            Piece::AmPm(style) => {
                let is_pm = parts.hour >= 12;
                let text = match style {
                    AmPmStyle::AmPm | AmPmStyle::LowerAmPm => {
                        if is_pm {
                            "PM"
                        } else {
                            "AM"
                        }
                    }
                    AmPmStyle::Ap | AmPmStyle::LowerAp => {
                        if is_pm {
                            "P"
                        } else {
                            "A"
                        }
                    }
                };
                if matches!(style, AmPmStyle::LowerAmPm | AmPmStyle::LowerAp) {
                    result.push_str(&text.to_ascii_lowercase());
                } else {
                    result.push_str(text);
                }
            }
            Piece::Elapsed(width, unit) => {
                let total_seconds = (serial * 86_400.0).round() as i64;
                let value = match unit {
                    ElapsedUnit::Hours => total_seconds / 3600,
                    ElapsedUnit::Minutes => total_seconds / 60,
                    ElapsedUnit::Seconds => total_seconds,
                };
                result.push_str(&format!("{value:0>width$}"));
            }
            Piece::Percent => result.push('%'),
            Piece::Decimal => result.push(locale.decimal_separator()),
            Piece::Slash => result.push('/'),
            Piece::Comma => result.push(','),
            Piece::Digit(_) | Piece::At | Piece::General | Piece::Exponent { .. } => {}
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
