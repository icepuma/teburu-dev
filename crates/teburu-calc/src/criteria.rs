//! Shared criteria matching for `*IF`/`*IFS` functions and lookup wildcards.
//!
//! Criteria parse a leading comparison operator (`=`, `<>`, `<`, `>`, `<=`,
//! `>=`), boolean/numeric literals, or text with `*`/`?` wildcards and `~`
//! escapes. Text matching is case-insensitive. `""`/`"="` match blank cells or
//! empty text; `"<>"` matches non-blank values. This is a best-effort subset of
//! documented Excel criteria behavior; wildcard and error-cell corners are
//! tracked as unverified parity where ambiguous.

use std::cmp::Ordering;

use teburu_core::value::{CellValue, ExcelError};

use crate::coerce::{Locale, parse_number_text};
use crate::value::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CriteriaOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

#[derive(Debug, Clone)]
enum CriteriaTarget {
    Number(f64),
    Text {
        text: String,
        wildcard: Option<WildcardPattern>,
    },
    Bool(bool),
    Blank,
    NonBlank,
}

#[derive(Clone, Copy)]
enum CellValRef<'a> {
    Empty,
    Number(f64),
    Text(&'a str),
    Bool(bool),
    Error,
}

/// Parsed criteria matcher reusable across `SUMIF`/`SUMIFS` and future `*IFS`
/// functions.
#[derive(Debug, Clone)]
pub struct Criteria {
    op: CriteriaOp,
    target: CriteriaTarget,
}

impl Criteria {
    /// Parses a scalar criteria value using the active locale.
    ///
    /// # Errors
    ///
    /// Propagates error values and returns `#VALUE!` for non-scalar criteria.
    pub fn from_value(value: &Value, locale: &Locale) -> Result<Self, ExcelError> {
        match value {
            Value::Error(error) => Err(*error),
            Value::Number(number) => Ok(Self {
                op: CriteriaOp::Eq,
                target: CriteriaTarget::Number(*number),
            }),
            Value::Bool(boolean) => Ok(Self {
                op: CriteriaOp::Eq,
                target: CriteriaTarget::Bool(*boolean),
            }),
            Value::Empty | Value::Missing => Ok(Self {
                op: CriteriaOp::Eq,
                target: CriteriaTarget::Blank,
            }),
            Value::Text(text) => Self::from_text(text, locale),
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
        }
    }

    fn from_text(text: &str, locale: &Locale) -> Result<Self, ExcelError> {
        let (op, operand) = if let Some(rest) = text.strip_prefix(">=") {
            (CriteriaOp::Ge, rest)
        } else if let Some(rest) = text.strip_prefix("<=") {
            (CriteriaOp::Le, rest)
        } else if let Some(rest) = text.strip_prefix("<>") {
            (CriteriaOp::Ne, rest)
        } else if let Some(rest) = text.strip_prefix('>') {
            (CriteriaOp::Gt, rest)
        } else if let Some(rest) = text.strip_prefix('<') {
            (CriteriaOp::Lt, rest)
        } else if let Some(rest) = text.strip_prefix('=') {
            (CriteriaOp::Eq, rest)
        } else {
            (CriteriaOp::Eq, text)
        };
        if operand.is_empty() {
            return Ok(match op {
                CriteriaOp::Ne => Self {
                    op: CriteriaOp::Eq,
                    target: CriteriaTarget::NonBlank,
                },
                _ => Self {
                    op,
                    target: CriteriaTarget::Blank,
                },
            });
        }
        if operand.eq_ignore_ascii_case("TRUE") {
            return Ok(Self {
                op,
                target: CriteriaTarget::Bool(true),
            });
        }
        if operand.eq_ignore_ascii_case("FALSE") {
            return Ok(Self {
                op,
                target: CriteriaTarget::Bool(false),
            });
        }
        if let Ok(number) = parse_number_text(operand, locale) {
            return Ok(Self {
                op,
                target: CriteriaTarget::Number(number),
            });
        }
        let wildcard = (operand.contains('*') || operand.contains('?') || operand.contains('~'))
            .then(|| WildcardPattern::new(operand, false));
        Ok(Self {
            op,
            target: CriteriaTarget::Text {
                text: operand.to_owned(),
                wildcard,
            },
        })
    }

