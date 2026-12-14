//! Lexer, parser, and structured-reference error types.

use std::fmt;

use crate::span::Span;

/// Broad category of a formula front-end failure.
///
/// The categories are stable enough for callers to classify diagnostics
/// without matching on human-readable message text. Lexical and syntactic
/// failures share this type so `parse_formula` can return a single error type
/// with a source span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// The formula exceeds the configured byte length limit.
    FormulaTooLong,
    /// The input contains no expression (empty or whitespace only).
    EmptyFormula,
    /// A character cannot start or continue a formula token.
    InvalidCharacter,
    /// A number literal could not be parsed or overflowed to non-finite.
    InvalidNumber,
    /// A number literal exceeded the configured maximum token length.
    NumberTooLong,
    /// A string literal was not terminated before end of input.
    UnterminatedString,
    /// A string literal exceeded the configured maximum length.
    StringTooLong,
    /// A single-quoted sheet/workbook qualifier was not terminated.
    UnterminatedQuotedName,
    /// A bracketed structured/external group was not terminated.
    UnterminatedBracket,
    /// An identifier exceeded the configured maximum length.
    IdentifierTooLong,
    /// A structured reference is syntactically invalid.
    InvalidStructuredReference,
    /// Parentheses, braces, or a call were nested beyond the configured limit.
    NestingLimitExceeded,
    /// The expression tree exceeded the configured node count limit.
    NodeLimitExceeded,
    /// An array constant exceeded the configured element count limit.
    ArrayLimitExceeded,
    /// An expression was expected but a different token or end of input found.
    UnexpectedToken,
    /// Input ended while more tokens were required.
    UnexpectedEof,
    /// A closing parenthesis was expected.
    ExpectedClosingParen,
    /// A closing brace was expected.
    ExpectedClosingBrace,
    /// Tokens remained after a complete top-level expression.
    TrailingTokens,
    /// A quote, exclamation mark, or sheet qualifier is malformed.
    InvalidReference,
    /// A reference operator (`:`, intersection, or union) received operands
    /// that cannot be references.
    InvalidReferenceOperand,
    /// An array constant was malformed (empty, non-rectangular, or contains
    /// non-constant elements).
    InvalidArrayConstant,
    /// An R1C1-style reference token was recognized in an A1 formula position.
    ///
    /// R1C1 parsing is intentionally a non-goal for the formula front end (see
    /// crate-level docs); it is surfaced explicitly instead of being silently
    /// interpreted as an A1 reference.
    UnsupportedR1C1,
}

impl ParseErrorKind {
    /// Returns a short stable machine-oriented code for diagnostics.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::FormulaTooLong => "formula.too_long",
            Self::EmptyFormula => "formula.empty",
            Self::InvalidCharacter => "lex.invalid_character",
            Self::InvalidNumber => "lex.invalid_number",
            Self::NumberTooLong => "lex.number_too_long",
            Self::UnterminatedString => "lex.unterminated_string",
            Self::StringTooLong => "lex.string_too_long",
            Self::UnterminatedQuotedName => "lex.unterminated_quoted_name",
            Self::UnterminatedBracket => "lex.unterminated_bracket",
            Self::IdentifierTooLong => "lex.identifier_too_long",
            Self::InvalidStructuredReference => "parse.invalid_structured_reference",
            Self::NestingLimitExceeded => "limit.nesting_depth",
            Self::NodeLimitExceeded => "limit.ast_nodes",
            Self::ArrayLimitExceeded => "limit.array_elements",
            Self::UnexpectedToken => "parse.unexpected_token",
            Self::UnexpectedEof => "parse.unexpected_eof",
            Self::ExpectedClosingParen => "parse.expected_closing_paren",
            Self::ExpectedClosingBrace => "parse.expected_closing_brace",
            Self::TrailingTokens => "parse.trailing_tokens",
            Self::InvalidReference => "parse.invalid_reference",
            Self::InvalidReferenceOperand => "parse.invalid_reference_operand",
            Self::InvalidArrayConstant => "parse.invalid_array_constant",
            Self::UnsupportedR1C1 => "parse.unsupported_r1c1",
        }
    }
}

impl fmt::Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A formula lexical, syntactic, or structured-reference error with a span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Classification of the error.
    pub kind: ParseErrorKind,
    /// Human-readable message describing the failure.
    pub message: String,
    /// Byte span in the original input where the error was detected.
    pub span: Span,
}

impl ParseError {
    /// Creates a new parse error.
    #[must_use]
    pub fn new(kind: ParseErrorKind, message: impl Into<String>, span: Span) -> Self {
        Self {
            kind,
            message: message.into(),
            span,
        }
    }

    /// Returns the error kind.
    #[must_use]
    pub const fn kind(&self) -> ParseErrorKind {
        self.kind
    }

    /// Returns the error span.
    #[must_use]
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Returns the human-readable message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the stable diagnostic code for this error category.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.kind.code()
    }

    /// Returns a copy of the error with its span shifted by `offset` bytes.
    #[must_use]
    pub(crate) fn shifted(mut self, offset: usize) -> Self {
        self.span = Span::new(
            self.span.start.saturating_add(offset),
            self.span.end.saturating_add(offset),
        );
        self
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}: {}", self.kind.code(), self.span, self.message)
    }
}

impl std::error::Error for ParseError {}
