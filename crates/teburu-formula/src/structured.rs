//! Structured table reference AST, parser, and canonical printer.

use std::fmt;

use crate::brackets::scan_bracket_end;
use crate::error::{ParseError, ParseErrorKind};
use crate::span::Span;

/// A structured reference such as `Table1[Col]` or `[@Col]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredReference {
    /// Optional table name before the bracketed specifier.
    pub table: Option<String>,
    /// Bracketed specifier describing columns and special items.
    pub specifier: StructuredSpecifier,
}

/// A structured reference column name with escapes already decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredColumn {
    /// Decoded column header text.
    pub name: String,
}

impl StructuredColumn {
    /// Creates a column from decoded header text.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

/// One component of a compound `[[...],[...]]` structured specifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuredCompoundItem {
    /// A special item such as `[#Headers]`.
    Keyword(StructuredKeyword),
    /// A single column item such as `[Col]`.
    Column(StructuredColumn),
    /// A column range such as `[Col1]:[Col2]`.
    ColumnRange {
        /// First column in the range.
        start: StructuredColumn,
        /// Last column in the range.
        end: StructuredColumn,
    },
}

/// Special structured-reference item keywords.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StructuredKeyword {
    /// `#All`
    All,
    /// `#Data`
    Data,
    /// `#Headers`
    Headers,
    /// `#Totals`
    Totals,
    /// `#This Row` (or `#ThisRow`)
    ThisRow,
}

impl StructuredKeyword {
    /// Returns the canonical keyword spelling including `#`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "#All",
            Self::Data => "#Data",
            Self::Headers => "#Headers",
            Self::Totals => "#Totals",
            Self::ThisRow => "#This Row",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        if raw.eq_ignore_ascii_case("#ALL") {
            Some(Self::All)
        } else if raw.eq_ignore_ascii_case("#DATA") {
            Some(Self::Data)
        } else if raw.eq_ignore_ascii_case("#HEADERS") {
            Some(Self::Headers)
        } else if raw.eq_ignore_ascii_case("#TOTALS") {
            Some(Self::Totals)
        } else if raw.eq_ignore_ascii_case("#THIS ROW") || raw.eq_ignore_ascii_case("#THISROW") {
            Some(Self::ThisRow)
        } else {
            None
        }
    }
}

/// Parsed shape of a structured reference's bracket specifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuredSpecifier {
    /// A simple column specifier `[Col]`.
    Column(StructuredColumn),
    /// The `@` this-row shorthand: `[@]` or `[@Col]` / `[@[Col Name]]`.
    ThisRow(Option<StructuredColumn>),
    /// A standalone keyword specifier such as `[#Headers]`.
    Keyword(StructuredKeyword),
    /// A compound specifier such as `[[#Headers],[Col]]` or
    /// `[[Col1]:[Col2]]`.
    Compound(Vec<StructuredCompoundItem>),
}

impl StructuredReference {
    /// Parses a structured reference from text, e.g. `Table1[[#Headers],[Col]]`.
    ///
    /// Surrounding ASCII/Unicode whitespace is ignored. Errors carry byte spans
    /// relative to the passed text.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        parse_structured_reference(text)
    }

    /// Returns the canonical formula spelling of this reference.
    #[must_use]
    pub fn to_formula_text(&self) -> String {
        print_structured_reference(self)
    }
}

impl fmt::Display for StructuredReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&print_structured_reference(self))
    }
}

/// Parses a structured reference from text.
///
/// Accepts table-qualified references (`Table1[Col]`) and table-less forms
/// (`[@Col]`, `[#Headers]`) that are valid syntactically in table contexts.
pub fn parse_structured_reference(text: &str) -> Result<StructuredReference, ParseError> {
    let trimmed_start_len = text.len() - text.trim_start().len();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ParseError::new(
            ParseErrorKind::InvalidStructuredReference,
            "empty structured reference",
            Span::new(trimmed_start_len, trimmed_start_len),
        ));
    }
    parse_structured_internal(trimmed, trimmed_start_len)
}

/// Prints a structured reference in canonical Excel formula syntax.
#[must_use]
pub fn print_structured_reference(reference: &StructuredReference) -> String {
    let mut out = String::new();
    write_structured_reference(reference, &mut out);
    out
}

