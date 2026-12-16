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

mod parse;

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

struct NumericPattern {
    integer: Vec<DigitKind>,
    fraction: Vec<DigitKind>,
    grouping: bool,
    scale_commas: usize,
    percents: usize,
    exponent: Option<(ExpSign, usize, usize)>,
    fraction_slash: Option<usize>,
}

fn analyze_numeric(pieces: &[Piece]) -> NumericPattern {
    let mut pattern = NumericPattern {
        integer: Vec::new(),
        fraction: Vec::new(),
        grouping: false,
        scale_commas: 0,
        percents: 0,
        exponent: None,
        fraction_slash: None,
    };
    let mut seen_decimal = false;
    let mut seen_exponent = false;
    let mut seen_integer_digit = false;
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Digit(kind) => {
                if seen_exponent {
                    continue;
                }
                if seen_decimal {
                    pattern.fraction.push(*kind);
                } else {
                    pattern.integer.push(*kind);
                    seen_integer_digit = true;
                }
            }
            Piece::Decimal => seen_decimal = true,
            Piece::Comma => {
                if seen_decimal {
                    // Commas after the decimal placeholders are always scaling
                    // commas (`#,##0.0,,`).
                    pattern.scale_commas += 1;
                    continue;
                }
                let later_integer_digit = pieces[index + 1..]
                    .iter()
                    .take_while(|piece| {
                        !matches!(
                            piece,
                            Piece::Decimal | Piece::Exponent { .. } | Piece::Slash
                        )
                    })
                    .any(|piece| matches!(piece, Piece::Digit(_)));
                if seen_integer_digit && later_integer_digit {
                    pattern.grouping = true;
                } else {
                    pattern.scale_commas += 1;
                }
            }
            Piece::Percent => pattern.percents += 1,
            Piece::Slash => pattern.fraction_slash = Some(index),
            Piece::Exponent { sign, digits } => {
                pattern.exponent = Some((*sign, *digits, index));
                seen_exponent = true;
            }
            _ => {}
        }
    }
    pattern
}

fn render_number(
    section: &Section,
    magnitude: f64,
    auto_sign: bool,
    locale: &Locale,
) -> Result<String, FormatError> {
    let pattern = analyze_numeric(&section.pieces);
    if pattern.fraction_slash.is_some() {
        return render_fraction(section, magnitude, &pattern, locale);
    }
    let mut magnitude = magnitude;
    for _ in 0..pattern.scale_commas {
        magnitude /= 1000.0;
    }
    for _ in 0..pattern.percents {
        magnitude *= 100.0;
    }
    if !magnitude.is_finite() {
        return Err(FormatError::NonFinite);
    }
    if let Some((sign, digits, _index)) = pattern.exponent {
        return render_scientific(
            section, magnitude, auto_sign, locale, &pattern, sign, digits,
        );
    }
    let core = format_fixed_core(magnitude, &pattern.integer, &pattern.fraction, locale);
    Ok(emit_numeric(section, &core, auto_sign, locale, &pattern))
}

struct FixedCore {
    sign: &'static str,
    integer: String,
    fraction: String,
    has_decimal: bool,
    exponent: Option<String>,
}

fn format_fixed_core(
    magnitude: f64,
    integer_placeholders: &[DigitKind],
    fraction_placeholders: &[DigitKind],
    locale: &Locale,
) -> FixedCore {
    let decimals = fraction_placeholders.len();
    let magnitude = round_for_display(magnitude, decimals);
    let fixed = format!("{magnitude:.decimals$}");
    let (integer_raw, fraction_raw) = match fixed.split_once('.') {
        Some((left, right)) => (left.to_owned(), right.to_owned()),
        None => (fixed, String::new()),
    };
    let mut integer = integer_raw.clone();
    let required_integer = integer_placeholders
        .iter()
        .filter(|kind| **kind == DigitKind::Zero)
        .count();
    let min_integer_digits = required_integer.max(if integer_placeholders.is_empty() {
        if magnitude >= 1.0 { 1 } else { 0 }
    } else {
        0
    });
    while integer.len() < min_integer_digits {
        integer.insert(0, '0');
    }
    // Trim integer leading zeros when no `0` placeholders require them.
    if required_integer == 0 && !integer_placeholders.is_empty() {
        while integer.len() > 1 && integer.starts_with('0') {
            integer.remove(0);
        }
        if integer == "0"
            && integer_placeholders
                .iter()
                .all(|kind| *kind != DigitKind::Question)
        {
            integer.clear();
        }
    }
    if integer.is_empty() && magnitude >= 1.0 {
        integer.push('0');
    }
    let (fraction, has_decimal) = format_fraction(decimals, &fraction_raw, fraction_placeholders);
    let _ = locale;
    FixedCore {
        sign: "",
        integer,
        fraction,
        has_decimal: has_decimal || !fraction_placeholders.is_empty(),
        exponent: None,
    }
}