    /// Returns whether a runtime [`Value`] matches the criteria.
    #[must_use]
    pub fn matches(&self, value: &Value, locale: &Locale) -> bool {
        let val = match value {
            Value::Error(_) => CellValRef::Error,
            Value::Empty | Value::Missing => CellValRef::Empty,
            Value::Number(n) => CellValRef::Number(*n),
            Value::Text(s) => CellValRef::Text(s.as_str()),
            Value::Bool(b) => CellValRef::Bool(*b),
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => return false,
        };
        self.matches_ref(val, locale)
    }

    /// Returns whether a stored [`CellValue`] matches the criteria without
    /// allocating a runtime [`Value`].
    #[must_use]
    pub fn matches_cell_value(&self, value: &CellValue, locale: &Locale) -> bool {
        let val = match value {
            CellValue::Error(_) => CellValRef::Error,
            CellValue::Empty => CellValRef::Empty,
            CellValue::Number(n) => CellValRef::Number(*n),
            CellValue::Text(s) => CellValRef::Text(s.as_str()),
            CellValue::Bool(b) => CellValRef::Bool(*b),
        };
        self.matches_ref(val, locale)
    }

    fn matches_ref(&self, value: CellValRef<'_>, locale: &Locale) -> bool {
        // Error cells never satisfy ordinary equality/ordering criteria; they
        // do not match text wildcards either.
        if matches!(value, CellValRef::Error) {
            return false;
        }
        match self.op {
            CriteriaOp::Eq => self.matches_equal(value, locale),
            CriteriaOp::Ne => !self.matches_equal(value, locale),
            CriteriaOp::Lt | CriteriaOp::Gt | CriteriaOp::Le | CriteriaOp::Ge => {
                self.matches_ordered(value, locale)
            }
        }
    }

    /// Returns the scalar key when this criterion tests exact non-wildcard equality.
    #[must_use]
    pub fn exact_value(&self) -> Option<Value> {
        if self.op != CriteriaOp::Eq {
            return None;
        }
        match &self.target {
            CriteriaTarget::Number(number) => Some(Value::Number(*number)),
            CriteriaTarget::Bool(boolean) => Some(Value::Bool(*boolean)),
            CriteriaTarget::Blank => Some(Value::Empty),
            CriteriaTarget::Text {
                text,
                wildcard: None,
            } => Some(Value::Text(text.clone())),
            CriteriaTarget::Text {
                wildcard: Some(_), ..
            }
            | CriteriaTarget::NonBlank => None,
        }
    }

    fn matches_equal(&self, value: CellValRef<'_>, locale: &Locale) -> bool {
        match &self.target {
            CriteriaTarget::Blank => {
                matches!(value, CellValRef::Empty)
                    || matches!(value, CellValRef::Text(text) if text.is_empty())
            }
            CriteriaTarget::NonBlank => {
                !matches!(value, CellValRef::Empty)
                    && !matches!(value, CellValRef::Text(text) if text.is_empty())
            }
            CriteriaTarget::Number(number) => match value {
                CellValRef::Number(cell) => cell == *number,
                CellValRef::Text(text) => {
                    parse_number_text(text, locale).is_ok_and(|parsed| parsed == *number)
                }
                _ => false,
            },
            CriteriaTarget::Bool(boolean) => {
                matches!(value, CellValRef::Bool(cell) if cell == *boolean)
            }
            CriteriaTarget::Text { text, wildcard } => match value {
                CellValRef::Text(cell) => {
                    if let Some(pattern) = wildcard {
                        pattern.matches(cell)
                    } else if cell.is_ascii() && text.is_ascii() {
                        cell.eq_ignore_ascii_case(text)
                    } else {
                        cell.to_lowercase() == text.to_lowercase()
                    }
                }
                _ => false,
            },
        }
    }