/// Writes a structured reference into `out`.
pub fn write_structured_reference(reference: &StructuredReference, out: &mut String) {
    if let Some(table) = &reference.table {
        out.push_str(table);
    }
    match &reference.specifier {
        StructuredSpecifier::Column(column) => {
            out.push('[');
            write_escaped_column(&column.name, out);
            out.push(']');
        }
        StructuredSpecifier::ThisRow(None) => out.push_str("[@]"),
        StructuredSpecifier::ThisRow(Some(column)) => {
            if column_directly_after_at(&column.name) {
                out.push_str("[@");
                write_escaped_column(&column.name, out);
                out.push(']');
            } else {
                out.push_str("[@[");
                write_escaped_column(&column.name, out);
                out.push_str("]]");
            }
        }
        StructuredSpecifier::Keyword(keyword) => {
            out.push('[');
            out.push_str(keyword.as_str());
            out.push(']');
        }
        StructuredSpecifier::Compound(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                match item {
                    StructuredCompoundItem::Keyword(keyword) => {
                        out.push('[');
                        out.push_str(keyword.as_str());
                        out.push(']');
                    }
                    StructuredCompoundItem::Column(column) => {
                        out.push('[');
                        write_escaped_column(&column.name, out);
                        out.push(']');
                    }
                    StructuredCompoundItem::ColumnRange { start, end } => {
                        out.push('[');
                        write_escaped_column(&start.name, out);
                        out.push_str("]:[");
                        write_escaped_column(&end.name, out);
                        out.push(']');
                    }
                }
            }
            out.push(']');
        }
    }
}

fn column_directly_after_at(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.')
}

fn write_escaped_column(name: &str, out: &mut String) {
    for ch in name.chars() {
        if matches!(ch, '[' | ']' | '#' | '\'' | '@') {
            out.push('\'');
        }
        out.push(ch);
    }
}

fn structured_error(
    message: impl Into<String>,
    start: usize,
    end: usize,
    base: usize,
) -> ParseError {
    ParseError::new(
        ParseErrorKind::InvalidStructuredReference,
        message,
        Span::new(base.saturating_add(start), base.saturating_add(end)),
    )
}

fn parse_structured_internal(input: &str, base: usize) -> Result<StructuredReference, ParseError> {
    let bracket_start = input.find('[').ok_or_else(|| {
        structured_error("structured reference is missing '['", 0, input.len(), base)
    })?;
    let table_text = &input[..bracket_start];
    let table = if table_text.is_empty() {
        None
    } else {
        validate_table_name(table_text, base)?;
        Some(table_text.to_string())
    };
    let bracket_part = &input[bracket_start..];
    let end = scan_bracket_end(bracket_part, 0).ok_or_else(|| {
        ParseError::new(
            ParseErrorKind::UnterminatedBracket,
            "unterminated '[' in structured reference",
            Span::new(base + bracket_start, base + input.len()),
        )
    })?;
    if end != bracket_part.len() {
        return Err(structured_error(
            "unexpected text after structured reference",
            bracket_start + end,
            input.len(),
            base,
        ));
    }
    let specifier = parse_bracket_specifier(bracket_part, base + bracket_start)?;
    Ok(StructuredReference { table, specifier })
}

fn validate_table_name(text: &str, base: usize) -> Result<(), ParseError> {
    let mut chars = text.chars();
    let first = chars
        .next()
        .ok_or_else(|| structured_error("empty table name", 0, 0, base))?;
    let valid_first = first.is_alphabetic() || first == '_' || first == '\\';
    let valid_rest = chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '\\'));
    if !valid_first || !valid_rest {
        return Err(structured_error(
            format!("invalid table name '{text}'"),
            0,
            text.len(),
            base,
        ));
    }
    Ok(())
}