fn round_for_display(magnitude: f64, decimals: usize) -> f64 {
    // Excel displays at most 15 significant digits. Parse a 15-significant-digit
    // scientific rendering first so decimal ties such as 2.675 are rounded as
    // the decimal literal the user sees, not the exact binary approximation.
    let cleaned = format!("{magnitude:.14e}")
        .parse::<f64>()
        .unwrap_or(magnitude);
    if cleaned == 0.0 || !cleaned.is_finite() {
        return 0.0;
    }
    let decimals = decimals.min(308);
    let factor = 10f64.powi(i32::try_from(decimals).unwrap_or(308));
    let scaled = cleaned * factor;
    if factor.is_finite() && scaled.is_finite() && scaled.abs() < 1e15 {
        let epsilon = scaled.abs().max(1.0) * 1e-12;
        ((scaled + 0.5 + epsilon).floor()) / factor
    } else {
        cleaned
    }
}

fn format_fraction(
    decimals: usize,
    fraction_raw: &str,
    placeholders: &[DigitKind],
) -> (String, bool) {
    if decimals == 0 {
        return (String::new(), false);
    }
    let mut digits: Vec<char> = fraction_raw.chars().collect();
    digits.resize(decimals, '0');
    let mut required = false;
    for (index, kind) in placeholders.iter().enumerate().rev() {
        let Some(digit) = digits.get(index).copied() else {
            continue;
        };
        match kind {
            DigitKind::Zero => {
                required = true;
                break;
            }
            DigitKind::Hash | DigitKind::Question => {
                if digit == '0' {
                    if let Some(slot) = digits.get_mut(index) {
                        *slot = if *kind == DigitKind::Question {
                            ' '
                        } else {
                            '\0'
                        };
                    }
                } else {
                    break;
                }
            }
        }
    }
    if required {
        // Keep required trailing zeros, but optional placeholders after a
        // required zero still trim.
        let last_required = placeholders
            .iter()
            .rposition(|kind| *kind == DigitKind::Zero)
            .unwrap_or(0);
        for (index, kind) in placeholders.iter().enumerate() {
            if index > last_required
                && *kind != DigitKind::Zero
                && digits.get(index) == Some(&'0')
                && let Some(slot) = digits.get_mut(index)
            {
                *slot = if *kind == DigitKind::Question {
                    ' '
                } else {
                    '\0'
                };
            }
        }
    }
    while digits.last() == Some(&'\0') {
        digits.pop();
    }
    while digits.len() > decimals {
        digits.pop();
    }
    let text: String = digits
        .iter()
        .map(|ch| if *ch == '\0' { ' ' } else { *ch })
        .collect();
    (text, true)
}

fn group_integer(integer: &str, separator: char) -> String {
    if integer.len() <= 3 {
        return integer.to_owned();
    }
    let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
    let first = integer.len() % 3;
    for (index, ch) in integer.chars().enumerate() {
        if index > 0 && (index == first || (index > first && (index - first).is_multiple_of(3))) {
            grouped.push(separator);
        }
        grouped.push(ch);
    }
    grouped
}