    fn matches_ordered(&self, value: CellValRef<'_>, locale: &Locale) -> bool {
        let cell_number = match value {
            CellValRef::Number(number) => Some(number),
            CellValRef::Text(text) => parse_number_text(text, locale).ok(),
            CellValRef::Bool(boolean) => Some(if boolean { 1.0 } else { 0.0 }),
            _ => None,
        };
        match (&self.target, cell_number) {
            (CriteriaTarget::Number(target), Some(cell)) => {
                compare_ordering(self.op, cell, *target)
            }
            (CriteriaTarget::Blank, Some(cell)) => compare_ordering(self.op, cell, 0.0),
            _ => match (&self.target, value) {
                (CriteriaTarget::Text { text, .. }, CellValRef::Text(cell)) => {
                    compare_text_ordering(self.op, cell, text)
                }
                (CriteriaTarget::Bool(target), CellValRef::Bool(cell)) => {
                    let numeric = if cell { 1.0 } else { 0.0 };
                    let target_numeric = if *target { 1.0 } else { 0.0 };
                    compare_ordering(self.op, numeric, target_numeric)
                }
                _ => false,
            },
        }
    }
}

fn compare_ordering(op: CriteriaOp, left: f64, right: f64) -> bool {
    match op {
        CriteriaOp::Eq => left == right,
        CriteriaOp::Ne => left != right,
        CriteriaOp::Lt => left < right,
        CriteriaOp::Gt => left > right,
        CriteriaOp::Le => left <= right,
        CriteriaOp::Ge => left >= right,
    }
}

fn compare_text_ordering(op: CriteriaOp, left: &str, right: &str) -> bool {
    let ord = if left.is_ascii() && right.is_ascii() {
        left.bytes()
            .map(|b| b.to_ascii_lowercase())
            .cmp(right.bytes().map(|b| b.to_ascii_lowercase()))
    } else {
        left.to_lowercase().cmp(&right.to_lowercase())
    };
    match op {
        CriteriaOp::Eq => ord == Ordering::Equal,
        CriteriaOp::Ne => ord != Ordering::Equal,
        CriteriaOp::Lt => ord == Ordering::Less,
        CriteriaOp::Gt => ord == Ordering::Greater,
        CriteriaOp::Le => ord != Ordering::Greater,
        CriteriaOp::Ge => ord != Ordering::Less,
    }
}

/// Case-insensitive wildcard match with `*`, `?`, and `~` escapes.
#[must_use]
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    WildcardPattern::new(pattern, false).matches(text)
}

/// A reusable Excel wildcard pattern for repeated cell searches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WildcardPattern {
    chars: Vec<char>,
    case_sensitive: bool,
}

impl WildcardPattern {
    /// Compiles a pattern with `*`, `?`, and `~` escapes.
    #[must_use]
    pub fn new(pattern: &str, case_sensitive: bool) -> Self {
        Self {
            chars: search_chars(pattern, case_sensitive),
            case_sensitive,
        }
    }

    /// Matches the entire cell against this pattern.
    #[must_use]
    pub fn matches(&self, text: &str) -> bool {
        wildcard_match_chars(&self.chars, &search_chars(text, self.case_sensitive))
    }
}

fn search_chars(text: &str, case_sensitive: bool) -> Vec<char> {
    if case_sensitive {
        text.chars().collect()
    } else {
        text.to_lowercase().chars().collect()
    }
}

fn wildcard_match_chars(pattern: &[char], text: &[char]) -> bool {
    let mut p = 0usize;
    let mut t = 0usize;
    let mut star: Option<usize> = None;
    let mut star_text = 0usize;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '~' {
            if p + 1 < pattern.len() && pattern[p + 1] == text[t] {
                p += 2;
                t += 1;
                continue;
            }
        } else if p < pattern.len() && pattern[p] == '?' {
            p += 1;
            t += 1;
            continue;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            star_text = t;
            continue;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
            continue;
        }
        if let Some(star_index) = star {
            p = star_index + 1;
            star_text += 1;
            t = star_text;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}
