//! Tolerant, span-carrying lexer for VBA source text.
//!
//! The lexer recognizes case-insensitive keywords and identifiers (preserving
//! original spelling), type suffixes, decimal/hex/octal numeric literals,
//! `""`-escaped string literals, `#...#` date literals, comments (`'` and
//! statement-leading `Rem`), line continuations, statement-label and line
//! number tokens, operators, and punctuation. It never panics on arbitrary
//! input and always enforces token and literal limits.

mod keyword;
mod numbers;

pub use keyword::Keyword;

use numbers::{scan_identifier, scan_line_number, scan_number, scan_prefixed_number};

use std::fmt;

use teburu_core::Limits;

/// Byte span plus 1-based line/column coordinates in source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    /// Start byte offset (inclusive).
    pub start: usize,
    /// End byte offset (exclusive).
    pub end: usize,
    /// 1-based start line.
    pub start_line: u32,
    /// 1-based start column (Unicode scalar values).
    pub start_column: u32,
    /// 1-based end line.
    pub end_line: u32,
    /// 1-based end column (Unicode scalar values).
    pub end_column: u32,
}

impl Span {
    /// Creates a span from byte offsets and coordinates.
    #[must_use]
    pub const fn new(
        start: usize,
        end: usize,
        start_line: u32,
        start_column: u32,
        end_line: u32,
        end_column: u32,
    ) -> Self {
        Self {
            start,
            end,
            start_line,
            start_column,
            end_line,
            end_column,
        }
    }

    /// Returns the byte length of the span.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Returns whether the span covers zero bytes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.start >= self.end
    }
}

impl fmt::Display for Span {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}..{}:{}",
            self.start_line, self.start_column, self.end_line, self.end_column
        )
    }
}

/// Base of a numeric literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumberBase {
    /// Decimal literal.
    Decimal,
    /// `&H` hexadecimal literal.
    Hex,
    /// `&O` octal literal.
    Octal,
}

/// Parsed numeric literal metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberLiteral {
    /// Complete original lexeme including prefix and type suffix.
    pub raw: String,
    /// Numeric base.
    pub base: NumberBase,
    /// Trailing type-declaration character, if present.
    pub suffix: Option<char>,
    /// Whether the literal has a fractional part or exponent.
    pub is_float: bool,
    /// Approximate finite numeric value when representable.
    pub value: Option<f64>,
}

/// Token kind produced by the VBA lexer.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    /// Identifier (original spelling preserved in [`Token::text`]).
    Identifier,
    /// Case-insensitive language keyword (original spelling in [`Token::text`]).
    Keyword(Keyword),
    /// Numeric literal.
    Number(NumberLiteral),
    /// String literal with `""` escapes decoded.
    StringLiteral(String),
    /// Date literal contents between `#` delimiters.
    DateLiteral(String),
    /// Comment text including its `'` or `Rem` prefix.
    Comment,
    /// Physical line terminator.
    Newline,
    /// `_` line continuation (including trailing newline).
    LineContinuation,
    /// Statement label identifier (not including the colon).
    Label(String),
    /// Numeric line number at the start of a physical line.
    LineNumber(u64),
    /// `:`
    Colon,
    /// `:=`
    ColonEq,
    /// `,`
    Comma,
    /// `;`
    Semicolon,
    /// `.`
    Dot,
    /// `!`
    Bang,
    /// `?`
    Question,
    /// `#` (date literal delimiter when not a literal)
    Hash,
    /// `@`
    At,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `\`
    Backslash,
    /// `^`
    Caret,
    /// `&` concatenation operator (not numeric prefix/suffix)
    Ampersand,
    /// `%` standalone
    Percent,
    /// `=`
    Eq,
    /// `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

/// A token with its original text and source span.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Token kind and decoded payload.
    pub kind: TokenKind,
    /// Original source text for this token (preserving case/spelling).
    pub text: String,
    /// Source location and byte span.
    pub span: Span,
}