fn parse_bracket_specifier(raw: &str, offset: usize) -> Result<StructuredSpecifier, ParseError> {
    debug_assert!(raw.len() >= 2 && raw.starts_with('[') && raw.ends_with(']'));
    let inner = &raw[1..raw.len() - 1];
    let inner_offset = offset + 1;
    if inner.is_empty() {
        return Err(structured_error(
            "empty structured reference specifier",
            offset,
            offset + raw.len(),
            0,
        ));
    }
    if inner.starts_with('@') {
        parse_this_row_shorthand(inner, inner_offset)
    } else if inner.starts_with('#') {
        let keyword = StructuredKeyword::parse(inner).ok_or_else(|| {
            structured_error(
                format!("unknown structured reference keyword '{inner}'"),
                inner_offset,
                inner_offset + inner.len(),
                0,
            )
        })?;
        Ok(StructuredSpecifier::Keyword(keyword))
    } else if inner.starts_with('[') {
        parse_compound(inner, inner_offset)
    } else {
        let name = decode_column(inner, inner_offset)?;
        if name.is_empty() {
            return Err(structured_error(
                "empty column name in structured reference",
                inner_offset,
                inner_offset + inner.len(),
                0,
            ));
        }
        Ok(StructuredSpecifier::Column(StructuredColumn { name }))
    }
}

fn parse_this_row_shorthand(inner: &str, offset: usize) -> Result<StructuredSpecifier, ParseError> {
    let rest = &inner[1..];
    let rest_offset = offset + 1;
    if rest.is_empty() {
        return Ok(StructuredSpecifier::ThisRow(None));
    }
    if rest.starts_with('[') {
        let end = scan_bracket_end(rest, 0).ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::UnterminatedBracket,
                "unterminated '[' in structured reference",
                Span::new(rest_offset, rest_offset + rest.len()),
            )
        })?;
        if end != rest.len() {
            return Err(structured_error(
                "unexpected text after this-row column specifier",
                rest_offset + end,
                rest_offset + rest.len(),
                0,
            ));
        }
        let column_raw = &rest[1..rest.len() - 1];
        if column_raw.starts_with('#') || column_raw.starts_with('[') {
            return Err(structured_error(
                "invalid column name in this-row specifier",
                rest_offset,
                rest_offset + rest.len(),
                0,
            ));
        }
        let name = decode_column(column_raw, rest_offset + 1)?;
        if name.is_empty() {
            return Err(structured_error(
                "empty column name in this-row specifier",
                rest_offset,
                rest_offset + rest.len(),
                0,
            ));
        }
        return Ok(StructuredSpecifier::ThisRow(Some(StructuredColumn {
            name,
        })));
    }
    let name = decode_column(rest, rest_offset)?;
    if name.is_empty() {
        return Err(structured_error(
            "empty column name in this-row specifier",
            rest_offset,
            rest_offset + rest.len(),
            0,
        ));
    }
    Ok(StructuredSpecifier::ThisRow(Some(StructuredColumn {
        name,
    })))
}

