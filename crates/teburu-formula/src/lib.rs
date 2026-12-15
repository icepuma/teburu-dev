//! Excel formula lexer, parser, AST, canonical printer, and structured-reference
//! parser for Teburu.
//!
//! This crate is a standalone, `std`-only, zero-external-dependency front end
//! (edition 2024, MSRV 1.88, `unsafe` forbidden). It performs no workbook I/O
//! and has no ambient dependencies. Another crate (or a later binder layer)
//! resolves names, sheets, tables, and functions against a workbook.
//!
//! # Pipeline
//!
//! 1. [`lexer`] tokenizes invariant English formula text into span-carrying
//!    tokens, including numbers, strings (`""` escapes), booleans, error
//!    literals, Unicode identifiers, A1 cell references with `$` flags,
//!    quoted/unquoted sheet qualifiers, external workbook brackets, 3D sheet
//!    ranges, bracket groups for structured references, operators, and
//!    whitespace context for intersection.
//! 2. [`parser`] produces an owned, arena-friendly recursive [`ast::Expr`]
//!    tree with byte [`Span`]s attached to every node. `parse_formula` accepts
//!    an optional leading `=`, and [`Formula`] retains the exact raw input
//!    while exposing canonical printing.
//! 3. [`structured`] parses and prints structured references (`Table1[Col]`,
//!    `[@Col]`, `Table1[[#Headers],[Col]]`, column ranges, escaped names).
//! 4. [`printer`] emits canonical formula text with minimal semantics-
//!    preserving parentheses and canonical number/string/sheet/structured
//!    escaping. Parse → print → parse yields a structurally equal AST
//!    (spans are ignored by `PartialEq`).
//! 5. [`metadata`] is the shared function-name metadata source for prefix
//!    stripping/add-back (`_xlfn.`, `_xlws.`, `_xlpm.`), future-function
//!    markers, and aliases.
//!
//! # Precedence and associativity
//!
//! Excel precedence, highest to lowest, is implemented as:
//!
//! 1. Reference operators: `:` range, whitespace intersection, parenthesized
//!    `,` union; postfix spill `#` and prefix implicit intersection `@` bind
//!    within references.
//! 2. Unary `+`/`-` (so `-1^2` parses as `(-1)^2` = 1, matching Excel docs).
//! 3. Postfix `%`.
//! 4. `^` exponentiation. Per Excel documentation, `^` is **left-associative**
//!    (`2^3^2` parses as `(2^3)^2`, not `2^(3^2)`).
//! 5. `*` and `/`.
//! 6. `+` and `-`.
//! 7. `&` concatenation.
//! 8. `=`, `<>`, `<`, `>`, `<=`, `>=` comparisons.
//!
//! All binary operators associate left-to-right. Spaces are significant only
//! where they separate reference-like operands (intersection); spaces around
//! operators are ignored.
//!
//! # R1C1 decision (non-goal for this front end)
//!
//! **Support for parsing R1C1 formula notation is NOT required now.** OOXML
//! stored formulas and the canonical printer use invariant A1 notation, so R1C1
//! translation/parsing is a documented non-goal for the parser front end; a
//! binder or translation layer may add it later if needed (for example for
//! VBA `.FormulaR1C1` object-model usage).
//!
//! To avoid silently misparsing R1C1 tokens as A1 references:
//!
//! * The lexer recognizes complete R1C1-style lexemes (`R1C1`, `RC1`,
//!   `R1C`, `R[1]C[-2]`, `RC[-1]`, ...) as [`lexer::TokenKind::R1C1`] rather
//!   than as A1 cell references.
//! * The parser rejects such tokens with
//!   [`ParseErrorKind::UnsupportedR1C1`] and an explicit span/message; it never
//!   reinterprets them as A1 addresses or structured references.
//! * Identifiers that merely contain R/C letters or digits but do not form a
//!   complete R1C1 reference (for example `Rate1` or `RC`) remain ordinary
//!   identifiers.
//! * Starting with `R` or `C` alone does not make a cell reference; only valid
//!   A1 cell forms within worksheet bounds (`A1..XFD1048576`) become cell-ref
//!   tokens. Cell-like words out of bounds (for example `XFE1` or `A1048577`)
//!   fall back to identifiers so the binder can diagnose them as names rather
//!   than panicking or truncating a reference.
//!
//! # Examples
//!
//! ```
//! use teburu_formula::{parse_formula, ExprKind};
//!
//! let formula = parse_formula("=SUM(A1:A3, _xlfn.XLOOKUP(B1, C1:C3, D1:D3))").unwrap();
//! assert!(matches!(formula.expr().kind, ExprKind::Call { .. }));
//! assert_eq!(
//!     formula.to_string(),
//!     "SUM(A1:A3,_xlfn.XLOOKUP(B1,C1:C3,D1:D3))"
//! );
//! ```
//!
//! ```
//! use teburu_formula::parse_formula;
//!
//! // Excel unary-minus-before-exponent precedence.
//! let formula = parse_formula("-1^2").unwrap();
//! assert_eq!(formula.to_string(), "-1^2");
//! // And left-associative exponentiation.
//! let left = parse_formula("2^3^2").unwrap();
//! assert_eq!(left.to_string(), "2^3^2");
//! ```