impl Token {
    /// Returns whether this token is the given keyword.
    #[must_use]
    pub fn is_keyword(&self, keyword: Keyword) -> bool {
        matches!(self.kind, TokenKind::Keyword(found) if found == keyword)
    }
}

/// Lexer error classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LexErrorKind {
    /// Source exceeds the configured byte limit.
    SourceTooLong,
    /// Token count exceeds the configured limit.
    TooManyTokens,
    /// String literal was not closed before end of line/input.
    UnterminatedString,
    /// Date literal was not closed before end of line/input.
    UnterminatedDateLiteral,
    /// Date literal had no content between `#` delimiters.
    EmptyDateLiteral,
    /// Numeric literal or exponent is malformed.
    InvalidNumber,
    /// Identifier exceeds the configured byte limit.
    IdentifierTooLong,
    /// String/date/comment literal exceeds the configured byte limit.
    LiteralTooLong,
    /// A character cannot start any VBA token.
    UnexpectedCharacter,
}

impl LexErrorKind {
    /// Returns a stable machine-oriented error code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::SourceTooLong => "vba.lex.source_too_long",
            Self::TooManyTokens => "vba.lex.too_many_tokens",
            Self::UnterminatedString => "vba.lex.unterminated_string",
            Self::UnterminatedDateLiteral => "vba.lex.unterminated_date_literal",
            Self::EmptyDateLiteral => "vba.lex.empty_date_literal",
            Self::InvalidNumber => "vba.lex.invalid_number",
            Self::IdentifierTooLong => "vba.lex.identifier_too_long",
            Self::LiteralTooLong => "vba.lex.literal_too_long",
            Self::UnexpectedCharacter => "vba.lex.unexpected_character",
        }
    }
}

/// Lexer error with source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    /// Error classification.
    pub kind: LexErrorKind,
    /// Human-readable explanation.
    pub message: String,
    /// Source span where the error was detected.
    pub span: Span,
}

impl LexError {
    fn new(kind: LexErrorKind, message: impl Into<String>, span: Span) -> Self {
        Self {
            kind,
            message: message.into(),
            span,
        }
    }

    /// Returns the stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.kind.code()
    }
}

impl fmt::Display for LexError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} at {}: {}",
            self.kind.code(),
            self.span,
            self.message
        )
    }
}

impl std::error::Error for LexError {}

/// Result of lexing: tokens plus all non-fatal lexical errors.
#[derive(Debug, Clone, PartialEq)]
pub struct LexOutput {
    /// Tokens produced before any fatal source/token-limit stop.
    pub tokens: Vec<Token>,
    /// Lexical errors encountered in source order.
    pub errors: Vec<LexError>,
}

impl LexOutput {
    /// Returns whether lexing produced no errors.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Lexer resource bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexerLimits {
    /// Maximum accepted source byte length.
    pub max_source_bytes: usize,
    /// Maximum number of tokens emitted.
    pub max_tokens: usize,
    /// Maximum identifier byte length.
    pub max_identifier_bytes: usize,
    /// Maximum string/date/comment literal byte length.
    pub max_literal_bytes: usize,
}

impl Default for LexerLimits {
    fn default() -> Self {
        Self {
            max_source_bytes: 16 * 1024 * 1024,
            max_tokens: 1_000_000,
            max_identifier_bytes: 1024,
            max_literal_bytes: 64 * 1024,
        }
    }
}

impl From<&Limits> for LexerLimits {
    fn from(limits: &Limits) -> Self {
        let defaults = Self::default();
        Self {
            max_source_bytes: usize::try_from(limits.max_input_bytes)
                .unwrap_or(usize::MAX)
                .min(defaults.max_source_bytes),
            max_tokens: usize::try_from(limits.max_vba_steps)
                .unwrap_or(usize::MAX)
                .min(defaults.max_tokens),
            ..defaults
        }
    }
}

