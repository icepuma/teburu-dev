//! Excel formula lexer producing span-carrying tokens.
//!
//! The lexer works on invariant English formula text (period decimal
//! separators, comma argument separators, no leading `=` requirement). It is
//! UTF-8 aware, records byte spans for every token, and marks whether
//! whitespace preceded a token so the parser can recognize the significant
//! space intersection operator.

use crate::ast::{ERROR_LITERALS, ErrorLiteral};
use crate::brackets::scan_bracket_end;
use crate::error::{ParseError, ParseErrorKind};
use crate::limits::Limits;
use crate::span::Span;

/// Lexical form of an A1 cell reference token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellRefToken {
    /// 1-based column index.
    pub col: u32,
    /// 1-based row index.
    pub row: u32,
    /// Whether the column carried a `$` absolute marker.
    pub col_abs: bool,
    /// Whether the row carried a `$` absolute marker.
    pub row_abs: bool,
}

/// A token kind produced by the formula lexer.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    /// Decimal or scientific numeric literal; value is finite.
    Number(f64),
    /// String literal with `""` escapes already decoded.
    String(String),
    /// Boolean literal `TRUE` or `FALSE`.
    Boolean(bool),
    /// Error literal such as `#DIV/0!` or `#SPILL!`.
    Error(ErrorLiteral),
    /// Identifier: function name, defined name, sheet name, `_xlfn`-prefixed
    /// name, etc.
    Identifier(String),
    /// A1 cell reference with absolute flags.
    CellRef(CellRefToken),
    /// Single-quoted sheet/workbook qualifier with `''` escapes decoded.
    QuotedSheet(String),
    /// A balanced bracket group `[...]` used by structured references or
    /// external workbook qualifiers. The stored text includes the outer
    /// brackets and preserves escapes.
    Bracket(String),
    /// An R1C1-style reference lexeme. R1C1 parsing is a documented non-goal;
    /// the parser reports [`ParseErrorKind::UnsupportedR1C1`] instead of
    /// misinterpreting it as an A1 reference.
    R1C1(String),
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `^`
    Caret,
    /// `&`
    Ampersand,
    /// `%`
    Percent,
    /// `=`
    Eq,
    /// `<>`
    Ne,
    /// `<`
    Lt,
    /// `>`
    Gt,
    /// `<=`
    Le,
    /// `>=`
    Ge,
    /// `:`
    Colon,
    /// Trim reference. Bit 1 trims the leading edge and bit 2 trims the trailing edge.
    TrimRange(u8),
    /// `,`
    Comma,
    /// `;`
    Semicolon,
    /// `!`
    Bang,
    /// `@`
    At,
    /// `#` (spill operator when not part of an error literal)
    Hash,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
}

/// A lexed token with its source span and whitespace context.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Token kind and payload.
    pub kind: TokenKind,
    /// Byte span in the source formula text.
    pub span: Span,
    /// Whether whitespace immediately preceded this token.
    ///
    /// The parser uses this for Excel's space intersection operator.
    pub leading_whitespace: bool,
}

/// Stateful lexer over one formula string.
#[derive(Debug, Clone)]
pub struct Lexer<'a> {
    source: &'a str,
    limits: Limits,
}

impl<'a> Lexer<'a> {
    /// Creates a lexer with default [`Limits`].
    #[must_use]
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            limits: Limits::default(),
        }
    }

    /// Creates a lexer with explicit limits.
    #[must_use]
    pub const fn with_limits(source: &'a str, limits: Limits) -> Self {
        Self { source, limits }
    }

    /// Tokenizes the source formula.
    pub fn tokenize(&self) -> Result<Vec<Token>, ParseError> {
        tokenize_with_limits(self.source, &self.limits)
    }
}

/// Tokenizes formula text with default limits.
pub fn lex(source: &str) -> Result<Vec<Token>, ParseError> {
    tokenize_with_limits(source, &Limits::default())
}

/// Tokenizes formula text with explicit limits.
pub fn lex_with_limits(source: &str, limits: &Limits) -> Result<Vec<Token>, ParseError> {
    tokenize_with_limits(source, limits)
}