#![forbid(unsafe_code)]

pub mod ast;
mod brackets;
pub mod error;
pub mod lexer;
pub mod limits;
pub mod metadata;
pub mod parser;
pub mod printer;
pub mod span;
pub mod structured;
pub mod translate;

pub use ast::{
    ArrayConstant, BinaryOp, CellRef, ColumnRef, ERROR_LITERALS, ErrorLiteral, Expr, ExprKind,
    Formula, MAX_COLUMN, MAX_ROW, Name, ReferenceQualifier, RowRef, SheetRange, UnaryOp,
};
pub use error::{ParseError, ParseErrorKind};
pub use lexer::{CellRefToken, Lexer, Token, TokenKind, lex, lex_with_limits};
pub use limits::{
    DEFAULT_MAX_ARRAY_ELEMENTS, DEFAULT_MAX_AST_NODES, DEFAULT_MAX_FORMULA_BYTES,
    DEFAULT_MAX_IDENTIFIER_LEN, DEFAULT_MAX_NESTING_DEPTH, DEFAULT_MAX_NUMBER_LEN,
    DEFAULT_MAX_STRING_LEN, Limits,
};
pub use metadata::{
    FUNCTION_METADATA, FunctionMetadata, FunctionPrefix, XLFN_PREFIX, XLPM_PREFIX, XLWS_PREFIX,
    add_function_prefixes, canonical_function_base, format_function_prefixes,
    function_display_name, function_prefix_chain, is_future_function, lookup_function_metadata,
    normalize_function_name, parse_function_prefixes, resolve_function_alias,
    strip_function_prefixes,
};
pub use parser::{parse_formula, parse_formula_with_limits};
pub use printer::{format_number, print_expr, print_formula, write_expr};
pub use span::Span;
pub use structured::{
    StructuredColumn, StructuredCompoundItem, StructuredKeyword, StructuredReference,
    StructuredSpecifier, parse_structured_reference, print_structured_reference,
    write_structured_reference,
};
pub use translate::{
    TranslateFormulaError, TranslatedFormula, TranslationError, TranslationErrorKind,
    canonical_formula_text, canonical_formula_text_with_limits, expand_shared_formula,
    expand_shared_formula_with_limits, shift_coordinate, translate_ast, translate_formula,
    translate_formula_with_limits,
};

impl Formula {
    /// Parses a formula with default [`Limits`].
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        parse_formula(text)
    }

    /// Parses a formula with explicit limits.
    pub fn parse_with_limits(text: &str, limits: &Limits) -> Result<Self, ParseError> {
        parse_formula_with_limits(text, limits)
    }
}

impl std::str::FromStr for Formula {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_formula(s)
    }
}
