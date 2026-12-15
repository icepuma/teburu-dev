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
//! - Month and weekday names are invariant English names. The [`Locale`] type
//!   currently carries separators and a currency symbol only; localized month
//!   names are a documented gap.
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

fn parse_code(code: &str) -> Result<Vec<Section>, FormatError> {
    if code.is_empty() {
        return Err(FormatError::EmptyCode);
    }
    let chars: Vec<char> = code.chars().collect();
    let mut raw_sections: Vec<(Option<Condition>, Vec<Piece>)> = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut condition: Option<Condition> = None;
    let mut index = 0usize;
    let mut quoted = false;
    while index < chars.len() {
        let ch = chars[index];
        if quoted {
            if ch == '"' {
                quoted = false;
            } else {
                push_literal(&mut pieces, ch);
            }
            index += 1;
            continue;
        }
        match ch {
            ';' => {
                raw_sections.push((condition.take(), std::mem::take(&mut pieces)));
                if raw_sections.len() > MAX_FORMAT_SECTIONS {
                    return Err(FormatError::TooManySections);
                }
                index += 1;
            }
            '"' => {
                quoted = true;
                index += 1;
            }
            '\\' => {
                if let Some(next) = chars.get(index + 1) {
                    push_literal(&mut pieces, *next);
                    index += 2;
                } else {
                    push_literal(&mut pieces, '\\');
                    index += 1;
                }
            }
            '_' => {
                // Spacing token: approximate the width of the skipped character.
                if let Some(next) = chars.get(index + 1) {
                    let _ = next;
                    push_literal(&mut pieces, ' ');
                    index += 2;
                } else {
                    push_literal(&mut pieces, '_');
                    index += 1;
                }
            }
            '*' => {
                // Fill token: without a column width, emit the fill character
                // once (documented approximation).
                if let Some(next) = chars.get(index + 1) {
                    push_literal(&mut pieces, *next);
                    index += 2;
                } else {
                    push_literal(&mut pieces, '*');
                    index += 1;
                }
            }
            '[' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end >= chars.len() {
                    return Err(FormatError::UnterminatedBracket);
                }
                let content: String = chars[index + 1..end].iter().collect();
                if let Some(parsed) = parse_condition(&content)? {
                    if condition.replace(parsed).is_some() {
                        return Err(FormatError::InvalidCondition);
                    }
                } else if let Some(unit) = parse_elapsed(&content) {
                    pieces.push(Piece::Elapsed(elapsed_width(&content), unit));
                } else if let Some(Some(symbol)) = parse_currency_bracket(&content) {
                    push_literal(&mut pieces, symbol);
                } else if parse_currency_bracket(&content).is_some() {
                    // Locale-only currency bracket, for example `[$-409]`.
                } else {
                    // Colors, locale identifiers, DBNum, and unknown metadata are
                    // accepted and ignored for text output.
                }
                index = end + 1;
            }
            '@' => {
                pieces.push(Piece::At);
                index += 1;
            }
            '0' => {
                pieces.push(Piece::Digit(DigitKind::Zero));
                index += 1;
            }
            '#' => {
                pieces.push(Piece::Digit(DigitKind::Hash));
                index += 1;
            }
            '?' => {
                pieces.push(Piece::Digit(DigitKind::Question));
                index += 1;
            }
            '.' => {
                pieces.push(Piece::Decimal);
                index += 1;
            }
            ',' => {
                pieces.push(Piece::Comma);
                index += 1;
            }
            '%' => {
                pieces.push(Piece::Percent);
                index += 1;
            }
            '/' => {
                pieces.push(Piece::Slash);
                index += 1;
            }
            'A' | 'a' => {
                if let Some((style, consumed)) = parse_ampm(&chars[index..]) {
                    pieces.push(Piece::AmPm(style));
                    index += consumed;
                } else {
                    push_literal(&mut pieces, ch);
                    index += 1;
                }
            }
            'G' | 'g' => {
                if matches_word(&chars[index..], "General") {
                    pieces.push(Piece::General);
                    index += "General".chars().count();
                } else {
                    push_literal(&mut pieces, ch);
                    index += 1;
                }
            }
            'E' | 'e' => {
                if let Some((piece, consumed)) = parse_exponent(&chars[index..]) {
                    pieces.push(piece);
                    index += consumed;
                } else {
                    push_literal(&mut pieces, ch);
                    index += 1;
                }
            }
            _ if ch.eq_ignore_ascii_case(&'y') => {
                let (count, consumed) = run_length(&chars[index..], 'y');
                pieces.push(Piece::Date(DatePart::Year(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'m') => {
                let (count, consumed) = run_length(&chars[index..], 'm');
                pieces.push(Piece::Date(DatePart::Month(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'d') => {
                let (count, consumed) = run_length(&chars[index..], 'd');
                pieces.push(Piece::Date(DatePart::Day(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'h') => {
                let (count, consumed) = run_length(&chars[index..], 'h');
                pieces.push(Piece::Date(DatePart::Hour(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'s') => {
                let (count, consumed) = run_length(&chars[index..], 's');
                pieces.push(Piece::Date(DatePart::Second(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'n') => {
                let (count, consumed) = run_length(&chars[index..], 'n');
                pieces.push(Piece::Date(DatePart::Minute(count)));
                index += consumed;
            }
            ' ' => {
                push_literal(&mut pieces, ' ');
                index += 1;
            }
            _ => {
                push_literal(&mut pieces, ch);
                index += 1;
            }
        }
    }
    if quoted {
        return Err(FormatError::UnterminatedQuote);
    }
    raw_sections.push((condition, pieces));
    if raw_sections.len() > MAX_FORMAT_SECTIONS {
        return Err(FormatError::TooManySections);
    }
    if raw_sections.is_empty() {
        return Err(FormatError::EmptyCode);
    }
    let mut sections = Vec::with_capacity(raw_sections.len());
    for (condition, pieces) in raw_sections {
        let pieces = classify_minutes(pieces)?;
        sections.push(Section { condition, pieces });
    }
    Ok(sections)
}

fn push_literal(pieces: &mut Vec<Piece>, ch: char) {
    match pieces.last_mut() {
        Some(Piece::Literal(text)) => text.push(ch),
        _ => pieces.push(Piece::Literal(ch.to_string())),
    }
}

fn run_length(chars: &[char], needle: char) -> (usize, usize) {
    let mut count = 1usize;
    while count < chars.len() && chars[count].eq_ignore_ascii_case(&needle) {
        count += 1;
    }
    (count, count)
}

fn matches_word(chars: &[char], word: &str) -> bool {
    let word_chars: Vec<char> = word.chars().collect();
    chars.len() >= word_chars.len()
        && chars
            .iter()
            .zip(word_chars.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn parse_ampm(chars: &[char]) -> Option<(AmPmStyle, usize)> {
    let exact = |word: &str| {
        let word_chars: Vec<char> = word.chars().collect();
        chars.len() >= word_chars.len() && chars[..word_chars.len()] == word_chars[..]
    };
    for (text, style) in [
        ("AM/PM", AmPmStyle::AmPm),
        ("am/pm", AmPmStyle::LowerAmPm),
        ("A/P", AmPmStyle::Ap),
        ("a/p", AmPmStyle::LowerAp),
    ] {
        if exact(text) {
            return Some((style, text.chars().count()));
        }
    }
    for (text, style) in [("AM/PM", AmPmStyle::AmPm), ("A/P", AmPmStyle::Ap)] {
        if matches_word(chars, text) {
            return Some((style, text.chars().count()));
        }
    }
    None
}

fn parse_exponent(chars: &[char]) -> Option<(Piece, usize)> {
    let sign = match chars.get(1) {
        Some('+') => ExpSign::Plus,
        Some('-') => ExpSign::Minus,
        _ => return None,
    };
    let mut count = 0usize;
    let mut index = 2usize;
    while let Some(ch) = chars.get(index) {
        match ch {
            '0' | '#' | '?' => {
                count += 1;
                index += 1;
            }
            _ => break,
        }
    }
    if count == 0 {
        return None;
    }
    Some((
        Piece::Exponent {
            sign,
            digits: count,
        },
        index,
    ))
}

fn parse_condition(content: &str) -> Result<Option<Condition>, FormatError> {
    let trimmed = content.trim();
    let (op, rest) = if let Some(rest) = trimmed.strip_prefix(">=") {
        (ConditionOp::GreaterEqual, rest)
    } else if let Some(rest) = trimmed.strip_prefix("<=") {
        (ConditionOp::LessEqual, rest)
    } else if let Some(rest) = trimmed.strip_prefix("<>") {
        (ConditionOp::NotEqual, rest)
    } else if let Some(rest) = trimmed.strip_prefix('>') {
        (ConditionOp::Greater, rest)
    } else if let Some(rest) = trimmed.strip_prefix('<') {
        (ConditionOp::Less, rest)
    } else if let Some(rest) = trimmed.strip_prefix('=') {
        (ConditionOp::Equal, rest)
    } else {
        // Colors, locale ids, elapsed units and other bracket metadata are not
        // conditions.
        return Ok(None);
    };
    let value = rest
        .trim()
        .parse::<f64>()
        .map_err(|_| FormatError::InvalidCondition)?;
    if !value.is_finite() {
        return Err(FormatError::InvalidCondition);
    }
    Ok(Some(Condition { op, value }))
}

fn parse_elapsed(content: &str) -> Option<ElapsedUnit> {
    let trimmed = content.trim();
    if trimmed.eq_ignore_ascii_case("h") || trimmed.eq_ignore_ascii_case("hh") {
        Some(ElapsedUnit::Hours)
    } else if trimmed.eq_ignore_ascii_case("m") || trimmed.eq_ignore_ascii_case("mm") {
        Some(ElapsedUnit::Minutes)
    } else if trimmed.eq_ignore_ascii_case("s") || trimmed.eq_ignore_ascii_case("ss") {
        Some(ElapsedUnit::Seconds)
    } else {
        None
    }
}

fn elapsed_width(content: &str) -> usize {
    content.trim().chars().count().max(1)
}

/// Parses `[$symbol-locale]` currency brackets.
///
/// Returns `None` for non-currency brackets and `Some(None)` for locale-only
/// identifiers such as `[$-409]`.
fn parse_currency_bracket(content: &str) -> Option<Option<char>> {
    let rest = content.strip_prefix('$')?;
    let symbol = rest.split('-').next().unwrap_or("");
    let mut chars = symbol.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(Some(ch)),
        (None, _) => Some(None),
        _ => Some(None),
    }
}

fn classify_minutes(pieces: Vec<Piece>) -> Result<Vec<Piece>, FormatError> {
    fn is_minute(pieces: &[Piece], index: usize) -> bool {
        // `m`/`mm` immediately after an hour token, or immediately before a
        // second token, is a minute. Other `m` tokens are months.
        let previous = pieces[..index].iter().rev().find_map(|piece| match piece {
            Piece::Date(part) => Some(*part),
            Piece::Elapsed(_, unit) => match unit {
                ElapsedUnit::Hours => Some(DatePart::Hour(1)),
                ElapsedUnit::Minutes => Some(DatePart::Minute(1)),
                ElapsedUnit::Seconds => Some(DatePart::Second(1)),
            },
            _ => None,
        });
        if matches!(previous, Some(DatePart::Hour(_))) {
            return true;
        }
        let next = pieces[index + 1..].iter().find_map(|piece| match piece {
            Piece::Date(part) => Some(*part),
            Piece::Elapsed(_, unit) => match unit {
                ElapsedUnit::Hours => Some(DatePart::Hour(1)),
                ElapsedUnit::Minutes => Some(DatePart::Minute(1)),
                ElapsedUnit::Seconds => Some(DatePart::Second(1)),
            },
            _ => None,
        });
        matches!(next, Some(DatePart::Second(_)))
    }

    let mut result = Vec::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Date(DatePart::Month(count)) if is_minute(&pieces, index) => {
                result.push(Piece::Date(DatePart::Minute(*count)));
            }
            other => result.push(other.clone()),
        }
    }
    Ok(result)
}

fn select_numeric_section(sections: &[Section], value: f64) -> Option<(&Section, f64, bool)> {
    let has_conditions = sections.iter().any(|section| section.condition.is_some());
    if has_conditions {
        if let Some(section) = sections.iter().find(|section| {
            section
                .condition
                .is_some_and(|condition| condition.matches(value))
        }) {
            return Some((section, value.abs(), false));
        }
        if let Some(section) = sections.iter().find(|section| section.condition.is_none()) {
            return Some((section, value.abs(), false));
        }
        return None;
    }
    match sections.len() {
        0 => None,
        1 => Some((&sections[0], value.abs(), value < 0.0)),
        2 => {
            if value < 0.0 {
                Some((&sections[1], value.abs(), false))
            } else {
                Some((&sections[0], value, false))
            }
        }
        _ => {
            if value > 0.0 {
                Some((&sections[0], value, false))
            } else if value < 0.0 {
                Some((&sections[1], value.abs(), false))
            } else {
                Some((&sections[2], 0.0, false))
            }
        }
    }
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
            Piece::Date(..) | Piece::Elapsed(..) | Piece::AmPm(_) => {}
            Piece::Slash => result.push('/'),
            Piece::At => {}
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

#[allow(clippy::too_many_arguments)]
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
            Piece::Comma => {}
            Piece::General => {}
            Piece::At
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
            Piece::At => result.push_str(text),
            Piece::Literal(literal) => result.push_str(literal),
            Piece::Decimal => result.push(locale.decimal_separator()),
            Piece::Percent => result.push('%'),
            Piece::Slash => result.push('/'),
            Piece::General => result.push_str(text),
            Piece::Digit(_) | Piece::Comma | Piece::Exponent { .. } => {}
            Piece::Date(..) | Piece::Elapsed(..) | Piece::AmPm(_) => {}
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
                        3 => month_name(parts.month, 3).to_owned(),
                        4 => month_name(parts.month, 4).to_owned(),
                        _ => month_name(parts.month, 5).to_owned(),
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
                        3 => weekday_name(parts.weekday_sun0, 3).to_owned(),
                        _ => weekday_name(parts.weekday_sun0, 4).to_owned(),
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
            Piece::Digit(_) | Piece::At | Piece::General => {}
            Piece::Exponent { .. } => {}
        }
    }
    Ok(result)
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn month_name(month: u8, width: usize) -> &'static str {
    let name = MONTHS
        .get(usize::from(month.saturating_sub(1)))
        .copied()
        .unwrap_or("");
    match width {
        3 => &name[..name.len().min(3)],
        5 => &name[..name.len().min(1)],
        _ => name,
    }
}

fn weekday_name(weekday_sun0: u8, width: usize) -> &'static str {
    let name = WEEKDAYS
        .get(usize::from(weekday_sun0))
        .copied()
        .unwrap_or("");
    if width == 3 {
        &name[..name.len().min(3)]
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(value: f64, code: &str) -> String {
        format_number_code(value, code, &Locale::en_us(), DateSystem::Date1900)
            .expect("format succeeds")
    }

    fn number_with(value: f64, code: &str, locale: &Locale) -> String {
        format_number_code(value, code, locale, DateSystem::Date1900).expect("format succeeds")
    }

    fn text(value: &str, code: &str) -> String {
        format_text_code(code, value, &Locale::en_us())
    }

    #[test]
    fn general_tokens_and_plain_numbers() {
        assert_eq!(number(1234.5678, "General"), "1234.5678");
        assert_eq!(number(12.0, "0"), "12");
        assert_eq!(number(12.0, "000"), "012");
        assert_eq!(number(-12.5, "0.0"), "-12.5");
        assert_eq!(number(0.0, "0.00"), "0.00");
    }

    #[test]
    fn decimals_and_placeholders() {
        assert_eq!(number(1.2, "0.000"), "1.200");
        assert_eq!(number(1.2, "0.##"), "1.2");
        assert_eq!(number(1.2, "0.??"), "1.2 ");
        assert_eq!(number(1.234, "0.00"), "1.23");
        assert_eq!(number(1.235, "0.00"), "1.24");
        assert_eq!(number(-1.235, "0.00"), "-1.24");
        assert_eq!(number(2.5, "0"), "3");
        assert_eq!(number(3.5, "0"), "4");
    }

    #[test]
    fn grouping_and_scaling() {
        assert_eq!(number(1_234_567.0, "#,##0"), "1,234,567");
        assert_eq!(number(1_234_567.0, "#,##0,,"), "1");
        assert_eq!(number(1_234_567.0, "#,##0.0,,"), "1.2");
        assert_eq!(number(1234.0, "#,##0,\"K\""), "1K");
        assert_eq!(number(0.5, "#,##0"), "1");
        assert_eq!(number(999.0, "#,##0"), "999");
    }

    #[test]
    fn percentages() {
        assert_eq!(number(0.25, "0%"), "25%");
        assert_eq!(number(0.256, "0.0%"), "25.6%");
        assert_eq!(number(1.5, "0.00%%"), "15000.00%%");
    }

    #[test]
    fn scientific_notation() {
        assert_eq!(number(12345.0, "0.00E+00"), "1.23E+04");
        assert_eq!(number(0.000123, "0.00E+00"), "1.23E-04");
        assert_eq!(number(12345.0, "0.0E-0"), "1.2E4");
        assert_eq!(number(0.0, "0.00E+00"), "0.00E+00");
    }

    #[test]
    fn fractions() {
        assert_eq!(number(1.25, "# ?/?"), "1 1/4");
        assert_eq!(number(0.5, "# ?/?"), " 1/2");
        assert_eq!(number(1.25, "# ?/4"), "1 1/4");
        assert_eq!(number(2.75, "# ??/??"), "2  3/4");
        assert_eq!(number(0.333333, "?/?"), "1/3");
    }

    #[test]
    fn text_placeholder_and_literals() {
        assert_eq!(text("abc", "@"), "abc");
        assert_eq!(text("abc", "\"[\"@\"]\""), "[abc]");
        assert_eq!(number(5.0, "\"$\"0.00"), "$5.00");
        assert_eq!(number(5.0, "\\$0.00"), "$5.00");
        assert_eq!(number(5.0, "0.00_);(0.00)"), "5.00 ");
    }

    #[test]
    fn sections_and_conditions() {
        assert_eq!(number(5.0, "0;[Red]-0"), "5");
        assert_eq!(number(-5.0, "0;[Red]-0"), "-5");
        assert_eq!(number(-5.0, "0;(0)"), "(5)");
        assert_eq!(number(0.0, "0;-0;\"zero\""), "zero");
        assert_eq!(number(150.0, "[>100]\"big\"0;0"), "big150");
        assert_eq!(number(50.0, "[>100]\"big\"0;0"), "50");
        assert_eq!(number(-5.0, "[>100]\"big\";[<0]\"neg\"0;0"), "neg5");
        assert_eq!(text("x", "0;0;0;\"<\"@\">\""), "<x>");
    }

    #[test]
    fn date_and_time_tokens() {
        let serial = 44562.5; // 2022-01-01 12:00
        let system = DateSystem::Date1900;
        let format = |code: &str| {
            format_number_code(serial, code, &Locale::en_us(), system).expect("date format")
        };
        assert_eq!(format("yyyy-mm-dd"), "2022-01-01");
        assert_eq!(format("yy/m/d"), "22/1/1");
        assert_eq!(format("ddd, mmmm d, yyyy"), "Sat, January 1, 2022");
        assert_eq!(format("mmmmm"), "J");
        assert_eq!(format("h:mm:ss AM/PM"), "12:00:00 PM");
        assert_eq!(format("hh:mm"), "12:00");
        assert_eq!(format("h:mm A/P"), "12:00 P");
    }

    #[test]
    fn date_serial_zero_and_leap_day() {
        let system = DateSystem::Date1900;
        assert_eq!(
            format_number_code(0.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 0"),
            "1900-01-00"
        );
        assert_eq!(
            format_number_code(60.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 60"),
            "1900-02-29"
        );
        assert_eq!(
            format_number_code(59.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 59"),
            "1900-02-28"
        );
        assert_eq!(
            format_number_code(61.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 61"),
            "1900-03-01"
        );
    }

    #[test]
    fn date_system_1904() {
        let system = DateSystem::Date1904;
        assert_eq!(
            format_number_code(0.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("1904 serial"),
            "1904-01-01"
        );
        assert_eq!(
            format_number_code(59.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("1904 leap"),
            "1904-02-29"
        );
    }

    #[test]
    fn elapsed_time_tokens() {
        let system = DateSystem::Date1900;
        let format = |code: &str| {
            format_number_code(1.5, code, &Locale::en_us(), system).expect("elapsed format")
        };
        assert_eq!(format("[h]:mm"), "36:00");
        assert_eq!(format("[m]"), "2160");
        assert_eq!(format("[s]"), "129600");
    }

    #[test]
    fn localized_separators_and_currency_brackets() {
        let locale = Locale::new(',', Some('.'));
        assert_eq!(number_with(1234.5, "#,##0.00", &locale), "1.234,50");
        assert_eq!(number_with(12.5, "0.0", &locale), "12,5");
        assert_eq!(number_with(5.0, "[$€-407]0.00", &locale), "€5,00");
        assert_eq!(number_with(5.0, "[$$-409]0.00", &locale), "$5,00");
        assert_eq!(number_with(5.0, "[$-409]0.00", &locale), "5,00");
    }

    #[test]
    fn malformed_codes_return_errors() {
        assert_eq!(
            format_number_code(1.0, "\"", &Locale::en_us(), DateSystem::Date1900),
            Err(FormatError::UnterminatedQuote)
        );
        assert_eq!(
            format_number_code(1.0, "[", &Locale::en_us(), DateSystem::Date1900),
            Err(FormatError::UnterminatedBracket)
        );
        assert_eq!(
            format_number_code(1.0, "", &Locale::en_us(), DateSystem::Date1900),
            Err(FormatError::EmptyCode)
        );
        assert_eq!(
            format_number_code(1.0, "0;0;0;0;0", &Locale::en_us(), DateSystem::Date1900),
            Err(FormatError::TooManySections)
        );
        assert_eq!(
            format_number_code(-1.0, "yyyy", &Locale::en_us(), DateSystem::Date1900),
            Err(FormatError::DateOutOfRange)
        );
        assert_eq!(
            format_number_code(f64::NAN, "0", &Locale::en_us(), DateSystem::Date1900),
            Err(FormatError::NonFinite)
        );
    }

    #[test]
    fn is_date_format_detects_tokens() {
        assert!(is_date_format("yyyy-mm-dd"));
        assert!(is_date_format("h:mm AM/PM"));
        assert!(!is_date_format("0.00"));
        assert!(!is_date_format("# ?/?"));
        assert!(!is_date_format("\"day\"0"));
    }

    #[test]
    fn value_formatting_handles_text_and_bools() {
        let locale = Locale::en_us();
        assert_eq!(
            format_value_code(
                &Value::Text("x".to_owned()),
                "\"[\"@\"]\"",
                &locale,
                DateSystem::Date1900
            )
            .expect("text"),
            "[x]"
        );
        assert_eq!(
            format_value_code(
                &Value::Bool(true),
                "\"<\"@\">\"",
                &locale,
                DateSystem::Date1900
            )
            .expect("bool"),
            "<TRUE>"
        );
        assert_eq!(
            format_value_code(&Value::Number(3.0), "0.0", &locale, DateSystem::Date1900)
                .expect("number"),
            "3.0"
        );
    }
}