fn tokenize_with_limits(source: &str, limits: &Limits) -> Result<Vec<Token>, ParseError> {
    if source.len() > limits.max_formula_bytes {
        return Err(ParseError::new(
            ParseErrorKind::FormulaTooLong,
            format!(
                "formula is {} bytes, exceeding limit {}",
                source.len(),
                limits.max_formula_bytes
            ),
            Span::new(0, source.len()),
        ));
    }
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    let mut pending_whitespace = false;
    while pos < source.len() {
        let ch = next_char(source, pos).ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::InvalidCharacter,
                "invalid UTF-8 boundary",
                Span::new(pos, pos),
            )
        })?;
        if ch.is_whitespace() {
            pending_whitespace = true;
            pos += ch.len_utf8();
            continue;
        }
        let start = pos;
        let (kind, end) = lex_one(source, start, ch, limits)?;
        tokens.push(Token {
            kind,
            span: Span::new(start, end),
            leading_whitespace: pending_whitespace,
        });
        pending_whitespace = false;
        pos = end;
    }
    Ok(tokens)
}

fn next_char(source: &str, pos: usize) -> Option<char> {
    source.get(pos..)?.chars().next()
}

fn byte_len(source: &str, pos: usize) -> usize {
    next_char(source, pos).map_or(1, char::len_utf8)
}

fn lex_one(
    source: &str,
    start: usize,
    ch: char,
    limits: &Limits,
) -> Result<(TokenKind, usize), ParseError> {
    match ch {
        '"' => {
            let (value, end) = lex_string(source, start, limits)?;
            Ok((TokenKind::String(value), end))
        }
        '\'' => {
            let (value, end) = lex_quoted_sheet(source, start)?;
            Ok((TokenKind::QuotedSheet(value), end))
        }
        c if c.is_ascii_digit()
            || (c == '.' && next_char(source, start + 1).is_some_and(|n| n.is_ascii_digit())) =>
        {
            let (value, end) = lex_number(source, start, limits)?;
            Ok((TokenKind::Number(value), end))
        }
        '[' => {
            let end = scan_bracket_end(source, start).ok_or_else(|| {
                ParseError::new(
                    ParseErrorKind::UnterminatedBracket,
                    "unterminated '[' bracket group",
                    Span::new(start, source.len()),
                )
            })?;
            Ok((TokenKind::Bracket(source[start..end].to_string()), end))
        }
        '#' => {
            if let Some((literal, end)) = lex_error_literal(source, start) {
                Ok((TokenKind::Error(literal), end))
            } else {
                Ok((TokenKind::Hash, start + 1))
            }
        }
        c if is_word_start(c) => {
            if (c == 'R' || c == 'r')
                && let Some(end) = try_scan_r1c1(source, start)
            {
                return Ok((TokenKind::R1C1(source[start..end].to_string()), end));
            }
            let end = scan_word_end(source, start);
            let word = &source[start..end];
            if word.len() > limits.max_identifier_len {
                return Err(ParseError::new(
                    ParseErrorKind::IdentifierTooLong,
                    format!(
                        "identifier is {} bytes, exceeding limit {}",
                        word.len(),
                        limits.max_identifier_len
                    ),
                    Span::new(start, end),
                ));
            }
            if word.eq_ignore_ascii_case("TRUE") {
                Ok((TokenKind::Boolean(true), end))
            } else if word.eq_ignore_ascii_case("FALSE") {
                Ok((TokenKind::Boolean(false), end))
            } else if let Some(cell) = parse_cell_ref_word(word) {
                Ok((TokenKind::CellRef(cell), end))
            } else {
                Ok((TokenKind::Identifier(word.to_string()), end))
            }
        }
        '<' => {
            if next_char(source, start + 1) == Some('=') {
                Ok((TokenKind::Le, start + 2))
            } else if next_char(source, start + 1) == Some('>') {
                Ok((TokenKind::Ne, start + 2))
            } else {
                Ok((TokenKind::Lt, start + 1))
            }
        }
        '>' => {
            if next_char(source, start + 1) == Some('=') {
                Ok((TokenKind::Ge, start + 2))
            } else {
                Ok((TokenKind::Gt, start + 1))
            }
        }
        '=' => Ok((TokenKind::Eq, start + 1)),
        '+' => Ok((TokenKind::Plus, start + 1)),
        '-' => Ok((TokenKind::Minus, start + 1)),
        '*' => Ok((TokenKind::Star, start + 1)),
        '/' => Ok((TokenKind::Slash, start + 1)),
        '^' => Ok((TokenKind::Caret, start + 1)),
        '&' => Ok((TokenKind::Ampersand, start + 1)),
        '%' => Ok((TokenKind::Percent, start + 1)),
        '.' if source[start..].starts_with(".:.") => Ok((TokenKind::TrimRange(3), start + 3)),
        '.' if source[start..].starts_with(".:") => Ok((TokenKind::TrimRange(1), start + 2)),
        ':' if source[start..].starts_with(":.") => Ok((TokenKind::TrimRange(2), start + 2)),
        ':' => Ok((TokenKind::Colon, start + 1)),
        ',' => Ok((TokenKind::Comma, start + 1)),
        ';' => Ok((TokenKind::Semicolon, start + 1)),
        '!' => Ok((TokenKind::Bang, start + 1)),
        '@' => Ok((TokenKind::At, start + 1)),
        '(' => Ok((TokenKind::LParen, start + 1)),
        ')' => Ok((TokenKind::RParen, start + 1)),
        '{' => Ok((TokenKind::LBrace, start + 1)),
        '}' => Ok((TokenKind::RBrace, start + 1)),
        _ => {
            let len = byte_len(source, start);
            Err(ParseError::new(
                ParseErrorKind::InvalidCharacter,
                format!("unexpected character '{ch}'"),
                Span::new(start, start + len),
            ))
        }
    }
}

