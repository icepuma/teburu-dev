//! Excel-like coercions, numeric text parsing, and number formatting.
//!
//! # Coercion matrix (best-effort Excel behavior, no Excel oracle)
//!
//! Coercions operate on scalar runtime values; arrays/references are lifted or
//! dereferenced by the evaluator before scalar coercion. Error values propagate
//! unchanged.
//!
//! | Input | To number | To text | To bool |
//! |---|---|---|---|
//! | `Empty` | `0` | `""` | `false` |
//! | `Missing` | `0` | `""` | `false` |
//! | `Number(n)` | `n` | General text (15 significant digits) | `n != 0` |
//! | `Text(s)` | Locale numeric parse; failure `#VALUE!` | `s` (empty string stays `""`) | Case-insensitive `TRUE`/`FALSE`; else `#VALUE!` |
//! | `Bool(b)` | `1`/`0` | `"TRUE"`/`"FALSE"` | `b` |
//! | `Error(e)` | `#VALUE!`-style propagation of `e` | propagation of `e` | propagation of `e` |
//! | `Array`/`Reference`/`Lambda` | `#VALUE!` | `#VALUE!` | `#VALUE!` |
//!
//! Ambiguous Excel corners (locale currency/date text, full collation, and
//! empty-cell comparisons) are intentionally documented as best-effort. No real
//! Excel oracle is used in this slice; see the crate-level parity notes.
//!
//! # Precision and 15-digit policy
//!
//! Runtime numbers are finite IEEE-754 `f64` values. Arithmetic uses IEEE-754
//! operations and rejects non-finite results as `#NUM!`. Conversion to text and
//! `General` formatting use at most [`MAX_SIGNIFICANT_DIGITS`] (15) significant
//! decimal digits, matching Excel's documented 15-significant-digit input/display
//! envelope. Excel's internal 15-digit cleanup between individual arithmetic
//! operations is **not** emulated globally in this slice; results that depend on
//! it (for example binary rounding artifacts near decimal ties) are tracked as
//! unverified parity.
//!
//! # Numeric text parsing
//!
//! Parsing uses the injected [`Locale`] separators (default invariant `en-US`:
//! `.` decimal, `,` grouping; the built-in matrix also covers `de-DE`,
//! `fr-FR`, `es-ES`, and `ja-JP`). It accepts optional surrounding whitespace,
//! leading `+`/`-` or parenthesized negatives, common currency prefixes or
//! trailing suffixes (`$`, `€`, `£`, `¥`, or the injected locale symbol),
//! grouping separators when they form valid three-digit groups, a decimal
//! separator, scientific notation (`E`/`e`), and a trailing `%` (divided by
//! 100). Whitespace inside the number, `NaN`/`INF` tokens, and malformed
//! grouping are rejected with `#VALUE!`; finite overflow returns `#NUM!`.
mod width;
pub use width::{to_fullwidth, to_halfwidth};

use teburu_core::value::ExcelError;

use crate::value::Value;

/// Maximum significant decimal digits used for text conversion/General format.
pub const MAX_SIGNIFICANT_DIGITS: usize = 15;

/// Identifier for the documented built-in locale matrix.
///
/// Custom locales created with [`Locale::new`] use [`LocaleId::Custom`] and
/// inherit invariant English month/weekday names and month-first numeric date
/// order while honoring their injected separators and currency symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LocaleId {
    /// Invariant `en-US` defaults.
    EnUs,
    /// German (`de-DE`) defaults.
    DeDe,
    /// French (`fr-FR`) defaults.
    FrFr,
    /// Spanish (`es-ES`) defaults.
    EsEs,
    /// Japanese (`ja-JP`) defaults.
    JaJp,
    /// Caller-supplied separators via [`Locale::new`].
    Custom,
}