fn parse_compound(inner: &str, offset: usize) -> Result<StructuredSpecifier, ParseError> {
    let mut items = Vec::new();
    let mut pos = 0usize;
    let len = inner.len();
    loop {
        skip_ascii_spaces(inner, &mut pos);
        if pos >= len {
            return Err(structured_error(
                "expected structured reference item",
                offset + pos,
                offset + pos,
                0,
            ));
        }
        if !inner[pos..].starts_with('[') {
            return Err(structured_error(
                "expected '[' in compound structured reference",
                offset + pos,
                offset + pos + 1,
                0,
            ));
        }
        let end = scan_bracket_end(inner, pos).ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::UnterminatedBracket,
                "unterminated '[' in compound structured reference",
                Span::new(offset + pos, offset + len),
            )
        })?;
        let mut component = parse_compound_component(&inner[pos..end], offset + pos)?;
        pos = end;
        skip_ascii_spaces(inner, &mut pos);
        if pos < len && inner[pos..].starts_with(':') {
            let colon_pos = pos;
            pos += 1;
            skip_ascii_spaces(inner, &mut pos);
            let start_column = match component {
                StructuredCompoundItem::Column(column) => column,
                _ => {
                    return Err(structured_error(
                        "column range start must be a column",
                        offset + colon_pos,
                        offset + colon_pos + 1,
                        0,
                    ));
                }
            };
            if pos >= len || !inner[pos..].starts_with('[') {
                return Err(structured_error(
                    "expected '[' after ':' in structured reference",
                    offset + pos,
                    offset + pos,
                    0,
                ));
            }
            let range_end = scan_bracket_end(inner, pos).ok_or_else(|| {
                ParseError::new(
                    ParseErrorKind::UnterminatedBracket,
                    "unterminated '[' in structured reference range",
                    Span::new(offset + pos, offset + len),
                )
            })?;
            let end_component = parse_compound_component(&inner[pos..range_end], offset + pos)?;
            let end_column = match end_component {
                StructuredCompoundItem::Column(column) => column,
                _ => {
                    return Err(structured_error(
                        "column range end must be a column",
                        offset + pos,
                        offset + range_end,
                        0,
                    ));
                }
            };
            component = StructuredCompoundItem::ColumnRange {
                start: start_column,
                end: end_column,
            };
            pos = range_end;
            skip_ascii_spaces(inner, &mut pos);
        }
        items.push(component);
        if pos >= len {
            break;
        }
        if inner[pos..].starts_with(',') {
            pos += 1;
            skip_ascii_spaces(inner, &mut pos);
            if pos >= len {
                return Err(structured_error(
                    "trailing ',' in structured reference",
                    offset + pos,
                    offset + pos,
                    0,
                ));
            }
            continue;
        }
        return Err(structured_error(
            "expected ',' or ']' in compound structured reference",
            offset + pos,
            offset + pos + 1,
            0,
        ));
    }
    if items.is_empty() {
        return Err(structured_error(
            "empty compound structured reference",
            offset,
            offset + len,
            0,
        ));
    }
    Ok(StructuredSpecifier::Compound(items))
}

fn parse_compound_component(
    raw: &str,
    offset: usize,
) -> Result<StructuredCompoundItem, ParseError> {
    if raw.len() < 2 || !raw.starts_with('[') || !raw.ends_with(']') {
        return Err(structured_error(
            "malformed structured reference component",
            offset,
            offset + raw.len(),
            0,
        ));
    }
    let inner = &raw[1..raw.len() - 1];
    let inner_offset = offset + 1;
    if inner.is_empty() {
        return Err(structured_error(
            "empty structured reference component",
            offset,
            offset + raw.len(),
            0,
        ));
    }
    if inner.starts_with('#') {
        let keyword = StructuredKeyword::parse(inner).ok_or_else(|| {
            structured_error(
                format!("unknown structured reference keyword '{inner}'"),
                inner_offset,
                inner_offset + inner.len(),
                0,
            )
        })?;
        return Ok(StructuredCompoundItem::Keyword(keyword));
    }
    if inner.starts_with('[') {
        return Err(structured_error(
            "unexpected nested structured reference",
            inner_offset,
            inner_offset + inner.len(),
            0,
        ));
    }
    let name = decode_column(inner, inner_offset)?;
    if name.is_empty() {
        return Err(structured_error(
            "empty column name in structured reference",
            inner_offset,
            inner_offset + inner.len(),
            0,
        ));
    }
    Ok(StructuredCompoundItem::Column(StructuredColumn { name }))
}

fn decode_column(raw: &str, offset: usize) -> Result<String, ParseError> {
    let mut decoded = String::with_capacity(raw.len());
    let mut chars = raw.char_indices();
    while let Some((index, ch)) = chars.next() {
        if ch == '\'' {
            let Some((_, escaped)) = chars.next() else {
                return Err(structured_error(
                    "dangling escape in structured reference column name",
                    offset + index,
                    offset + raw.len(),
                    0,
                ));
            };
            decoded.push(escaped);
        } else if ch == '[' || ch == ']' {
            return Err(structured_error(
                "unescaped bracket in structured reference column name",
                offset + index,
                offset + index + ch.len_utf8(),
                0,
            ));
        } else {
            decoded.push(ch);
        }
    }
    Ok(decoded)
}

fn skip_ascii_spaces(text: &str, pos: &mut usize) {
    while *pos < text.len() {
        let Some(ch) = text[*pos..].chars().next() else {
            break;
        };
        if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
            *pos += ch.len_utf8();
        } else {
            break;
        }
    }
}