/// Checks for unqualified function calls without allocating tokens or validating
/// the full formula AST. Skips quoted text, sheet names, and bracket groups,
/// ignores `_xlfn.`/`_xlws.` prefixes, and excludes `_xlpm.` lambda parameters,
/// sheet-qualified names, and unbalanced parentheses.
#[must_use]
pub fn formula_mentions_function(source: &str, names: &[&str]) -> bool {
    use crate::metadata::{XLFN_PREFIX, XLPM_PREFIX, XLWS_PREFIX};

    if names.is_empty() || !source.contains('(') {
        return false;
    }
    let mut pos = 0;
    let mut paren_depth = 0usize;
    let mut matched = false;
    let mut prev_non_ws: Option<char> = None;
    while let Some(ch) = next_char(source, pos) {
        match ch {
            '"' | '\'' => {
                let mut closed = false;
                pos += 1;
                while let Some(next) = next_char(source, pos) {
                    pos += next.len_utf8();
                    if next == ch {
                        if next_char(source, pos) != Some(ch) {
                            closed = true;
                            break;
                        }
                        pos += 1;
                    }
                }
                if !closed {
                    return false;
                }
                prev_non_ws = Some(ch);
            }
            '[' => {
                let Some(end) = scan_bracket_end(source, pos) else {
                    return false;
                };
                pos = end;
                prev_non_ws = Some(']');
            }
            '(' => {
                paren_depth += 1;
                pos += 1;
                prev_non_ws = Some('(');
            }
            ')' => {
                let Some(next_depth) = paren_depth.checked_sub(1) else {
                    return false;
                };
                paren_depth = next_depth;
                pos += 1;
                prev_non_ws = Some(')');
            }
            c if c.is_whitespace() => {
                pos += c.len_utf8();
            }
            c if is_word_start(c) => {
                let start = pos;
                pos = scan_word_end(source, start);
                if prev_non_ws != Some('!')
                    && source[pos..].trim_start().starts_with('(')
                    && !matched
                {
                    let mut word = &source[start..pos];
                    let mut has_xlpm = false;
                    loop {
                        if let Some(rest) = strip_prefix_ignore_ascii_case(word, XLPM_PREFIX) {
                            has_xlpm = true;
                            word = rest;
                        } else if let Some(rest) = strip_prefix_ignore_ascii_case(word, XLFN_PREFIX)
                            .or_else(|| strip_prefix_ignore_ascii_case(word, XLWS_PREFIX))
                        {
                            word = rest;
                        } else {
                            break;
                        }
                    }
                    if !has_xlpm && names.iter().any(|name| word.eq_ignore_ascii_case(name)) {
                        matched = true;
                    }
                }
                prev_non_ws = source[start..pos].chars().next_back();
            }
            _ => {
                prev_non_ws = Some(ch);
                pos += ch.len_utf8();
            }
        }
    }
    matched && paren_depth == 0
}