/// Stateful VBA lexer.
#[derive(Debug, Clone)]
pub struct Lexer<'a> {
    source: &'a str,
    limits: LexerLimits,
}

impl<'a> Lexer<'a> {
    /// Creates a lexer with default limits.
    #[must_use]
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            limits: LexerLimits::default(),
        }
    }

    /// Creates a lexer with explicit limits.
    #[must_use]
    pub const fn with_limits(source: &'a str, limits: LexerLimits) -> Self {
        Self { source, limits }
    }

    /// Creates a lexer configured from shared core limits.
    #[must_use]
    pub fn with_core_limits(source: &'a str, limits: &Limits) -> Self {
        Self {
            source,
            limits: LexerLimits::from(limits),
        }
    }

    /// Runs the lexer, returning tokens and any recoverable errors.
    #[must_use]
    pub fn tokenize(&self) -> LexOutput {
        tokenize_inner(self.source, &self.limits)
    }

    /// Runs the lexer and fails on the first lexical error.
    ///
    /// # Errors
    ///
    /// Returns the first [`LexError`] encountered, if any.
    pub fn tokenize_checked(&self) -> Result<Vec<Token>, LexError> {
        let output = self.tokenize();
        if let Some(error) = output.errors.into_iter().next() {
            return Err(error);
        }
        Ok(output.tokens)
    }
}

/// Lexes VBA source with default limits, returning tokens and errors.
#[must_use]
pub fn lex(source: &str) -> LexOutput {
    tokenize_inner(source, &LexerLimits::default())
}

/// Lexes VBA source and fails on the first lexical error.
///
/// # Errors
///
/// Returns the first [`LexError`] encountered.
pub fn lex_checked(source: &str) -> Result<Vec<Token>, LexError> {
    Lexer::new(source).tokenize_checked()
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_number_suffix(ch: char) -> bool {
    matches!(ch, '$' | '%' | '&' | '!' | '#' | '@')
}

struct Scanner<'a> {
    source: &'a str,
    position: usize,
    line: u32,
    column: u32,
    at_line_start: bool,
    at_statement_start: bool,
}

impl<'a> Scanner<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            position: 0,
            line: 1,
            column: 1,
            at_line_start: true,
            at_statement_start: true,
        }
    }

    fn remaining(&self) -> &'a str {
        &self.source[self.position..]
    }

    fn peek(&self) -> Option<char> {
        self.remaining().chars().next()
    }

    fn peek_second(&self) -> Option<char> {
        let mut chars = self.remaining().chars();
        chars.next()?;
        chars.next()
    }

    fn advance_char(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.position += ch.len_utf8();
        self.column = self.column.saturating_add(1);
        Some(ch)
    }

    fn consume_newline(&mut self) -> Option<&'a str> {
        let rest = self.remaining();
        let len = if rest.starts_with("\r\n") {
            2
        } else if rest.starts_with('\n') || rest.starts_with('\r') {
            1
        } else {
            return None;
        };
        let raw = &rest[..len];
        self.position += len;
        self.line = self.line.saturating_add(1);
        self.column = 1;
        self.at_line_start = true;
        self.at_statement_start = true;
        Some(raw)
    }

    fn span_from(&self, start: usize, start_line: u32, start_column: u32) -> Span {
        Span::new(
            start,
            self.position,
            start_line,
            start_column,
            self.line,
            self.column,
        )
    }

    fn is_preprocessor_directive(&self) -> bool {
        const DIRECTIVES: [&str; 5] = ["if", "else", "elseif", "end", "const"];
        if !self.at_line_start {
            return false;
        }
        let rest = self.remaining().strip_prefix('#').unwrap_or("");
        let rest = rest.trim_start_matches([' ', '\t']);
        let word_len = rest
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .map(char::len_utf8)
            .sum::<usize>();
        let word = &rest[..word_len];
        DIRECTIVES
            .iter()
            .any(|directive| word.eq_ignore_ascii_case(directive))
    }

    fn is_line_continuation(&self) -> bool {
        if self.peek() != Some('_') {
            return false;
        }
        if self.position > 0 {
            let previous = self.source[..self.position].chars().next_back();
            if previous.is_some_and(|ch| !ch.is_whitespace()) {
                return false;
            }
        }
        let rest = &self.remaining()[1..];
        let rest = rest.trim_start_matches([' ', '\t']);
        rest.starts_with('\n') || rest.starts_with('\r')
    }
}