fn emit_numeric(
    section: &Section,
    core: &FixedCore,
    auto_sign: bool,
    locale: &Locale,
    pattern: &NumericPattern,
) -> String {
    let mut result = String::new();
    if auto_sign && core.sign.is_empty() {
        result.push('-');
    }
    result.push_str(core.sign);
    let integer = if pattern.grouping {
        locale.grouping_separator().map_or_else(
            || core.integer.clone(),
            |separator| group_integer(&core.integer, separator),
        )
    } else {
        core.integer.clone()
    };
    let mut wrote_integer = false;
    let mut wrote_fraction = false;
    let mut wrote_exponent = false;
    for piece in &section.pieces {
        match piece {
            Piece::Digit(_) | Piece::Comma => {
                if !wrote_integer && pattern.fraction_slash.is_none() {
                    result.push_str(&integer);
                    wrote_integer = true;
                }
            }
            Piece::Decimal => {
                if core.has_decimal && !wrote_fraction {
                    result.push(locale.decimal_separator());
                    wrote_fraction = true;
                    if !core.fraction.is_empty() {
                        result.push_str(&core.fraction);
                    }
                }
            }
            Piece::Percent => result.push('%'),
            Piece::Literal(text) => result.push_str(text),
            Piece::General => {
                // `General` mixed with other tokens is unusual; use the raw
                // integer/fraction representation already computed.
                if !wrote_integer {
                    result.push_str(&integer);
                    wrote_integer = true;
                }
                if core.has_decimal && !core.fraction.is_empty() {
                    result.push(locale.decimal_separator());
                    result.push_str(&core.fraction);
                }
            }
            Piece::Exponent { .. } => {
                if let Some(exponent) = &core.exponent
                    && !wrote_exponent
                {
                    result.push_str(exponent);
                    wrote_exponent = true;
                }
            }
            Piece::Date(..) | Piece::Elapsed(..) | Piece::AmPm(_) | Piece::At => {}
            Piece::Slash => result.push('/'),
        }
    }
    let has_numeric_pattern = !pattern.integer.is_empty() || !pattern.fraction.is_empty();
    if !wrote_integer && has_numeric_pattern {
        result.insert_str(0, &integer);
    }
    if core.has_decimal && !wrote_fraction && has_numeric_pattern {
        result.push(locale.decimal_separator());
        if !core.fraction.is_empty() {
            result.push_str(&core.fraction);
        }
    }
    result
}

fn render_scientific(
    section: &Section,
    magnitude: f64,
    auto_sign: bool,
    locale: &Locale,
    pattern: &NumericPattern,
    sign: ExpSign,
    digits: usize,
) -> Result<String, FormatError> {
    let decimals = pattern.fraction.len();
    let (mantissa, mut exponent) = if magnitude == 0.0 {
        (0.0, 0i32)
    } else {
        let mut exponent = magnitude.abs().log10().floor() as i32;
        let mut mantissa = round_for_display(magnitude / 10f64.powi(exponent), decimals);
        if mantissa >= 10.0 {
            exponent += 1;
            mantissa /= 10.0;
        }
        (mantissa, exponent)
    };
    if !mantissa.is_finite() {
        return Err(FormatError::NonFinite);
    }
    if exponent == i32::MIN {
        exponent = 0;
    }
    let core = format_fixed_core(mantissa, &pattern.integer, &pattern.fraction, locale);
    let mut exponent_text = String::from("E");
    if exponent < 0 {
        exponent_text.push('-');
    } else if matches!(sign, ExpSign::Plus) {
        exponent_text.push('+');
    }
    let exponent_digits = exponent.unsigned_abs().to_string();
    for _ in 0..digits.saturating_sub(exponent_digits.len()) {
        exponent_text.push('0');
    }
    exponent_text.push_str(&exponent_digits);
    let core = FixedCore {
        exponent: Some(exponent_text),
        ..core
    };
    Ok(emit_numeric(section, &core, auto_sign, locale, pattern))
}