impl LocaleId {
    /// Returns the stable locale tag.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::DeDe => "de-DE",
            Self::FrFr => "fr-FR",
            Self::EsEs => "es-ES",
            Self::JaJp => "ja-JP",
            Self::Custom => "custom",
        }
    }

    /// Returns the numeric date token order for ambiguous `dd/mm/yyyy` text.
    #[must_use]
    pub const fn date_order(self) -> DateOrder {
        match self {
            Self::EnUs | Self::Custom => DateOrder::MonthDayYear,
            Self::DeDe | Self::FrFr | Self::EsEs => DateOrder::DayMonthYear,
            Self::JaJp => DateOrder::YearMonthDay,
        }
    }
}

/// Date component order used when parsing ambiguous numeric date text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DateOrder {
    /// `yyyy/mm/dd` (ISO four-digit years are always recognized first).
    YearMonthDay,
    /// `mm/dd/yyyy` (`en-US` default).
    MonthDayYear,
    /// `dd/mm/yyyy` or `dd.mm.yyyy` (`de-DE`, `fr-FR`, `es-ES`).
    DayMonthYear,
}

/// Locale-dependent separators, currency symbol, and culture names injected
/// through the calc environment.
///
/// The default/invariant locale is `en-US`: `.` decimal and `,` grouping.
/// Formula syntax itself is always invariant (comma argument separators, period
/// decimal) as stored in OOXML; locale affects text-to-number coercion,
/// number-to-text formatting, date-text parsing/names, and criteria numeric
/// parsing.
///
/// The built-in matrix covers `en-US`, `de-DE`, `fr-FR`, `es-ES`, and `ja-JP`.
/// Expected behavior follows documented locale separator/currency/date-name
/// conventions; no host locale is ever consulted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Locale {
    decimal_separator: char,
    grouping_separator: Option<char>,
    currency_symbol: char,
    id: LocaleId,
}

const EN_MONTHS: [&str; 12] = [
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
const EN_MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const EN_MONTHS_NARROW: [&str; 12] = ["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];
const EN_WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const EN_WEEKDAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const DE_MONTHS: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];
const DE_MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
];
const DE_MONTHS_NARROW: [&str; 12] = ["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];
const DE_WEEKDAYS: [&str; 7] = [
    "Sonntag",
    "Montag",
    "Dienstag",
    "Mittwoch",
    "Donnerstag",
    "Freitag",
    "Samstag",
];
const DE_WEEKDAYS_SHORT: [&str; 7] = ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"];

const FR_MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
const FR_MONTHS_SHORT: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];
const FR_MONTHS_NARROW: [&str; 12] = ["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];
const FR_WEEKDAYS: [&str; 7] = [
    "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
];
const FR_WEEKDAYS_SHORT: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];

const ES_MONTHS: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];
const ES_MONTHS_SHORT: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];
const ES_MONTHS_NARROW: [&str; 12] = ["E", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];
const ES_WEEKDAYS: [&str; 7] = [
    "domingo",
    "lunes",
    "martes",
    "miércoles",
    "jueves",
    "viernes",
    "sábado",
];
const ES_WEEKDAYS_SHORT: [&str; 7] = ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"];

const JA_MONTHS: [&str; 12] = [
    "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
];
const JA_MONTHS_NARROW: [&str; 12] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12",
];
const JA_WEEKDAYS: [&str; 7] = [
    "日曜日",
    "月曜日",
    "火曜日",
    "水曜日",
    "木曜日",
    "金曜日",
    "土曜日",
];
const JA_WEEKDAYS_SHORT: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];

impl Locale {
    /// Returns the default invariant `en-US` locale (`.` decimal, `,` grouping).
    #[must_use]
    pub const fn en_us() -> Self {
        Self {
            decimal_separator: '.',
            grouping_separator: Some(','),
            currency_symbol: '$',
            id: LocaleId::EnUs,
        }
    }

    /// Returns the default invariant locale (alias for [`Locale::en_us`]).
    #[must_use]
    pub const fn invariant() -> Self {
        Self::en_us()
    }