fn strip_prefix_ignore_ascii_case<'a>(word: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, tail) = word.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

fn is_word_start(ch: char) -> bool {
    ch == '$' || ch == '_' || ch == '\\' || ch.is_alphabetic()
}

fn is_word_continue(ch: char) -> bool {
    ch == '$' || ch == '_' || ch == '\\' || ch == '.' || ch.is_alphanumeric()
}

fn scan_word_end(source: &str, start: usize) -> usize {
    let mut pos = start;
    while let Some(ch) = next_char(source, pos) {
        if is_word_continue(ch) && !(ch == '.' && source[pos..].starts_with(".:")) {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    pos
}

fn lex_number(source: &str, start: usize, limits: &Limits) -> Result<(f64, usize), ParseError> {
    let mut pos = start;
    while next_char(source, pos).is_some_and(|ch| ch.is_ascii_digit()) {
        pos += 1;
    }
    if next_char(source, pos) == Some('.') && !source[pos..].starts_with(".:") {
        pos += 1;
        while next_char(source, pos).is_some_and(|ch| ch.is_ascii_digit()) {
            pos += 1;
        }
    }
    if matches!(next_char(source, pos), Some('e' | 'E')) {
        let mut exp_pos = pos + 1;
        if matches!(next_char(source, exp_pos), Some('+' | '-')) {
            exp_pos += 1;
        }
        if next_char(source, exp_pos).is_some_and(|ch| ch.is_ascii_digit()) {
            while next_char(source, exp_pos).is_some_and(|ch| ch.is_ascii_digit()) {
                exp_pos += 1;
            }
            pos = exp_pos;
        }
    }
    let raw = &source[start..pos];
    if raw.len() > limits.max_number_len {
        return Err(ParseError::new(
            ParseErrorKind::NumberTooLong,
            format!(
                "number literal is {} bytes, exceeding limit {}",
                raw.len(),
                limits.max_number_len
            ),
            Span::new(start, pos),
        ));
    }
    let value = parse_decimal_number(raw).ok_or_else(|| {
        ParseError::new(
            ParseErrorKind::InvalidNumber,
            format!("invalid number literal '{raw}'"),
            Span::new(start, pos),
        )
    })?;
    if !value.is_finite() {
        return Err(ParseError::new(
            ParseErrorKind::InvalidNumber,
            format!("number literal '{raw}' is out of finite range"),
            Span::new(start, pos),
        ));
    }
    Ok((value, pos))
}

fn parse_decimal_number(raw: &str) -> Option<f64> {
    raw.parse::<f64>().ok().or_else(|| {
        // Normalize forms Rust's f64 parser may not accept directly (`.5`, `1.`, `1.e2`).
        let (mantissa, exponent) = match raw.find(['e', 'E']) {
            Some(index) => (&raw[..index], Some(&raw[index..])),
            None => (raw, None),
        };
        let mut normalized = String::with_capacity(raw.len() + 2);
        if mantissa.starts_with('.') {
            normalized.push('0');
        }
        normalized.push_str(mantissa);
        if mantissa.ends_with('.') {
            normalized.push('0');
        }
        if let Some(exp) = exponent {
            normalized.push_str(exp);
        }
        normalized.parse::<f64>().ok()
    })
}

fn lex_string(source: &str, start: usize, limits: &Limits) -> Result<(String, usize), ParseError> {
    let mut value = String::new();
    let mut pos = start + 1;
    while pos < source.len() {
        let ch = next_char(source, pos).ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::UnterminatedString,
                "unterminated string literal",
                Span::new(start, source.len()),
            )
        })?;
        let next = pos + ch.len_utf8();
        if ch == '"' {
            if next_char(source, next) == Some('"') {
                if value.len() + 1 > limits.max_string_len {
                    return Err(ParseError::new(
                        ParseErrorKind::StringTooLong,
                        format!(
                            "string literal exceeds limit {} bytes",
                            limits.max_string_len
                        ),
                        Span::new(start, next + 1),
                    ));
                }
                value.push('"');
                pos = next + 1;
            } else {
                return Ok((value, next));
            }
        } else {
            if value.len() + ch.len_utf8() > limits.max_string_len {
                return Err(ParseError::new(
                    ParseErrorKind::StringTooLong,
                    format!(
                        "string literal exceeds limit {} bytes",
                        limits.max_string_len
                    ),
                    Span::new(start, next),
                ));
            }
            value.push(ch);
            pos = next;
        }
    }
    Err(ParseError::new(
        ParseErrorKind::UnterminatedString,
        "unterminated string literal",
        Span::new(start, source.len()),
    ))
}