fn tokenize_inner(source: &str, limits: &LexerLimits) -> LexOutput {
    let mut output = LexOutput {
        tokens: Vec::new(),
        errors: Vec::new(),
    };
    if source.len() > limits.max_source_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::SourceTooLong,
            format!(
                "source is {} bytes, exceeding limit {}",
                source.len(),
                limits.max_source_bytes
            ),
            Span::new(0, 0, 1, 1, 1, 1),
        ));
        return output;
    }
    let mut scanner = Scanner::new(source);

    while scanner.peek().is_some() {
        if output.tokens.len() >= limits.max_tokens {
            output.errors.push(LexError::new(
                LexErrorKind::TooManyTokens,
                format!("token count exceeds limit {}", limits.max_tokens),
                scanner.span_from(scanner.position, scanner.line, scanner.column),
            ));
            break;
        }
        let start = scanner.position;
        let start_line = scanner.line;
        let start_column = scanner.column;
        let Some(ch) = scanner.peek() else {
            break;
        };

        if ch == '\r' || ch == '\n' {
            if let Some(raw) = scanner.consume_newline() {
                push_token(
                    &mut output,
                    Token {
                        kind: TokenKind::Newline,
                        text: raw.to_string(),
                        span: scanner.span_from(start, start_line, start_column),
                    },
                    limits,
                );
            }
            continue;
        }

        if ch == ' ' || ch == '\t' || ch == '\u{000B}' || ch == '\u{000C}' {
            scanner.advance_char();
            continue;
        }

        if ch == '\'' {
            scan_comment(
                &mut scanner,
                start,
                start_line,
                start_column,
                &mut output,
                limits,
            );
            continue;
        }

        if ch == '_' && scanner.is_line_continuation() {
            let raw_start = scanner.position;
            while scanner.position < scanner.source.len()
                && !matches!(scanner.source.as_bytes()[scanner.position], b'\r' | b'\n')
            {
                scanner.advance_char();
            }
            let _ = scanner.consume_newline();
            scanner.at_line_start = false;
            let span = scanner.span_from(start, start_line, start_column);
            let raw = scanner.source[raw_start..span.end].to_string();
            push_token(
                &mut output,
                Token {
                    kind: TokenKind::LineContinuation,
                    text: raw,
                    span,
                },
                limits,
            );
            continue;
        }

        if ch == '"' {
            scan_string(
                &mut scanner,
                start,
                start_line,
                start_column,
                &mut output,
                limits,
            );
            continue;
        }

        if ch == '#' && !scanner.is_preprocessor_directive() {
            let rest = &scanner.source[scanner.position + 1..];
            let digit_len = rest.bytes().take_while(u8::is_ascii_digit).count();
            let ident_len = rest
                .bytes()
                .take_while(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
                .count();
            let digit_file = digit_len > 0
                && rest[digit_len..].chars().next().is_none_or(|after| {
                    matches!(after, ' ' | '\t' | ',' | ')' | ':' | '\r' | '\n')
                });
            let rest_of_line = rest.split(['\r', '\n']).next().unwrap_or("");
            let ident_file = digit_len == 0 && ident_len > 0 && !rest_of_line.contains('#');
            let is_file_number = digit_file || ident_file;
            if is_file_number {
                scanner.advance_char();
                let span = scanner.span_from(start, start_line, start_column);
                scanner.at_line_start = false;
                scanner.at_statement_start = false;
                push_token(
                    &mut output,
                    Token {
                        kind: TokenKind::Hash,
                        text: "#".to_string(),
                        span,
                    },
                    limits,
                );
                continue;
            }
            scan_date_literal(
                &mut scanner,
                start,
                start_line,
                start_column,
                &mut output,
                limits,
            );
            continue;
        }

        if ch.is_ascii_digit()
            || (ch == '.'
                && scanner
                    .peek_second()
                    .is_some_and(|next| next.is_ascii_digit()))
        {
            if scanner.at_line_start
                && ch.is_ascii_digit()
                && scan_line_number(&mut scanner, &mut output, start, start_line, start_column)
            {
                continue;
            }
            scan_number(
                &mut scanner,
                start,
                start_line,
                start_column,
                &mut output,
                limits,
            );
            scanner.at_line_start = false;
            scanner.at_statement_start = false;
            continue;
        }

        if ch == '&'
            && scanner
                .peek_second()
                .is_some_and(|next| matches!(next, 'h' | 'H' | 'o' | 'O'))
        {
            scan_prefixed_number(
                &mut scanner,
                start,
                start_line,
                start_column,
                &mut output,
                limits,
            );
            scanner.at_line_start = false;
            scanner.at_statement_start = false;
            continue;
        }

        if is_ident_start(ch) {
            scan_identifier(
                &mut scanner,
                start,
                start_line,
                start_column,
                &mut output,
                limits,
            );
            continue;
        }

        scanner.advance_char();
        let span = scanner.span_from(start, start_line, start_column);
        let raw = scanner.source[start..scanner.position].to_string();
        scanner.at_line_start = false;

        if ch == ':' {
            if scanner.peek() == Some('=') {
                scanner.advance_char();
                let span = scanner.span_from(start, start_line, start_column);
                push_token(
                    &mut output,
                    Token {
                        kind: TokenKind::ColonEq,
                        text: ":=".to_string(),
                        span,
                    },
                    limits,
                );
                scanner.at_statement_start = false;
            } else {
                push_token(
                    &mut output,
                    Token {
                        kind: TokenKind::Colon,
                        text: raw,
                        span,
                    },
                    limits,
                );
                scanner.at_statement_start = true;
            }
            continue;
        }

        let kind = match ch {
            ',' => TokenKind::Comma,
            ';' => TokenKind::Semicolon,
            '.' => TokenKind::Dot,
            '!' => TokenKind::Bang,
            '?' => TokenKind::Question,
            '#' => TokenKind::Hash,
            '@' => TokenKind::At,
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '+' => TokenKind::Plus,
            '-' => TokenKind::Minus,
            '*' => TokenKind::Star,
            '/' => TokenKind::Slash,
            '\\' => TokenKind::Backslash,
            '^' => TokenKind::Caret,
            '&' => TokenKind::Ampersand,
            '%' => TokenKind::Percent,
            '=' => TokenKind::Eq,
            '<' => {
                if scanner.peek() == Some('>') {
                    scanner.advance_char();
                    TokenKind::Ne
                } else if scanner.peek() == Some('=') {
                    scanner.advance_char();
                    TokenKind::Le
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                if scanner.peek() == Some('=') {
                    scanner.advance_char();
                    TokenKind::Ge
                } else {
                    TokenKind::Gt
                }
            }
            _ => {
                output.errors.push(LexError::new(
                    LexErrorKind::UnexpectedCharacter,
                    format!("unexpected character {ch:?}"),
                    span,
                ));
                scanner.at_statement_start = false;
                continue;
            }
        };
        let span = scanner.span_from(start, start_line, start_column);
        let raw = scanner.source[start..scanner.position].to_string();
        scanner.at_statement_start = false;
        push_token(
            &mut output,
            Token {
                kind,
                text: raw,
                span,
            },
            limits,
        );
    }

    output
}

fn push_token(output: &mut LexOutput, token: Token, limits: &LexerLimits) {
    if output.tokens.len() < limits.max_tokens {
        output.tokens.push(token);
    }
}

fn scan_comment(
    scanner: &mut Scanner<'_>,
    start: usize,
    start_line: u32,
    start_column: u32,
    output: &mut LexOutput,
    limits: &LexerLimits,
) {
    while let Some(ch) = scanner.peek() {
        if ch == '\r' || ch == '\n' {
            break;
        }
        scanner.advance_char();
    }
    let span = scanner.span_from(start, start_line, start_column);
    if span.len() > limits.max_literal_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::LiteralTooLong,
            "comment literal exceeds length limit",
            span,
        ));
    }
    output.tokens.push(Token {
        kind: TokenKind::Comment,
        text: scanner.source[start..scanner.position].to_string(),
        span,
    });
}