    /// Returns the `de-DE` locale (`,` decimal, `.` grouping, `€` currency).
    #[must_use]
    pub const fn de_de() -> Self {
        Self {
            decimal_separator: ',',
            grouping_separator: Some('.'),
            currency_symbol: '€',
            id: LocaleId::DeDe,
        }
    }

    /// Returns the `fr-FR` locale (`,` decimal, space grouping, `€` currency).
    #[must_use]
    pub const fn fr_fr() -> Self {
        Self {
            decimal_separator: ',',
            grouping_separator: Some(' '),
            currency_symbol: '€',
            id: LocaleId::FrFr,
        }
    }

    /// Returns the `es-ES` locale (`,` decimal, `.` grouping, `€` currency).
    #[must_use]
    pub const fn es_es() -> Self {
        Self {
            decimal_separator: ',',
            grouping_separator: Some('.'),
            currency_symbol: '€',
            id: LocaleId::EsEs,
        }
    }

    /// Returns the `ja-JP` locale (`.` decimal, `,` grouping, `¥` currency).
    #[must_use]
    pub const fn ja_jp() -> Self {
        Self {
            decimal_separator: '.',
            grouping_separator: Some(','),
            currency_symbol: '¥',
            id: LocaleId::JaJp,
        }
    }

    /// Creates a locale with the given decimal and grouping separators.
    ///
    /// If `decimal_separator == grouping_separator`, grouping is ignored during
    /// parsing and the separator is treated only as the decimal separator.
    #[must_use]
    pub const fn new(decimal_separator: char, grouping_separator: Option<char>) -> Self {
        Self {
            decimal_separator,
            grouping_separator,
            currency_symbol: '$',
            id: LocaleId::Custom,
        }
    }

    /// Returns a copy of this locale with a different currency symbol.
    #[must_use]
    pub const fn with_currency_symbol(mut self, symbol: char) -> Self {
        self.currency_symbol = symbol;
        self
    }

    /// Returns the decimal separator character.
    #[must_use]
    pub const fn decimal_separator(&self) -> char {
        self.decimal_separator
    }

    /// Returns the grouping separator character, if any.
    #[must_use]
    pub const fn grouping_separator(&self) -> Option<char> {
        self.grouping_separator
    }

    /// Returns the currency symbol used by `DOLLAR` and currency literals.
    #[must_use]
    pub const fn currency_symbol(&self) -> char {
        self.currency_symbol
    }

    /// Returns the locale identifier/name.
    #[must_use]
    pub const fn id(&self) -> LocaleId {
        self.id
    }