fn lex_quoted_sheet(source: &str, start: usize) -> Result<(String, usize), ParseError> {
    let mut value = String::new();
    let mut pos = start + 1;
    while pos < source.len() {
        let ch = next_char(source, pos).ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::UnterminatedQuotedName,
                "unterminated quoted sheet name",
                Span::new(start, source.len()),
            )
        })?;
        let next = pos + ch.len_utf8();
        if ch == '\'' {
            if next_char(source, next) == Some('\'') {
                value.push('\'');
                pos = next + 1;
            } else {
                return Ok((value, next));
            }
        } else {
            value.push(ch);
            pos = next;
        }
    }
    Err(ParseError::new(
        ParseErrorKind::UnterminatedQuotedName,
        "unterminated quoted sheet name",
        Span::new(start, source.len()),
    ))
}

fn lex_error_literal(source: &str, start: usize) -> Option<(ErrorLiteral, usize)> {
    let rest = source.get(start..)?;
    let mut best: Option<(ErrorLiteral, usize)> = None;
    for (spelling, literal) in ERROR_LITERALS {
        let len = spelling.len();
        if rest.len() < len {
            continue;
        }
        if !rest.as_bytes()[..len].eq_ignore_ascii_case(spelling.as_bytes()) {
            continue;
        }
        let end = start + len;
        let boundary = match next_char(source, end) {
            Some(ch) => !(ch.is_alphanumeric() || ch == '_'),
            None => true,
        };
        if !boundary {
            continue;
        }
        if best.is_none_or(|(_, best_end)| end > best_end) {
            best = Some((*literal, end));
        }
    }
    best
}