fn scan_string(
    scanner: &mut Scanner<'_>,
    start: usize,
    start_line: u32,
    start_column: u32,
    output: &mut LexOutput,
    limits: &LexerLimits,
) {
    scanner.advance_char();
    let mut value = String::new();
    let mut terminated = false;
    while let Some(ch) = scanner.peek() {
        if ch == '\r' || ch == '\n' {
            break;
        }
        if ch == '"' {
            scanner.advance_char();
            if scanner.peek() == Some('"') {
                scanner.advance_char();
                value.push('"');
            } else {
                terminated = true;
                break;
            }
        } else {
            value.push(ch);
            scanner.advance_char();
        }
    }
    let span = scanner.span_from(start, start_line, start_column);
    if !terminated {
        output.errors.push(LexError::new(
            LexErrorKind::UnterminatedString,
            "string literal is not terminated before end of line",
            span,
        ));
    }
    if span.len() > limits.max_literal_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::LiteralTooLong,
            "string literal exceeds length limit",
            span,
        ));
    }
    scanner.at_line_start = false;
    scanner.at_statement_start = false;
    output.tokens.push(Token {
        kind: TokenKind::StringLiteral(value),
        text: scanner.source[start..scanner.position].to_string(),
        span,
    });
}

fn scan_date_literal(
    scanner: &mut Scanner<'_>,
    start: usize,
    start_line: u32,
    start_column: u32,
    output: &mut LexOutput,
    limits: &LexerLimits,
) {
    scanner.advance_char();
    let content_start = scanner.position;
    while let Some(ch) = scanner.peek() {
        if ch == '\r' || ch == '\n' {
            break;
        }
        if ch == '#' {
            let content = scanner.source[content_start..scanner.position].to_string();
            scanner.advance_char();
            let span = scanner.span_from(start, start_line, start_column);
            if content.trim().is_empty() {
                output.errors.push(LexError::new(
                    LexErrorKind::EmptyDateLiteral,
                    "date literal has no content between '#' delimiters",
                    span,
                ));
            }
            if span.len() > limits.max_literal_bytes {
                output.errors.push(LexError::new(
                    LexErrorKind::LiteralTooLong,
                    "date literal exceeds length limit",
                    span,
                ));
            }
            scanner.at_line_start = false;
            scanner.at_statement_start = false;
            output.tokens.push(Token {
                kind: TokenKind::DateLiteral(content),
                text: scanner.source[start..scanner.position].to_string(),
                span,
            });
            return;
        }
        scanner.advance_char();
    }
    let content = scanner.source[content_start..scanner.position].to_string();
    let span = scanner.span_from(start, start_line, start_column);
    output.errors.push(LexError::new(
        LexErrorKind::UnterminatedDateLiteral,
        "date literal is not terminated before end of line",
        span,
    ));
    if span.len() > limits.max_literal_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::LiteralTooLong,
            "date literal exceeds length limit",
            span,
        ));
    }
    scanner.at_line_start = false;
    scanner.at_statement_start = false;
    output.tokens.push(Token {
        kind: TokenKind::DateLiteral(content),
        text: scanner.source[start..scanner.position].to_string(),
        span,
    });
}

#[cfg(test)]
mod tests;