    /// Returns the stable locale tag (for example `"de-DE"` or `"custom"`).
    #[must_use]
    pub const fn tag(&self) -> &'static str {
        self.id.tag()
    }

    /// Returns the numeric date component order for this locale.
    #[must_use]
    pub const fn date_order(&self) -> DateOrder {
        self.id.date_order()
    }

    /// Returns a localized month name (`month` is 1-based; `width` mirrors
    /// format tokens: 3 = short, 4 = long, other/5 = narrow).
    #[must_use]
    pub fn month_name(&self, month: u8, width: usize) -> &'static str {
        let index = usize::from(month.saturating_sub(1));
        match self.id {
            LocaleId::EnUs | LocaleId::Custom => match width {
                3 => EN_MONTHS_SHORT.get(index).copied().unwrap_or(""),
                5 => EN_MONTHS_NARROW.get(index).copied().unwrap_or(""),
                _ => EN_MONTHS.get(index).copied().unwrap_or(""),
            },
            LocaleId::DeDe => match width {
                3 => DE_MONTHS_SHORT.get(index).copied().unwrap_or(""),
                5 => DE_MONTHS_NARROW.get(index).copied().unwrap_or(""),
                _ => DE_MONTHS.get(index).copied().unwrap_or(""),
            },
            LocaleId::FrFr => match width {
                3 => FR_MONTHS_SHORT.get(index).copied().unwrap_or(""),
                5 => FR_MONTHS_NARROW.get(index).copied().unwrap_or(""),
                _ => FR_MONTHS.get(index).copied().unwrap_or(""),
            },
            LocaleId::EsEs => match width {
                3 => ES_MONTHS_SHORT.get(index).copied().unwrap_or(""),
                5 => ES_MONTHS_NARROW.get(index).copied().unwrap_or(""),
                _ => ES_MONTHS.get(index).copied().unwrap_or(""),
            },
            LocaleId::JaJp => match width {
                5 => JA_MONTHS_NARROW.get(index).copied().unwrap_or(""),
                _ => JA_MONTHS.get(index).copied().unwrap_or(""),
            },
        }
    }

    /// Returns a localized weekday name (`weekday_sun0` is 0=Sunday; width 3
    /// selects the short name, otherwise the full name).
    #[must_use]
    pub fn weekday_name(&self, weekday_sun0: u8, width: usize) -> &'static str {
        let index = usize::from(weekday_sun0 % 7);
        match self.id {
            LocaleId::EnUs | LocaleId::Custom => {
                if width == 3 {
                    EN_WEEKDAYS_SHORT.get(index).copied().unwrap_or("")
                } else {
                    EN_WEEKDAYS.get(index).copied().unwrap_or("")
                }
            }
            LocaleId::DeDe => {
                if width == 3 {
                    DE_WEEKDAYS_SHORT.get(index).copied().unwrap_or("")
                } else {
                    DE_WEEKDAYS.get(index).copied().unwrap_or("")
                }
            }
            LocaleId::FrFr => {
                if width == 3 {
                    FR_WEEKDAYS_SHORT.get(index).copied().unwrap_or("")
                } else {
                    FR_WEEKDAYS.get(index).copied().unwrap_or("")
                }
            }
            LocaleId::EsEs => {
                if width == 3 {
                    ES_WEEKDAYS_SHORT.get(index).copied().unwrap_or("")
                } else {
                    ES_WEEKDAYS.get(index).copied().unwrap_or("")
                }
            }
            LocaleId::JaJp => {
                if width == 3 {
                    JA_WEEKDAYS_SHORT.get(index).copied().unwrap_or("")
                } else {
                    JA_WEEKDAYS.get(index).copied().unwrap_or("")
                }
            }
        }
    }

    /// Resolves a localized (or invariant English) month name to 1..=12.
    #[must_use]
    pub fn month_from_name(&self, name: &str) -> Option<u8> {
        let needle = name.trim().trim_end_matches('.').to_lowercase();
        if needle.is_empty() {
            return None;
        }
        for month in 1..=12u8 {
            for width in [3usize, 4, 5] {
                let localized = self.month_name(month, width);
                if !localized.is_empty()
                    && localized
                        .trim_end_matches('.')
                        .to_lowercase()
                        .starts_with(&needle)
                    && (needle.chars().count() >= 3 || localized.to_lowercase() == needle)
                {
                    return Some(month);
                }
                let english = Locale::en_us().month_name(month, width);
                if !english.is_empty()
                    && english
                        .trim_end_matches('.')
                        .to_lowercase()
                        .starts_with(&needle)
                    && (needle.chars().count() >= 3 || english.to_lowercase() == needle)
                {
                    return Some(month);
                }
            }
        }
        // Exact full-name match first (handles short prefixes such as "mai").
        for month in 1..=12u8 {
            for locale in [self.clone(), Locale::en_us()] {
                for width in [3usize, 4, 5] {
                    if locale
                        .month_name(month, width)
                        .trim_end_matches('.')
                        .to_lowercase()
                        == needle
                    {
                        return Some(month);
                    }
                }
            }
        }
        None
    }

    /// Converts text to uppercase using deterministic Unicode mappings (not
    /// host locale/title-case state).
    #[must_use]
    pub fn upper(&self, text: &str) -> String {
        text.to_uppercase()
    }

    /// Converts text to lowercase using deterministic Unicode mappings.
    #[must_use]
    pub fn lower(&self, text: &str) -> String {
        text.to_lowercase()
    }

    /// Converts text to title case using deterministic Unicode mappings.
    #[must_use]
    pub fn proper(&self, text: &str) -> String {
        let mut result = String::with_capacity(text.len());
        let mut new_word = true;
        for ch in text.chars() {
            if ch.is_alphabetic() {
                if new_word {
                    for upper in ch.to_uppercase() {
                        result.push(upper);
                    }
                } else {
                    for lower in ch.to_lowercase() {
                        result.push(lower);
                    }
                }
                new_word = false;
            } else {
                result.push(ch);
                new_word = true;
            }
        }
        result
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self::en_us()
    }
}