fn parse_cell_ref_word(word: &str) -> Option<CellRefToken> {
    let bytes = word.as_bytes();
    let mut pos = 0;
    let col_abs = bytes.first() == Some(&b'$');
    if col_abs {
        pos += 1;
    }
    let col_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_alphabetic() {
        pos += 1;
    }
    let col_end = pos;
    if col_end == col_start || col_end - col_start > 3 {
        return None;
    }
    let row_abs = bytes.get(pos) == Some(&b'$');
    if row_abs {
        pos += 1;
    }
    let row_start = pos;
    if row_start >= bytes.len() {
        return None;
    }
    if !bytes[row_start..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    if bytes[row_start] == b'0' {
        return None;
    }
    let col_text = &word[col_start..col_end];
    let mut col = 0u32;
    for byte in col_text.bytes() {
        let digit = u32::from(byte.to_ascii_uppercase().wrapping_sub(b'A')) + 1;
        col = col.checked_mul(26)?.checked_add(digit)?;
    }
    if col == 0 || col > crate::ast::MAX_COLUMN {
        return None;
    }
    let row = word[row_start..].parse::<u32>().ok()?;
    if row == 0 || row > crate::ast::MAX_ROW {
        return None;
    }
    Some(CellRefToken {
        col,
        row,
        col_abs,
        row_abs,
    })
}

fn try_scan_r1c1(source: &str, start: usize) -> Option<usize> {
    let first = next_char(source, start)?;
    if !matches!(first, 'R' | 'r') {
        return None;
    }
    let mut pos = start + first.len_utf8();
    let mut saw_component = false;
    // Row part: digits, [signed digits], or omitted.
    if next_char(source, pos) == Some('[') {
        pos = scan_r1c1_bracket(source, pos)?;
        saw_component = true;
    } else {
        let digits_start = pos;
        while next_char(source, pos).is_some_and(|ch| ch.is_ascii_digit()) {
            pos += 1;
        }
        if pos > digits_start {
            saw_component = true;
        }
    }
    if !matches!(next_char(source, pos), Some('C' | 'c')) {
        return None;
    }
    pos += 1;
    // Column part: digits, [signed digits], or omitted.
    if next_char(source, pos) == Some('[') {
        pos = scan_r1c1_bracket(source, pos)?;
        saw_component = true;
    } else {
        let digits_start = pos;
        while next_char(source, pos).is_some_and(|ch| ch.is_ascii_digit()) {
            pos += 1;
        }
        if pos > digits_start {
            saw_component = true;
        }
    }
    if !saw_component {
        return None;
    }
    if let Some(next) = next_char(source, pos)
        && is_word_continue(next)
    {
        return None;
    }
    Some(pos)
}

fn scan_r1c1_bracket(source: &str, start: usize) -> Option<usize> {
    let mut pos = start + 1;
    if matches!(next_char(source, pos), Some('+' | '-')) {
        pos += 1;
    }
    let digits_start = pos;
    while next_char(source, pos).is_some_and(|ch| ch.is_ascii_digit()) {
        pos += 1;
    }
    if pos == digits_start || next_char(source, pos) != Some(']') {
        return None;
    }
    Some(pos + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<TokenKind> {
        lex(source)
            .expect("lex should succeed")
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    #[test]
    fn lexes_numbers_and_spans() {
        let tokens = lex("1.5+2e-3+.5").expect("valid");
        assert_eq!(tokens.len(), 5);
        assert_eq!(tokens[0].kind, TokenKind::Number(1.5));
        assert_eq!(tokens[0].span, Span::new(0, 3));
        assert_eq!(tokens[1].kind, TokenKind::Plus);
        assert_eq!(tokens[2].kind, TokenKind::Number(2e-3));
        assert_eq!(tokens[3].kind, TokenKind::Plus);
        assert_eq!(tokens[4].kind, TokenKind::Number(0.5));
    }

    #[test]
    fn lexes_strings_and_quoted_sheets_with_escapes() {
        let tokens = lex("\"a\"\"b\" 'Sheet ''1'!").expect("valid");
        assert_eq!(tokens[0].kind, TokenKind::String("a\"b".to_string()));
        assert_eq!(
            tokens[1].kind,
            TokenKind::QuotedSheet("Sheet '1".to_string())
        );
        assert_eq!(tokens[2].kind, TokenKind::Bang);
    }

    #[test]
    fn lexes_errors_and_hash_operator() {
        let tokens = lex("A1# #DIV/0! #n/a").expect("valid");
        assert_eq!(
            tokens[0].kind,
            TokenKind::CellRef(CellRefToken {
                col: 1,
                row: 1,
                col_abs: false,
                row_abs: false
            })
        );
        assert_eq!(tokens[1].kind, TokenKind::Hash);
        assert_eq!(tokens[2].kind, TokenKind::Error(ErrorLiteral::Div0));
        assert_eq!(tokens[3].kind, TokenKind::Error(ErrorLiteral::NA));
    }

    #[test]
    fn cell_ref_bounds_and_r1c1() {
        assert_eq!(
            kinds("XFD1048576"),
            vec![TokenKind::CellRef(CellRefToken {
                col: 16384,
                row: 1048576,
                col_abs: false,
                row_abs: false
            })]
        );
        assert_eq!(
            kinds("XFE1"),
            vec![TokenKind::Identifier("XFE1".to_string())]
        );
        assert_eq!(
            kinds("A1048577"),
            vec![TokenKind::Identifier("A1048577".to_string())]
        );
        assert_eq!(
            kinds("$A$1"),
            vec![TokenKind::CellRef(CellRefToken {
                col: 1,
                row: 1,
                col_abs: true,
                row_abs: true
            })]
        );
        assert_eq!(kinds("R1C1"), vec![TokenKind::R1C1("R1C1".to_string())]);
        assert_eq!(
            kinds("R[1]C[-2]"),
            vec![TokenKind::R1C1("R[1]C[-2]".to_string())]
        );
    }

    #[test]
    fn leading_whitespace_is_recorded() {
        let tokens = lex("A1 B1").expect("valid");
        assert!(!tokens[0].leading_whitespace);
        assert!(tokens[1].leading_whitespace);
    }
}