fn render_fraction(
    section: &Section,
    magnitude: f64,
    pattern: &NumericPattern,
    locale: &Locale,
) -> Result<String, FormatError> {
    let slash = pattern.fraction_slash.ok_or(FormatError::InvalidFraction)?;
    let pieces = &section.pieces;
    let mut first_digit = None;
    for (index, piece) in pieces.iter().enumerate().take(slash) {
        if matches!(piece, Piece::Digit(_)) {
            first_digit = Some(index);
            break;
        }
    }
    let Some(first_digit) = first_digit else {
        return Err(FormatError::InvalidFraction);
    };
    // A space between the leading digit placeholders and the slash separates a
    // whole-number part from the numerator.
    let mut whole_end = None;
    for (index, piece) in pieces.iter().enumerate().take(slash).skip(first_digit) {
        if matches!(piece, Piece::Literal(text) if text.contains(' ')) {
            whole_end = Some(index);
            break;
        }
    }
    let (whole_range, numerator_range) = match whole_end {
        Some(index) => (Some((first_digit, index)), (index + 1, slash)),
        None => (None, (first_digit, slash)),
    };
    let whole_placeholders: Vec<DigitKind> = whole_range
        .map(|(start, end)| {
            pieces[start..end]
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Digit(kind) => Some(*kind),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let numerator_placeholders: Vec<DigitKind> = pieces[numerator_range.0..numerator_range.1]
        .iter()
        .filter_map(|piece| match piece {
            Piece::Digit(kind) => Some(*kind),
            _ => None,
        })
        .collect();
    let denominator_placeholders: Vec<DigitKind> = pieces[slash + 1..]
        .iter()
        .filter_map(|piece| match piece {
            Piece::Digit(kind) => Some(*kind),
            _ => None,
        })
        .collect();
    let fixed_denominator: Option<i64> = pieces[slash + 1..]
        .iter()
        .find_map(|piece| match piece {
            Piece::Literal(text) => text.trim().parse::<i64>().ok(),
            _ => None,
        })
        .filter(|value| *value > 0);
    if denominator_placeholders.is_empty() && fixed_denominator.is_none() {
        return Err(FormatError::InvalidFraction);
    }
    let whole_value = magnitude.trunc();
    let fraction_value = magnitude - whole_value;
    let (numerator, denominator) = best_fraction(
        fraction_value,
        denominator_placeholders.len(),
        fixed_denominator,
    );
    let whole = if whole_range.is_some() {
        format_fixed_core(whole_value, &whole_placeholders, &[], locale).integer
    } else {
        String::new()
    };
    let numerator_text = pad_digits(numerator, &numerator_placeholders, true);
    let denominator_text = if let Some(fixed) = fixed_denominator {
        fixed.to_string()
    } else {
        pad_digits(denominator, &denominator_placeholders, false)
    };
    let skip_fraction = numerator == 0 && whole_range.is_some();
    let mut result = String::new();
    let mut wrote_whole = whole_range.is_none();
    let mut wrote_numerator = false;
    let mut wrote_denominator = false;
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Digit(_) => {
                if !wrote_whole
                    && whole_range.is_some_and(|(start, end)| index >= start && index < end)
                {
                    result.push_str(&whole);
                    wrote_whole = true;
                } else if skip_fraction {
                    // Omit a zero numerator in `# ?/?` patterns.
                } else if !wrote_numerator
                    && index >= numerator_range.0
                    && index < numerator_range.1
                {
                    result.push_str(&numerator_text);
                    wrote_numerator = true;
                } else if !wrote_denominator && index > slash && fixed_denominator.is_none() {
                    result.push_str(&denominator_text);
                    wrote_denominator = true;
                }
            }
            Piece::Slash => {
                if skip_fraction {
                    continue;
                }
                if !wrote_numerator {
                    result.push_str(&numerator_text);
                    wrote_numerator = true;
                }
                result.push('/');
            }
            Piece::Literal(text) => {
                if skip_fraction && whole_end.is_some_and(|position| index >= position) {
                    continue;
                }
                result.push_str(text);
            }
            Piece::Percent => result.push('%'),
            Piece::Decimal => result.push(locale.decimal_separator()),
            Piece::Comma
            | Piece::General
            | Piece::At
            | Piece::Exponent { .. }
            | Piece::Date(..)
            | Piece::Elapsed(..)
            | Piece::AmPm(_) => {}
        }
    }
    if fixed_denominator.is_some() && !wrote_denominator {
        // The literal denominator was emitted as part of the literal text.
    }
    Ok(result.trim_end().to_owned())
}

fn pad_digits(value: i64, placeholders: &[DigitKind], right_align: bool) -> String {
    let digits = value.abs().to_string();
    let width = placeholders.len().max(digits.len());
    let mut text = digits;
    if text.len() < width {
        let pad = " ".repeat(width - text.len());
        if right_align {
            text = format!("{pad}{text}");
        } else {
            text.push_str(&pad);
        }
    }
    text
}

fn best_fraction(fraction: f64, max_digits: usize, fixed: Option<i64>) -> (i64, i64) {
    if let Some(denominator) = fixed {
        let numerator = (fraction * denominator as f64).round() as i64;
        return (numerator, denominator);
    }
    let limit = 10i64.pow(u32::try_from(max_digits.clamp(1, 6)).unwrap_or(6)) - 1;
    let limit = limit.max(1);
    let mut best = (0i64, 1i64);
    let mut best_error = f64::INFINITY;
    for denominator in 1..=limit {
        let numerator = (fraction * denominator as f64).round() as i64;
        let error = (fraction - numerator as f64 / denominator as f64).abs();
        if error < best_error - 1e-15 {
            best_error = error;
            best = (numerator, denominator);
        }
    }
    let divisor = gcd_i64(best.0.abs(), best.1);
    if divisor > 1 {
        (best.0 / divisor, best.1 / divisor)
    } else {
        best
    }
}

fn gcd_i64(left: i64, right: i64) -> i64 {
    let mut left = left.abs();
    let mut right = right.abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left.max(1)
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