/// Coerces a scalar value to a finite `f64` using the supplied locale.
///
/// See the [module documentation](self) for the coercion matrix.
///
/// # Errors
///
/// Returns the contained error for error values, `#VALUE!` for failed
/// conversions, and `#NUM!` for finite-overflow numeric text.
pub fn coerce_to_number(value: &Value, locale: &Locale) -> Result<f64, ExcelError> {
    match value {
        Value::Empty | Value::Missing => Ok(0.0),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(*number)
            } else {
                Err(ExcelError::Num)
            }
        }
        Value::Text(text) => parse_number_text(text, locale),
        Value::Bool(boolean) => Ok(if *boolean { 1.0 } else { 0.0 }),
        Value::Error(error) => Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

/// Coerces a scalar value to text.
///
/// Empty/empty-string distinctions are preserved: `Empty` becomes `""`, while
/// `Text("")` stays `""`; callers that need to distinguish blank from empty text
/// inspect the value before coercion.
///
/// # Errors
///
/// Propagates error values and returns `#VALUE!` for arrays/references/lambdas.
pub fn coerce_to_text(value: &Value, locale: &Locale) -> Result<String, ExcelError> {
    match value {
        Value::Empty | Value::Missing => Ok(String::new()),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(format_number_general(*number, locale))
            } else {
                Err(ExcelError::Num)
            }
        }
        Value::Text(text) => Ok(text.clone()),
        Value::Bool(true) => Ok("TRUE".to_owned()),
        Value::Bool(false) => Ok("FALSE".to_owned()),
        Value::Error(error) => Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

/// Coerces a scalar value to a boolean.
///
/// # Errors
///
/// Propagates error values and returns `#VALUE!` for text other than
/// case-insensitive `TRUE`/`FALSE` or for non-scalar values.
pub fn coerce_to_bool(value: &Value) -> Result<bool, ExcelError> {
    match value {
        Value::Empty | Value::Missing => Ok(false),
        Value::Number(number) => Ok(*number != 0.0),
        Value::Text(text) => {
            if text.trim().eq_ignore_ascii_case("TRUE") {
                Ok(true)
            } else if text.trim().eq_ignore_ascii_case("FALSE") {
                Ok(false)
            } else {
                Err(ExcelError::Value)
            }
        }
        Value::Bool(boolean) => Ok(*boolean),
        Value::Error(error) => Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

/// Formats a finite number like Excel `General`, using at most 15 significant
/// digits and the locale's decimal separator.
///
/// Scientific notation is used for magnitudes `>= 1e11` or `< 1e-4` (matching
/// the documented Excel General threshold approximately; exact column-width
/// dependent display is out of scope for formula semantics). Non-finite inputs
/// are outside the value invariant and are rendered as their canonical names.
#[must_use]
pub fn format_number_general(value: f64, locale: &Locale) -> String {
    if value.is_nan() {
        return "#NUM!".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_positive() {
            "Infinity".to_owned()
        } else {
            "-Infinity".to_owned()
        };
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let exponent = value.abs().log10().floor() as i32;
    if !(-4..=10).contains(&exponent) {
        let scientific = format!("{value:.14e}");
        let Some((mantissa, exp_part)) = scientific.split_once('e') else {
            return scientific.replace('.', &locale.decimal_separator.to_string());
        };
        let mantissa = trim_decimal_zeros(mantissa);
        let exponent_value: i32 = exp_part.parse().unwrap_or(0);
        let sign = if exponent_value < 0 { '-' } else { '+' };
        let padded = format!("{mantissa}E{sign}{:02}", exponent_value.abs());
        padded.replace('.', &locale.decimal_separator.to_string())
    } else {
        let decimals = usize::try_from(MAX_SIGNIFICANT_DIGITS as i32 - 1 - exponent).unwrap_or(0);
        let fixed = format!("{value:.decimals$}");
        let trimmed = trim_decimal_zeros(&fixed);
        trimmed.replace('.', &locale.decimal_separator.to_string())
    }
}

fn trim_decimal_zeros(text: &str) -> String {
    if !text.contains('.') {
        return text.to_owned();
    }
    let trimmed = text.trim_end_matches('0');
    let trimmed = trimmed.strip_suffix('.').unwrap_or(trimmed);
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn is_currency(ch: char) -> bool {
    matches!(ch, '$' | '€' | '£' | '¥')
}

/// Parses numeric text using the injected locale separators.
///
/// Empty/whitespace-only text, embedded whitespace, malformed grouping, or
/// non-numeric text return `#VALUE!`. Finite overflow returns `#NUM!`.
///
/// # Errors
///
/// See above; only [`ExcelError::Value`] and [`ExcelError::Num`] are returned.
pub fn parse_number_text(text: &str, locale: &Locale) -> Result<f64, ExcelError> {
    parse_number_text_with_separators(
        text,
        locale.decimal_separator(),
        locale.grouping_separator(),
        locale.currency_symbol(),
    )
}

/// Parses numeric text with explicit separators and currency symbol.
///
/// This is the shared implementation behind [`parse_number_text`] and
/// `NUMBERVALUE`. Empty/whitespace-only text is `#VALUE!`; callers that treat
/// empty text as zero (for example `NUMBERVALUE`) handle that before calling.
///
/// # Errors
///
/// Returns `#VALUE!` for malformed text and `#NUM!` for finite overflow.
pub fn parse_number_text_with_separators(
    text: &str,
    decimal: char,
    grouping: Option<char>,
    currency_symbol: char,
) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::Value);
    }
    let (mut body, mut negative) = if let Some(inner) = trimmed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        (inner.trim(), true)
    } else {
        (trimmed, false)
    };
    if let Some(rest) = body.strip_prefix('-') {
        negative = !negative;
        body = rest.trim_start();
    } else if let Some(rest) = body.strip_prefix('+') {
        body = rest.trim_start();
    }
    body = body.trim_end();
    let mut percent_count = 0usize;
    while let Some(rest) = body.strip_suffix('%') {
        percent_count += 1;
        body = rest.trim_end();
        if percent_count > 2 {
            return Err(ExcelError::Value);
        }
    }
    if let Some(rest) = body.strip_prefix('-') {
        negative = !negative;
        body = rest.trim_start();
    } else if let Some(rest) = body.strip_prefix('+') {
        body = rest.trim_start();
    }
    if let Some(first) = body.chars().next()
        && (is_currency(first) || first == currency_symbol)
    {
        body = &body[first.len_utf8()..];
    }
    if let Some(rest) = body.strip_prefix('-') {
        negative = !negative;
        body = rest.trim_start();
    } else if let Some(rest) = body.strip_prefix('+') {
        body = rest.trim_start();
    }
    body = body.trim();
    if let Some(last) = body.chars().last()
        && (is_currency(last) || last == currency_symbol)
    {
        body = body[..body.len() - last.len_utf8()].trim_end();
    }
    if body.is_empty() {
        return Err(ExcelError::Value);
    }
    let grouping = grouping.filter(|separator| *separator != decimal);

    let mut integer_part = String::new();
    let mut fraction_part = String::new();
    let mut exponent_part: Option<String> = None;
    let mut seen_decimal = false;
    let mut seen_exponent = false;
    for ch in body.chars() {
        if Some(ch) == grouping {
            if seen_decimal || seen_exponent || integer_part.is_empty() {
                return Err(ExcelError::Value);
            }
            integer_part.push(',');
            continue;
        }
        if ch.is_whitespace() {
            return Err(ExcelError::Value);
        }
        if seen_exponent {
            let Some(exp) = exponent_part.as_mut() else {
                return Err(ExcelError::Value);
            };
            if ch.is_ascii_digit() || ((ch == '+' || ch == '-') && exp.is_empty()) {
                exp.push(ch);
                continue;
            }
            return Err(ExcelError::Value);
        }
        if ch == 'e' || ch == 'E' {
            if integer_part.is_empty() && fraction_part.is_empty() {
                return Err(ExcelError::Value);
            }
            seen_exponent = true;
            exponent_part = Some(String::new());
            continue;
        }
        if ch == decimal {
            if seen_decimal {
                return Err(ExcelError::Value);
            }
            seen_decimal = true;
            continue;
        }
        if !ch.is_ascii_digit() {
            return Err(ExcelError::Value);
        }
        if seen_decimal {
            fraction_part.push(ch);
        } else {
            integer_part.push(ch);
        }
    }
    if integer_part.is_empty() && fraction_part.is_empty() {
        return Err(ExcelError::Value);
    }
    let integer_digits = if grouping.is_some() {
        validate_grouping(&integer_part)?
    } else {
        if integer_part.contains(',') {
            return Err(ExcelError::Value);
        }
        integer_part
    };
    if let Some(exp) = exponent_part.as_ref() {
        let digits = exp.strip_prefix(['+', '-']).unwrap_or(exp.as_str());
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ExcelError::Value);
        }
    }
    let mut normalized = String::new();
    if negative {
        normalized.push('-');
    }
    if integer_digits.is_empty() {
        normalized.push('0');
    } else {
        normalized.push_str(&integer_digits);
    }
    normalized.push('.');
    if fraction_part.is_empty() {
        normalized.push('0');
    } else {
        normalized.push_str(&fraction_part);
    }
    if let Some(exp) = exponent_part {
        normalized.push('e');
        normalized.push_str(&exp);
    }
    let parsed = normalized.parse::<f64>().map_err(|_| ExcelError::Value)?;
    if !parsed.is_finite() {
        return Err(ExcelError::Num);
    }
    let mut result = parsed;
    if percent_count == 1 {
        result /= 100.0;
    } else if percent_count == 2 {
        result /= 10_000.0;
    }
    if !result.is_finite() {
        return Err(ExcelError::Num);
    }
    Ok(result)
}

fn validate_grouping(integer_part: &str) -> Result<String, ExcelError> {
    if integer_part.is_empty() {
        return Err(ExcelError::Value);
    }
    let groups: Vec<&str> = integer_part.split(',').collect();
    if groups.iter().any(|group| group.is_empty()) {
        return Err(ExcelError::Value);
    }
    if groups.len() == 1 {
        return Ok(integer_part.to_owned());
    }
    let Some((first, rest)) = groups.split_first() else {
        return Err(ExcelError::Value);
    };
    if first.is_empty() || first.len() > 3 {
        return Err(ExcelError::Value);
    }
    if rest.iter().any(|group| group.len() != 3) {
        return Err(ExcelError::Value);
    }
    let mut joined = String::with_capacity(integer_part.len());
    joined.push_str(first);
    for group in rest {
        joined.push_str(group);
    }
    Ok(joined)
}
