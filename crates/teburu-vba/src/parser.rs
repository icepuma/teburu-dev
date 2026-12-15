//! Recursive-descent parser for the VBA language slice.
//!
//! The parser consumes the tokens produced by [`crate::lexer`] and builds the
//! span-carrying AST in [`crate::ast`]. It is case-insensitive for keywords and
//! identifiers, handles type-declaration suffixes, line continuations,
//! comments, colon statement separators, labels, numeric line numbers, and
//! basic conditional-compilation directives (`#If`/`#ElseIf`/`#Else`/`#End If`
//! and `#Const`). Unsupported constructs produce typed diagnostics with source
//! spans. All recursion is bounded by [`ParserLimits`].

use std::collections::BTreeMap;
use std::fmt;

use teburu_core::Limits;

use crate::ast::{
    Arg, ArrayBound, AttributeDecl, BinaryOp, CaseClause, CasePattern, ComparisonOp, ConstDecl,
    ConstSpec, DoLoopStmt, EnumDecl, EnumMember, EventDecl, ExitKind, Expr, ExprKind, ExternalDecl,
    FileAccess, FileMode, FileStmt, ForEachStmt, ForStmt, IfBranch, IfStmt, JumpTarget, Literal,
    LoopConditionKind, Module, ModuleDecl, OnErrorAction, Parameter, PrintItem, PrintSeparator,
    Procedure, ReDimDecl, ResumeKind, SelectCaseStmt, Stmt, StmtKind, TypeRef, UdtDecl, UdtField,
    UnaryOp, VarDecl, VariableSpec, WhileStmt, WithStmt,
};
use crate::lexer::{Keyword, LexErrorKind, Lexer, LexerLimits, Span, Token, TokenKind};
use crate::module::{ModuleOptions, OptionCompare, PassMode, ProcedureKind, Visibility};

/// Parser resource limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParserLimits {
    /// Maximum accepted source size in bytes.
    pub max_source_bytes: usize,
    /// Maximum token count accepted from the lexer.
    pub max_tokens: usize,
    /// Maximum statement/expression nesting depth.
    pub max_nesting_depth: usize,
    /// Maximum AST node count per module.
    pub max_nodes: usize,
}

impl Default for ParserLimits {
    fn default() -> Self {
        Self {
            max_source_bytes: 16 * 1024 * 1024,
            max_tokens: 1_000_000,
            max_nesting_depth: 128,
            max_nodes: 200_000,
        }
    }
}

impl From<&Limits> for ParserLimits {
    fn from(limits: &Limits) -> Self {
        let defaults = Self::default();
        Self {
            max_source_bytes: usize::try_from(limits.max_input_bytes)
                .unwrap_or(usize::MAX)
                .min(defaults.max_source_bytes),
            max_tokens: usize::try_from(limits.max_vba_steps)
                .unwrap_or(usize::MAX)
                .min(defaults.max_tokens),
            max_nesting_depth: usize::try_from(limits.max_formula_depth)
                .unwrap_or(usize::MAX)
                .clamp(1, defaults.max_nesting_depth),
            max_nodes: usize::try_from(limits.max_formula_ast_nodes)
                .unwrap_or(usize::MAX)
                .max(64)
                .min(defaults.max_nodes),
        }
    }
}

impl ParserLimits {
    /// Validates that every limit is greater than zero.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] with [`ParseErrorKind::InvalidLimits`] naming the
    /// first zero-valued field.
    pub fn validate(&self) -> Result<(), ParseError> {
        for (field, value) in [
            ("max_source_bytes", self.max_source_bytes),
            ("max_tokens", self.max_tokens),
            ("max_nesting_depth", self.max_nesting_depth),
            ("max_nodes", self.max_nodes),
        ] {
            if value == 0 {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidLimits { field },
                    format!("parser limit '{field}' must be greater than zero"),
                    Span::new(0, 0, 1, 1, 1, 1),
                ));
            }
        }
        Ok(())
    }
}

/// Classification of parser errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParseErrorKind {
    /// Invalid parser limit configuration.
    InvalidLimits {
        /// Offending limit field name.
        field: &'static str,
    },
    /// Underlying lexical error.
    Lex(LexErrorKind),
    /// Token was not expected in this position.
    UnexpectedToken,
    /// Input ended before a required construct was complete.
    UnexpectedEnd,
    /// Invalid `Option` statement.
    InvalidOption,
    /// Malformed numeric literal.
    InvalidNumber,
    /// Missing closing `End ...` keyword.
    MissingEnd,
    /// Malformed declaration header.
    InvalidDeclaration,
    /// Malformed statement.
    InvalidStatement,
    /// Malformed expression.
    InvalidExpression,
    /// Maximum nesting depth exceeded.
    NestingTooDeep,
    /// Maximum AST node count exceeded.
    TooManyNodes,
    /// `AddressOf` is not supported in this sandboxed slice.
    UnsupportedAddressOf,
    /// Another explicitly unsupported construct.
    UnsupportedConstruct,
}

impl ParseErrorKind {
    /// Returns the stable diagnostic code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidLimits { .. } => "vba.parse.invalid_limits",
            Self::Lex(kind) => kind.code(),
            Self::UnexpectedToken => "vba.parse.unexpected_token",
            Self::UnexpectedEnd => "vba.parse.unexpected_end",
            Self::InvalidOption => "vba.parse.invalid_option",
            Self::InvalidNumber => "vba.parse.invalid_number",
            Self::MissingEnd => "vba.parse.missing_end",
            Self::InvalidDeclaration => "vba.parse.invalid_declaration",
            Self::InvalidStatement => "vba.parse.invalid_statement",
            Self::InvalidExpression => "vba.parse.invalid_expression",
            Self::NestingTooDeep => "vba.parse.nesting_too_deep",
            Self::TooManyNodes => "vba.parse.too_many_nodes",
            Self::UnsupportedAddressOf => "vba.parse.unsupported_address_of",
            Self::UnsupportedConstruct => "vba.parse.unsupported_construct",
        }
    }
}

/// Typed parser error with source location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Error classification.
    pub kind: ParseErrorKind,
    /// Human-readable description.
    pub message: String,
    /// Source span where the error was detected.
    pub span: Span,
}

impl ParseError {
    fn new(kind: ParseErrorKind, message: impl Into<String>, span: Span) -> Self {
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

impl fmt::Display for ParseError {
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

impl std::error::Error for ParseError {}

/// Parses a VBA module source with default parser limits.
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered in source order.
pub fn parse_module(source: &str) -> Result<Module, ParseError> {
    parse_module_with_limits(source, &ParserLimits::default())
}

/// Parses a VBA module source with explicit parser limits.
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered in source order.
pub fn parse_module_with_limits(source: &str, limits: &ParserLimits) -> Result<Module, ParseError> {
    parse_module_with_options(source, limits, false)
}

/// Parses a module with structured VFS file statements (`Open`, `Print #`, ...)
/// instead of legacy unsupported placeholders.
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered in source order.
pub fn parse_module_structured(source: &str, limits: &ParserLimits) -> Result<Module, ParseError> {
    parse_module_with_options(source, limits, true)
}

fn parse_module_with_options(
    source: &str,
    limits: &ParserLimits,
    structured_files: bool,
) -> Result<Module, ParseError> {
    limits.validate()?;
    let eof_span = Span::new(
        source.len(),
        source.len(),
        u32::try_from(source.lines().count().max(1)).unwrap_or(u32::MAX),
        1,
        u32::try_from(source.lines().count().max(1)).unwrap_or(u32::MAX),
        1,
    );
    if source.len() > limits.max_source_bytes {
        return Err(ParseError::new(
            ParseErrorKind::Lex(LexErrorKind::SourceTooLong),
            format!(
                "source is {} bytes, exceeding limit {}",
                source.len(),
                limits.max_source_bytes
            ),
            Span::new(0, 0, 1, 1, 1, 1),
        ));
    }
    let processed = preprocess_conditional_compilation(source, limits)?;
    let lexer_limits = LexerLimits {
        max_source_bytes: limits.max_source_bytes,
        max_tokens: limits.max_tokens,
        max_identifier_bytes: 1024,
        max_literal_bytes: 64 * 1024,
    };
    let lexed = Lexer::with_limits(&processed, lexer_limits).tokenize();
    if let Some(error) = lexed.errors.into_iter().next() {
        return Err(ParseError::new(
            ParseErrorKind::Lex(error.kind),
            error.message,
            error.span,
        ));
    }
    let tokens: Vec<Token> = lexed
        .tokens
        .into_iter()
        .filter(|token| !matches!(token.kind, TokenKind::Comment | TokenKind::LineContinuation))
        .collect();
    let mut parser = Parser {
        tokens,
        pos: 0,
        limits: limits.clone(),
        node_count: 0,
        depth: 0,
        eof_span,
        structured_files,
    };
    parser.parse_module_inner()
}

/// Parses a module with explicit parser limits and structured file statements,
/// returning the AST together with the metadata module name when absent.
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered in source order.
pub fn parse_module_named_structured(
    source: &str,
    module_name: Option<&str>,
    limits: &ParserLimits,
) -> Result<Module, ParseError> {
    let mut module = parse_module_structured(source, limits)?;
    if module.name.is_none() {
        module.name = module_name.map(str::to_string);
    }
    Ok(module)
}

/// Parses a module and returns the AST together with the module name supplied
/// by metadata (useful when source lacks `Attribute VB_Name`).
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered in source order.
pub fn parse_module_named(
    source: &str,
    module_name: Option<&str>,
    limits: &ParserLimits,
) -> Result<Module, ParseError> {
    let mut module = parse_module_with_limits(source, limits)?;
    if module.name.is_none() {
        module.name = module_name.map(str::to_string);
    }
    Ok(module)
}

// ---------------------------------------------------------------------------
// Conditional compilation preprocessor
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum CondValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

impl CondValue {
    fn truthy(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0,
            Self::Text(value) => !value.is_empty(),
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Bool(value) => Some(if *value { -1.0 } else { 0.0 }),
            Self::Number(value) => Some(*value),
            Self::Text(_) => None,
        }
    }
}

fn preprocess_conditional_compilation(
    source: &str,
    limits: &ParserLimits,
) -> Result<String, ParseError> {
    let mut output = String::with_capacity(source.len());
    let mut stack: Vec<CondBranch> = Vec::new();
    let mut constants: BTreeMap<String, CondValue> = BTreeMap::new();
    constants.insert("vba7".to_string(), CondValue::Bool(true));
    constants.insert("vba6".to_string(), CondValue::Bool(true));
    constants.insert("win32".to_string(), CondValue::Bool(false));
    constants.insert("win64".to_string(), CondValue::Bool(false));
    constants.insert("mac".to_string(), CondValue::Bool(false));

    let mut line_number = 0u32;
    let mut offset = 0usize;
    for raw_line in source.split_inclusive('\n') {
        line_number = line_number.saturating_add(1);
        let line_start = offset;
        offset += raw_line.len();
        let line_body = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or_else(|| raw_line.strip_suffix('\n').unwrap_or(raw_line));
        let newline = &raw_line[line_body.len()..];
        let trimmed = line_body.trim_start();
        let span = Span::new(
            line_start,
            line_start + line_body.len(),
            line_number,
            1,
            line_number,
            u32::try_from(line_body.chars().count() + 1).unwrap_or(u32::MAX),
        );
        let directive = trimmed
            .strip_prefix('#')
            .map(str::trim_start)
            .and_then(|rest| {
                let word_len = rest
                    .chars()
                    .take_while(|ch| ch.is_ascii_alphabetic())
                    .map(char::len_utf8)
                    .sum::<usize>();
                if word_len == 0 {
                    None
                } else {
                    Some((&rest[..word_len], rest[word_len..].trim_start()))
                }
            });
        let active = stack.last().is_none_or(|branch| branch.active);
        if let Some((word, rest)) = directive {
            if word.eq_ignore_ascii_case("if") {
                let parent_active = active;
                let condition_text = strip_trailing_then(rest);
                let condition = if parent_active {
                    eval_cond_expr(condition_text, &constants, span)?
                } else {
                    CondValue::Bool(false)
                };
                let cond_true = condition.truthy();
                stack.push(CondBranch {
                    parent_active,
                    branch_taken: cond_true,
                    active: parent_active && cond_true,
                });
                append_spaces(&mut output, line_body, newline);
                continue;
            }
            if word.eq_ignore_ascii_case("elseif") {
                let Some(branch) = stack.last_mut() else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "#ElseIf without matching #If",
                        span,
                    ));
                };
                let parent_active = branch.parent_active;
                let already_taken = branch.branch_taken;
                let condition = if parent_active && !already_taken {
                    eval_cond_expr(strip_trailing_then(rest), &constants, span)?
                } else {
                    CondValue::Bool(false)
                };
                let cond_true = condition.truthy();
                branch.active = parent_active && !already_taken && cond_true;
                branch.branch_taken = already_taken || cond_true;
                append_spaces(&mut output, line_body, newline);
                continue;
            }
            if word.eq_ignore_ascii_case("else") {
                let Some(branch) = stack.last_mut() else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "#Else without matching #If",
                        span,
                    ));
                };
                let parent_active = branch.parent_active;
                let already_taken = branch.branch_taken;
                branch.active = parent_active && !already_taken;
                branch.branch_taken = true;
                append_spaces(&mut output, line_body, newline);
                continue;
            }
            if word.eq_ignore_ascii_case("end") {
                let is_if = rest
                    .split_whitespace()
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("if"));
                if is_if {
                    if stack.pop().is_none() {
                        return Err(ParseError::new(
                            ParseErrorKind::InvalidStatement,
                            "#End If without matching #If",
                            span,
                        ));
                    }
                    append_spaces(&mut output, line_body, newline);
                    continue;
                }
            }
            if word.eq_ignore_ascii_case("const") {
                if active {
                    parse_cond_const(rest, &mut constants, span)?;
                }
                append_spaces(&mut output, line_body, newline);
                continue;
            }
            if active {
                return Err(ParseError::new(
                    ParseErrorKind::UnsupportedConstruct,
                    format!("unsupported preprocessor directive '#{word}'"),
                    span,
                ));
            }
        }
        if active {
            output.push_str(line_body);
            output.push_str(newline);
        } else {
            append_spaces(&mut output, line_body, newline);
        }
    }
    if !stack.is_empty() {
        return Err(ParseError::new(
            ParseErrorKind::MissingEnd,
            "unterminated #If directive",
            eof_line_span(source, line_number.max(1)),
        ));
    }
    debug_assert!(output.len() <= source.len().max(source.len() + 16));
    let _ = limits;
    Ok(output)
}

fn eof_line_span(source: &str, line: u32) -> Span {
    Span::new(source.len(), source.len(), line, 1, line, 1)
}

fn append_spaces(output: &mut String, line_body: &str, newline: &str) {
    for ch in line_body.chars() {
        if ch == '\t' {
            output.push('\t');
        } else {
            output.push(' ');
        }
    }
    output.push_str(newline);
}

fn strip_trailing_then(rest: &str) -> &str {
    let trimmed = rest.trim_end();
    if trimmed.len() >= 4
        && trimmed
            .get(trimmed.len() - 4..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case("then"))
        && trimmed[..trimmed.len() - 4]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        trimmed[..trimmed.len() - 4].trim()
    } else {
        trimmed
    }
}

struct CondBranch {
    parent_active: bool,
    branch_taken: bool,
    active: bool,
}

fn parse_cond_const(
    rest: &str,
    constants: &mut BTreeMap<String, CondValue>,
    span: Span,
) -> Result<(), ParseError> {
    let Some((name, value)) = rest.split_once('=') else {
        return Err(ParseError::new(
            ParseErrorKind::InvalidStatement,
            "#Const requires Name = expression",
            span,
        ));
    };
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
        return Err(ParseError::new(
            ParseErrorKind::InvalidStatement,
            "invalid #Const name",
            span,
        ));
    }
    let value = eval_cond_expr(value.trim(), constants, span)?;
    constants.insert(name.to_ascii_lowercase(), value);
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
enum CondToken {
    LParen,
    RParen,
    Not,
    And,
    Or,
    Xor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Ident(String),
    Number(f64),
    Text(String),
}

fn tokenize_cond(text: &str) -> Vec<CondToken> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
        } else if ch == '(' {
            tokens.push(CondToken::LParen);
            index += 1;
        } else if ch == ')' {
            tokens.push(CondToken::RParen);
            index += 1;
        } else if ch == '=' {
            tokens.push(CondToken::Eq);
            index += 1;
        } else if ch == '<' {
            if chars.get(index + 1) == Some(&'>') {
                tokens.push(CondToken::Ne);
                index += 2;
            } else if chars.get(index + 1) == Some(&'=') {
                tokens.push(CondToken::Le);
                index += 2;
            } else {
                tokens.push(CondToken::Lt);
                index += 1;
            }
        } else if ch == '>' {
            if chars.get(index + 1) == Some(&'=') {
                tokens.push(CondToken::Ge);
                index += 2;
            } else {
                tokens.push(CondToken::Gt);
                index += 1;
            }
        } else if ch == '+' {
            tokens.push(CondToken::Plus);
            index += 1;
        } else if ch == '-' {
            tokens.push(CondToken::Minus);
            index += 1;
        } else if ch == '*' {
            tokens.push(CondToken::Star);
            index += 1;
        } else if ch == '/' {
            tokens.push(CondToken::Slash);
            index += 1;
        } else if ch == '"' {
            index += 1;
            let mut value = String::new();
            while index < chars.len() {
                if chars[index] == '"' {
                    if chars.get(index + 1) == Some(&'"') {
                        value.push('"');
                        index += 2;
                    } else {
                        index += 1;
                        break;
                    }
                } else {
                    value.push(chars[index]);
                    index += 1;
                }
            }
            tokens.push(CondToken::Text(value));
        } else if ch.is_ascii_digit() {
            let start = index;
            while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            tokens.push(CondToken::Number(raw.parse::<f64>().unwrap_or(0.0)));
        } else if ch.is_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
            let ident: String = chars[start..index].iter().collect();
            let lower = ident.to_ascii_lowercase();
            tokens.push(match lower.as_str() {
                "not" => CondToken::Not,
                "and" => CondToken::And,
                "or" => CondToken::Or,
                "xor" => CondToken::Xor,
                _ => CondToken::Ident(ident),
            });
        } else {
            index += 1;
        }
    }
    tokens
}

fn eval_cond_expr(
    text: &str,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let tokens = tokenize_cond(text);
    if tokens.is_empty() {
        return Err(ParseError::new(
            ParseErrorKind::InvalidStatement,
            "empty conditional compilation expression",
            span,
        ));
    }
    let mut pos = 0usize;
    let value = cond_or(&tokens, &mut pos, constants, span)?;
    if pos != tokens.len() {
        return Err(ParseError::new(
            ParseErrorKind::InvalidStatement,
            "trailing tokens in conditional compilation expression",
            span,
        ));
    }
    Ok(value)
}

fn cond_or(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let mut left = cond_xor(tokens, pos, constants, span)?;
    while tokens.get(*pos) == Some(&CondToken::Or) {
        *pos += 1;
        let right = cond_xor(tokens, pos, constants, span)?;
        left = CondValue::Bool(left.truthy() || right.truthy());
    }
    Ok(left)
}

fn cond_xor(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let mut left = cond_and(tokens, pos, constants, span)?;
    while tokens.get(*pos) == Some(&CondToken::Xor) {
        *pos += 1;
        let right = cond_and(tokens, pos, constants, span)?;
        left = CondValue::Bool(left.truthy() ^ right.truthy());
    }
    Ok(left)
}

fn cond_and(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let mut left = cond_cmp(tokens, pos, constants, span)?;
    while tokens.get(*pos) == Some(&CondToken::And) {
        *pos += 1;
        let right = cond_cmp(tokens, pos, constants, span)?;
        left = CondValue::Bool(left.truthy() && right.truthy());
    }
    Ok(left)
}

fn cond_cmp(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let left = cond_add(tokens, pos, constants, span)?;
    let op = match tokens.get(*pos) {
        Some(
            token @ (CondToken::Eq
            | CondToken::Ne
            | CondToken::Lt
            | CondToken::Le
            | CondToken::Gt
            | CondToken::Ge),
        ) => token.clone(),
        _ => return Ok(left),
    };
    *pos += 1;
    let right = cond_add(tokens, pos, constants, span)?;
    let ordering = match (&left, &right) {
        (CondValue::Text(a), CondValue::Text(b)) => a.cmp(b),
        _ => {
            let a = left.as_f64().unwrap_or(0.0);
            let b = right.as_f64().unwrap_or(0.0);
            a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
        }
    };
    let result = match op {
        CondToken::Eq => ordering == std::cmp::Ordering::Equal,
        CondToken::Ne => ordering != std::cmp::Ordering::Equal,
        CondToken::Lt => ordering == std::cmp::Ordering::Less,
        CondToken::Le => ordering != std::cmp::Ordering::Greater,
        CondToken::Gt => ordering == std::cmp::Ordering::Greater,
        CondToken::Ge => ordering != std::cmp::Ordering::Less,
        _ => false,
    };
    Ok(CondValue::Bool(result))
}

fn cond_add(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let mut left = cond_mul(tokens, pos, constants, span)?;
    loop {
        let op = match tokens.get(*pos) {
            Some(CondToken::Plus) => '+',
            Some(CondToken::Minus) => '-',
            _ => break,
        };
        *pos += 1;
        let right = cond_mul(tokens, pos, constants, span)?;
        match (&left, &right) {
            (CondValue::Text(a), CondValue::Text(b)) if op == '+' => {
                left = CondValue::Text(format!("{a}{b}"));
            }
            _ => {
                let a = left.as_f64().unwrap_or(0.0);
                let b = right.as_f64().unwrap_or(0.0);
                left = CondValue::Number(if op == '+' { a + b } else { a - b });
            }
        }
    }
    Ok(left)
}

fn cond_mul(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    let mut left = cond_unary(tokens, pos, constants, span)?;
    loop {
        let op = match tokens.get(*pos) {
            Some(CondToken::Star) => '*',
            Some(CondToken::Slash) => '/',
            _ => break,
        };
        *pos += 1;
        let right = cond_unary(tokens, pos, constants, span)?;
        let a = left.as_f64().unwrap_or(0.0);
        let b = right.as_f64().unwrap_or(0.0);
        left = CondValue::Number(if op == '*' {
            a * b
        } else if b == 0.0 {
            0.0
        } else {
            a / b
        });
    }
    Ok(left)
}

fn cond_unary(
    tokens: &[CondToken],
    pos: &mut usize,
    constants: &BTreeMap<String, CondValue>,
    span: Span,
) -> Result<CondValue, ParseError> {
    match tokens.get(*pos) {
        Some(CondToken::Not) => {
            *pos += 1;
            let value = cond_unary(tokens, pos, constants, span)?;
            Ok(CondValue::Bool(!value.truthy()))
        }
        Some(CondToken::Minus) => {
            *pos += 1;
            let value = cond_unary(tokens, pos, constants, span)?;
            Ok(CondValue::Number(-value.as_f64().unwrap_or(0.0)))
        }
        Some(CondToken::Plus) => {
            *pos += 1;
            cond_unary(tokens, pos, constants, span)
        }
        Some(CondToken::LParen) => {
            *pos += 1;
            let value = cond_or(tokens, pos, constants, span)?;
            if tokens.get(*pos) != Some(&CondToken::RParen) {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidExpression,
                    "missing ')' in conditional compilation expression",
                    span,
                ));
            }
            *pos += 1;
            Ok(value)
        }
        Some(CondToken::Number(value)) => {
            *pos += 1;
            Ok(CondValue::Number(*value))
        }
        Some(CondToken::Text(value)) => {
            *pos += 1;
            Ok(CondValue::Text(value.clone()))
        }
        Some(CondToken::Ident(name)) => {
            *pos += 1;
            Ok(constants
                .get(&name.to_ascii_lowercase())
                .cloned()
                .unwrap_or(CondValue::Bool(false)))
        }
        _ => Err(ParseError::new(
            ParseErrorKind::InvalidExpression,
            "invalid conditional compilation expression",
            span,
        )),
    }
}

// ---------------------------------------------------------------------------
// Parser implementation
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    limits: ParserLimits,
    node_count: usize,
    depth: usize,
    eof_span: Span,
    structured_files: bool,
}

impl Parser {
    fn parse_module_inner(&mut self) -> Result<Module, ParseError> {
        let mut module = Module {
            name: None,
            attributes: Vec::new(),
            options: ModuleOptions::default(),
            declarations: Vec::new(),
        };
        loop {
            self.skip_separators();
            let Some(token) = self.peek() else {
                break;
            };
            match &token.kind {
                TokenKind::Keyword(Keyword::Attribute) => {
                    let attribute = self.parse_attribute()?;
                    if attribute.name.eq_ignore_ascii_case("VB_Name") {
                        module.name = Some(attribute.value.clone());
                    }
                    module.attributes.push(attribute);
                    self.expect_line_end()?;
                }
                TokenKind::Keyword(Keyword::Option) => {
                    self.parse_option(&mut module.options)?;
                    self.expect_line_end()?;
                }
                TokenKind::Keyword(Keyword::Implements) => {
                    let span = self.advance().span;
                    let name = self.parse_type_word()?;
                    let end = self.prev_span();
                    module.declarations.push(ModuleDecl::Implements {
                        name,
                        span: merge(span, end),
                    });
                    self.expect_line_end()?;
                }
                _ => {
                    let decl = self.parse_module_decl()?;
                    module.declarations.push(decl);
                }
            }
            self.skip_separators();
        }
        Ok(module)
    }

    // ----- token helpers ---------------------------------------------------

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
    }

    fn peek_kind(&self) -> Option<&TokenKind> {
        self.peek().map(|token| &token.kind)
    }

    fn peek_keyword(&self, keyword: Keyword) -> bool {
        self.peek().is_some_and(|token| token.is_keyword(keyword))
    }

    fn peek_ident_text(&self, text: &str) -> bool {
        self.peek().is_some_and(|token| {
            matches!(token.kind, TokenKind::Identifier) && token.text.eq_ignore_ascii_case(text)
        })
    }

    fn current_span(&self) -> Span {
        self.peek().map_or(self.eof_span, |token| token.span)
    }

    fn prev_span(&self) -> Span {
        self.pos
            .checked_sub(1)
            .and_then(|index| self.tokens.get(index))
            .map_or(self.eof_span, |token| token.span)
    }

    fn advance(&mut self) -> Token {
        let token = self.tokens.get(self.pos).cloned().unwrap_or_else(|| Token {
            kind: TokenKind::Newline,
            text: String::new(),
            span: self.eof_span,
        });
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        token
    }

    fn at_eof(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn check_at(&self, kind: &TokenKind) -> bool {
        self.peek_kind() == Some(kind)
    }

    fn consume_kind(&mut self, kind: &TokenKind) -> bool {
        if self.check_at(kind) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn consume_keyword(&mut self, keyword: Keyword) -> bool {
        if self.peek_keyword(keyword) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_kind(&mut self, kind: &TokenKind, expected: &str) -> Result<Token, ParseError> {
        if self.check_at(kind) {
            Ok(self.advance())
        } else {
            let span = self.current_span();
            Err(ParseError::new(
                if self.at_eof() {
                    ParseErrorKind::UnexpectedEnd
                } else {
                    ParseErrorKind::UnexpectedToken
                },
                format!("expected {expected}"),
                span,
            ))
        }
    }

    fn expect_keyword(&mut self, keyword: Keyword, expected: &str) -> Result<Token, ParseError> {
        if self.peek_keyword(keyword) {
            Ok(self.advance())
        } else {
            let span = self.current_span();
            Err(ParseError::new(
                if self.at_eof() {
                    ParseErrorKind::UnexpectedEnd
                } else {
                    ParseErrorKind::UnexpectedToken
                },
                format!("expected {expected}"),
                span,
            ))
        }
    }

    fn expect_line_end(&mut self) -> Result<(), ParseError> {
        if self.at_eof() || self.check_at(&TokenKind::Newline) {
            self.consume_kind(&TokenKind::Newline);
            Ok(())
        } else if self.check_at(&TokenKind::Colon) {
            self.consume_kind(&TokenKind::Colon);
            Ok(())
        } else {
            let token = self.advance();
            Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!("unexpected token '{}' at end of statement", token.text),
                token.span,
            ))
        }
    }

    fn skip_separators(&mut self) {
        while self.check_at(&TokenKind::Newline) || self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        }
    }

    fn skip_to_line_end(&mut self) {
        while !self.at_eof() && !self.check_at(&TokenKind::Newline) {
            self.pos += 1;
        }
        self.consume_kind(&TokenKind::Newline);
    }

    fn bump_node(&mut self, span: Span) -> Result<(), ParseError> {
        self.node_count += 1;
        if self.node_count > self.limits.max_nodes {
            return Err(ParseError::new(
                ParseErrorKind::TooManyNodes,
                format!("AST node count exceeds limit {}", self.limits.max_nodes),
                span,
            ));
        }
        Ok(())
    }

    fn enter_depth(&mut self, span: Span) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > self.limits.max_nesting_depth {
            self.depth -= 1;
            return Err(ParseError::new(
                ParseErrorKind::NestingTooDeep,
                format!(
                    "nesting depth exceeds limit {}",
                    self.limits.max_nesting_depth
                ),
                span,
            ));
        }
        Ok(())
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_identifier_token(
        &mut self,
        context: &str,
    ) -> Result<(String, Option<char>, Span), ParseError> {
        let token = self.peek().cloned();
        let Some(token) = token else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                format!("expected identifier for {context}"),
                self.eof_span,
            ));
        };
        match token.kind {
            TokenKind::Identifier => {
                self.pos += 1;
                let (name, suffix) = split_identifier_suffix(&token.text);
                if name.is_empty() {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidDeclaration,
                        format!("invalid identifier for {context}"),
                        token.span,
                    ));
                }
                Ok((name, suffix, token.span))
            }
            TokenKind::Keyword(keyword) if keyword_is_contextual_name(keyword) => {
                self.pos += 1;
                let (name, suffix) = split_identifier_suffix(&token.text);
                Ok((name, suffix, token.span))
            }
            _ => Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!("expected identifier for {context}, found '{}'", token.text),
                token.span,
            )),
        }
    }

    fn parse_plain_identifier(&mut self, context: &str) -> Result<(String, Span), ParseError> {
        let token = self.peek().cloned();
        let Some(token) = token else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                format!("expected identifier for {context}"),
                self.eof_span,
            ));
        };
        match token.kind {
            TokenKind::Identifier => {
                self.pos += 1;
                Ok((token.text, token.span))
            }
            TokenKind::Keyword(_) => {
                self.pos += 1;
                Ok((token.text, token.span))
            }
            _ => Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!("expected identifier for {context}, found '{}'", token.text),
                token.span,
            )),
        }
    }

    fn parse_type_word(&mut self) -> Result<String, ParseError> {
        let (name, span) = self.parse_plain_identifier("type name")?;
        let _ = span;
        Ok(name)
    }

    // ----- module header items --------------------------------------------

    fn parse_attribute(&mut self) -> Result<AttributeDecl, ParseError> {
        let start = self.expect_keyword(Keyword::Attribute, "Attribute")?.span;
        let (name, _) = self.parse_plain_identifier("attribute name")?;
        self.expect_kind(&TokenKind::Eq, "'='")?;
        let value = if let Some(token) = self.peek() {
            match &token.kind {
                TokenKind::StringLiteral(text) => {
                    let text = text.clone();
                    self.pos += 1;
                    text
                }
                _ => {
                    let mut parts = Vec::new();
                    while let Some(token) = self.peek() {
                        if matches!(token.kind, TokenKind::Newline | TokenKind::Colon) {
                            break;
                        }
                        parts.push(token.text.clone());
                        self.pos += 1;
                    }
                    parts.join(" ")
                }
            }
        } else {
            String::new()
        };
        let span = merge(start, self.prev_span());
        Ok(AttributeDecl { name, value, span })
    }

    fn parse_option(&mut self, options: &mut ModuleOptions) -> Result<(), ParseError> {
        let start = self.expect_keyword(Keyword::Option, "Option")?.span;
        let Some(token) = self.peek().cloned() else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                "expected option name after Option",
                start,
            ));
        };
        if token.is_keyword(Keyword::Explicit) {
            self.pos += 1;
            options.explicit = true;
        } else if token.is_keyword(Keyword::Base) {
            self.pos += 1;
            let value = self.advance();
            match &value.kind {
                TokenKind::Number(number)
                    if number.raw.trim_end_matches(['%', '&', '!']) == "0" =>
                {
                    options.base = 0;
                }
                TokenKind::Number(number)
                    if number.raw.trim_end_matches(['%', '&', '!']) == "1" =>
                {
                    options.base = 1;
                }
                _ => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidOption,
                        "Option Base must be 0 or 1",
                        value.span,
                    ));
                }
            }
        } else if token.is_keyword(Keyword::Compare) {
            self.pos += 1;
            let value = self.advance();
            if value.is_keyword(Keyword::Binary) {
                options.compare = OptionCompare::Binary;
            } else if value.text.eq_ignore_ascii_case("text") {
                options.compare = OptionCompare::Text;
            } else if value.is_keyword(Keyword::Database)
                || value.text.eq_ignore_ascii_case("database")
            {
                options.compare = OptionCompare::Database;
            } else {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidOption,
                    "Option Compare must be Binary, Text, or Database",
                    value.span,
                ));
            }
        } else if token.is_keyword(Keyword::Private) {
            self.pos += 1;
            let module = self.expect_keyword(Keyword::Module, "Module")?;
            let _ = module;
            options.private_module = true;
        } else {
            return Err(ParseError::new(
                ParseErrorKind::InvalidOption,
                format!("unsupported Option '{}'", token.text),
                token.span,
            ));
        }
        Ok(())
    }

    // ----- module declarations --------------------------------------------

    fn parse_module_decl(&mut self) -> Result<ModuleDecl, ParseError> {
        let start_span = self.current_span();
        self.bump_node(start_span)?;
        self.enter_depth(start_span)?;
        let result = self.parse_module_decl_inner();
        self.leave_depth();
        result
    }

    fn parse_module_decl_inner(&mut self) -> Result<ModuleDecl, ParseError> {
        let start = self.current_span();
        let mut visibility: Option<Visibility> = None;
        let mut is_static = false;
        let mut is_with_events = false;
        let mut is_default = false;
        loop {
            if self.consume_keyword(Keyword::Public) {
                visibility = Some(Visibility::Public);
            } else if self.consume_keyword(Keyword::Private) {
                visibility = Some(Visibility::Private);
            } else if self.consume_keyword(Keyword::Friend) {
                visibility = Some(Visibility::Friend);
            } else if self.consume_keyword(Keyword::Static) {
                is_static = true;
            } else if self.consume_keyword(Keyword::WithEvents) {
                is_with_events = true;
            } else if self.peek_ident_text("default") {
                self.pos += 1;
                is_default = true;
            } else {
                break;
            }
        }
        let keyword = self.peek().cloned();
        let Some(keyword) = keyword else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                "expected declaration",
                start,
            ));
        };
        match &keyword.kind {
            TokenKind::Keyword(Keyword::Declare) => {
                let decl = self.parse_declare(start, visibility.unwrap_or(Visibility::Public))?;
                Ok(ModuleDecl::Declare(decl))
            }
            TokenKind::Keyword(Keyword::Sub) => {
                let proc = self.parse_procedure(
                    start,
                    ProcedureKind::Sub,
                    visibility.unwrap_or(Visibility::Public),
                    is_static,
                    is_default,
                )?;
                Ok(ModuleDecl::Procedure(proc))
            }
            TokenKind::Keyword(Keyword::Function) => {
                let proc = self.parse_procedure(
                    start,
                    ProcedureKind::Function,
                    visibility.unwrap_or(Visibility::Public),
                    is_static,
                    is_default,
                )?;
                Ok(ModuleDecl::Procedure(proc))
            }
            TokenKind::Keyword(Keyword::Property) => {
                self.pos += 1;
                let accessor = self.peek().cloned();
                let Some(accessor) = accessor else {
                    return Err(ParseError::new(
                        ParseErrorKind::UnexpectedEnd,
                        "expected Get, Let, or Set after Property",
                        start,
                    ));
                };
                let kind = if accessor.is_keyword(Keyword::Get) {
                    ProcedureKind::PropertyGet
                } else if accessor.is_keyword(Keyword::Let) {
                    ProcedureKind::PropertyLet
                } else if accessor.is_keyword(Keyword::Set) {
                    ProcedureKind::PropertySet
                } else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidDeclaration,
                        "expected Get, Let, or Set after Property",
                        accessor.span,
                    ));
                };
                self.pos += 1;
                let proc = self.parse_procedure(
                    start,
                    kind,
                    visibility.unwrap_or(Visibility::Public),
                    is_static,
                    is_default,
                )?;
                Ok(ModuleDecl::Procedure(proc))
            }
            TokenKind::Keyword(Keyword::Event) => {
                let event = self.parse_event(start, visibility.unwrap_or(Visibility::Public))?;
                Ok(ModuleDecl::Event(event))
            }
            TokenKind::Keyword(Keyword::Dim)
            | TokenKind::Keyword(Keyword::Const)
            | TokenKind::Keyword(Keyword::Type)
            | TokenKind::Keyword(Keyword::Enum) => {
                if keyword.is_keyword(Keyword::Const) {
                    self.pos += 1;
                    let decl = self.parse_const_decl(start, visibility)?;
                    Ok(ModuleDecl::Const(decl))
                } else if keyword.is_keyword(Keyword::Type) {
                    let decl = self.parse_udt(start, visibility)?;
                    Ok(ModuleDecl::Type(decl))
                } else if keyword.is_keyword(Keyword::Enum) {
                    let decl = self.parse_enum(start, visibility)?;
                    Ok(ModuleDecl::Enum(decl))
                } else {
                    self.pos += 1;
                    let var =
                        self.parse_var_decl_rest(start, visibility, is_with_events, is_static)?;
                    Ok(ModuleDecl::Variable(var))
                }
            }
            TokenKind::Identifier if visibility.is_some() || is_with_events || is_static => {
                let var = self.parse_var_decl_rest(start, visibility, is_with_events, is_static)?;
                Ok(ModuleDecl::Variable(var))
            }
            TokenKind::Keyword(Keyword::Implements) => {
                self.pos += 1;
                let name = self.parse_type_word()?;
                let span = merge(start, self.prev_span());
                self.expect_line_end()?;
                Ok(ModuleDecl::Implements { name, span })
            }
            _ => Err(ParseError::new(
                ParseErrorKind::InvalidDeclaration,
                format!("unexpected token '{}' in module declaration", keyword.text),
                keyword.span,
            )),
        }
    }

    fn parse_var_decl_rest(
        &mut self,
        start: Span,
        visibility: Option<Visibility>,
        is_with_events: bool,
        is_static: bool,
    ) -> Result<VarDecl, ParseError> {
        let decls = self.parse_variable_specs()?;
        let span = merge(start, self.prev_span());
        self.expect_line_end()?;
        Ok(VarDecl {
            visibility,
            is_with_events,
            is_static,
            decls,
            span,
        })
    }

    fn parse_variable_specs(&mut self) -> Result<Vec<VariableSpec>, ParseError> {
        let mut specs = Vec::new();
        loop {
            specs.push(self.parse_variable_spec()?);
            if !self.consume_kind(&TokenKind::Comma) {
                break;
            }
            if self.check_at(&TokenKind::Newline) || self.at_eof() {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidDeclaration,
                    "expected variable name after ','",
                    self.current_span(),
                ));
            }
        }
        Ok(specs)
    }

    fn parse_variable_spec(&mut self) -> Result<VariableSpec, ParseError> {
        let (name, suffix, start) = self.parse_identifier_token("variable name")?;
        let mut is_array = false;
        let mut bounds = None;
        if self.consume_kind(&TokenKind::LParen) {
            is_array = true;
            if self.consume_kind(&TokenKind::RParen) {
                bounds = Some(Vec::new());
            } else {
                let mut parsed = Vec::new();
                loop {
                    let bound = self.parse_array_bound()?;
                    parsed.push(bound);
                    if !self.consume_kind(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect_kind(&TokenKind::RParen, "')'")?;
                bounds = Some(parsed);
            }
        }
        let type_name = if self.consume_keyword(Keyword::As) {
            Some(self.parse_type_ref()?)
        } else {
            None
        };
        let span = merge(start, self.prev_span());
        Ok(VariableSpec {
            name,
            suffix,
            is_array,
            bounds,
            type_name,
            span,
        })
    }

    fn parse_array_bound(&mut self) -> Result<ArrayBound, ParseError> {
        let start = self.current_span();
        let first = self.parse_expr()?;
        if self.consume_keyword(Keyword::To) {
            let upper = self.parse_expr()?;
            let span = merge(start, upper.span);
            Ok(ArrayBound {
                lower: Some(first),
                upper,
                span,
            })
        } else {
            let span = first.span;
            Ok(ArrayBound {
                lower: None,
                upper: first,
                span,
            })
        }
    }

    fn parse_type_ref(&mut self) -> Result<TypeRef, ParseError> {
        let start = self.current_span();
        let is_new = self.consume_keyword(Keyword::New);
        let (name, suffix, _) = self.parse_identifier_token("type name")?;
        // Accept `As String * 10` fixed-length string types by consuming the
        // length expression; the slice treats it as a normal String.
        let mut is_array = false;
        if self.check_at(&TokenKind::LParen)
            && self.peek_at(1).is_some_and(|t| t.kind == TokenKind::RParen)
        {
            self.pos += 2;
            is_array = true;
        }
        if self.consume_kind(&TokenKind::Star) {
            let _ = self.parse_expr()?;
        }
        let span = merge(start, self.prev_span());
        Ok(TypeRef {
            name,
            suffix,
            is_array,
            is_new,
            span,
        })
    }

    fn parse_const_decl(
        &mut self,
        start: Span,
        visibility: Option<Visibility>,
    ) -> Result<ConstDecl, ParseError> {
        let mut decls = Vec::new();
        loop {
            let (name, suffix, spec_start) = self.parse_identifier_token("constant name")?;
            let type_name = if self.consume_keyword(Keyword::As) {
                Some(self.parse_type_ref()?)
            } else {
                None
            };
            self.expect_kind(&TokenKind::Eq, "'='")?;
            let value = self.parse_expr()?;
            let span = merge(spec_start, value.span);
            decls.push(ConstSpec {
                name,
                suffix,
                type_name,
                value,
                span,
            });
            if !self.consume_kind(&TokenKind::Comma) {
                break;
            }
        }
        let span = merge(start, self.prev_span());
        Ok(ConstDecl {
            visibility,
            decls,
            span,
        })
    }

    fn parse_udt(
        &mut self,
        start: Span,
        visibility: Option<Visibility>,
    ) -> Result<UdtDecl, ParseError> {
        self.expect_keyword(Keyword::Type, "Type")?;
        let (name, _) = self.parse_plain_identifier("Type name")?;
        self.expect_line_end()?;
        let mut fields = Vec::new();
        loop {
            self.skip_separators();
            if self.at_eof() {
                return Err(ParseError::new(
                    ParseErrorKind::MissingEnd,
                    format!("missing End Type for '{name}'"),
                    self.current_span(),
                ));
            }
            if self.peek_keyword(Keyword::End) {
                let next = self.peek_at(1).cloned();
                if next.is_some_and(|token| token.is_keyword(Keyword::Type)) {
                    self.pos += 2;
                    break;
                }
            }
            let (field_name, suffix, field_start) = self.parse_identifier_token("Type field")?;
            let mut is_array = false;
            let mut bounds = None;
            if self.consume_kind(&TokenKind::LParen) {
                is_array = true;
                if self.consume_kind(&TokenKind::RParen) {
                    bounds = Some(Vec::new());
                } else {
                    let mut parsed = Vec::new();
                    loop {
                        parsed.push(self.parse_array_bound()?);
                        if !self.consume_kind(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect_kind(&TokenKind::RParen, "')'")?;
                    bounds = Some(parsed);
                }
            }
            let type_name = if self.consume_keyword(Keyword::As) {
                Some(self.parse_type_ref()?)
            } else {
                None
            };
            let span = merge(field_start, self.prev_span());
            fields.push(UdtField {
                name: field_name,
                suffix,
                is_array,
                bounds,
                type_name,
                span,
            });
            self.expect_line_end()?;
        }
        let span = merge(start, self.prev_span());
        self.expect_line_end()?;
        Ok(UdtDecl {
            visibility,
            name,
            fields,
            span,
        })
    }

    fn parse_enum(
        &mut self,
        start: Span,
        visibility: Option<Visibility>,
    ) -> Result<EnumDecl, ParseError> {
        self.expect_keyword(Keyword::Enum, "Enum")?;
        let (name, _) = self.parse_plain_identifier("Enum name")?;
        self.expect_line_end()?;
        let mut members = Vec::new();
        loop {
            self.skip_separators();
            if self.at_eof() {
                return Err(ParseError::new(
                    ParseErrorKind::MissingEnd,
                    format!("missing End Enum for '{name}'"),
                    self.current_span(),
                ));
            }
            if self.peek_keyword(Keyword::End) {
                let next = self.peek_at(1).cloned();
                if next.is_some_and(|token| token.is_keyword(Keyword::Enum)) {
                    self.pos += 2;
                    break;
                }
            }
            let (member_name, member_span) = self.parse_plain_identifier("Enum member")?;
            let value = if self.consume_kind(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            members.push(EnumMember {
                name: member_name,
                value,
                span: merge(member_span, self.prev_span()),
            });
            self.expect_line_end()?;
        }
        let span = merge(start, self.prev_span());
        self.expect_line_end()?;
        Ok(EnumDecl {
            visibility,
            name,
            members,
            span,
        })
    }

    fn parse_event(
        &mut self,
        start: Span,
        visibility: Visibility,
    ) -> Result<EventDecl, ParseError> {
        self.expect_keyword(Keyword::Event, "Event")?;
        let (name, _, _) = self.parse_identifier_token("event name")?;
        let params = if self.check_at(&TokenKind::LParen) {
            self.parse_parameter_list()?
        } else {
            Vec::new()
        };
        let span = merge(start, self.prev_span());
        self.expect_line_end()?;
        Ok(EventDecl {
            visibility,
            name,
            params,
            span,
        })
    }

    fn parse_declare(
        &mut self,
        start: Span,
        visibility: Visibility,
    ) -> Result<ExternalDecl, ParseError> {
        self.expect_keyword(Keyword::Declare, "Declare")?;
        let is_ptr_safe = self.consume_keyword(Keyword::PtrSafe);
        let kind = if self.consume_keyword(Keyword::Sub) {
            ProcedureKind::Sub
        } else if self.consume_keyword(Keyword::Function) {
            ProcedureKind::Function
        } else {
            return Err(ParseError::new(
                ParseErrorKind::InvalidDeclaration,
                "expected Sub or Function after Declare",
                self.current_span(),
            ));
        };
        let (name, _, _) = self.parse_identifier_token("Declare name")?;
        self.expect_keyword(Keyword::Lib, "Lib")?;
        let lib = match self.advance() {
            Token {
                kind: TokenKind::StringLiteral(value),
                ..
            } => value,
            token => {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidDeclaration,
                    "expected string literal after Lib",
                    token.span,
                ));
            }
        };
        let mut alias = None;
        if self.consume_keyword(Keyword::Alias) {
            match self.advance() {
                Token {
                    kind: TokenKind::StringLiteral(value),
                    ..
                } => alias = Some(value),
                token => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidDeclaration,
                        "expected string literal after Alias",
                        token.span,
                    ));
                }
            }
        }
        let params = if self.check_at(&TokenKind::LParen) {
            self.parse_parameter_list()?
        } else {
            Vec::new()
        };
        let return_type = if self.consume_keyword(Keyword::As) {
            Some(self.parse_type_ref()?)
        } else {
            None
        };
        let span = merge(start, self.prev_span());
        self.expect_line_end()?;
        Ok(ExternalDecl {
            visibility,
            is_ptr_safe,
            kind,
            name,
            lib,
            alias,
            params,
            return_type,
            span,
        })
    }

    fn parse_parameter_list(&mut self) -> Result<Vec<Parameter>, ParseError> {
        self.expect_kind(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        if self.consume_kind(&TokenKind::RParen) {
            return Ok(params);
        }
        loop {
            params.push(self.parse_parameter()?);
            if self.consume_kind(&TokenKind::Comma) {
                continue;
            }
            self.expect_kind(&TokenKind::RParen, "')'")?;
            break;
        }
        Ok(params)
    }

    fn parse_parameter(&mut self) -> Result<Parameter, ParseError> {
        let start = self.current_span();
        let mut pass_mode = None;
        let mut optional = false;
        let mut param_array = false;
        loop {
            if self.consume_keyword(Keyword::Optional) {
                optional = true;
            } else if self.consume_keyword(Keyword::ByVal) {
                pass_mode = Some(PassMode::ByVal);
            } else if self.consume_keyword(Keyword::ByRef) {
                pass_mode = Some(PassMode::ByRef);
            } else if self.consume_keyword(Keyword::ParamArray) {
                param_array = true;
            } else {
                break;
            }
        }
        let (name, suffix, name_span) = self.parse_identifier_token("parameter name")?;
        let mut is_array = false;
        if self.consume_kind(&TokenKind::LParen) {
            self.expect_kind(&TokenKind::RParen, "')'")?;
            is_array = true;
        }
        let type_name = if self.consume_keyword(Keyword::As) {
            let type_ref = self.parse_type_ref()?;
            if type_ref.is_array {
                is_array = true;
            }
            Some(type_ref)
        } else {
            None
        };
        let default = if self.consume_kind(&TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let _ = name_span;
        let span = merge(start, self.prev_span());
        Ok(Parameter {
            pass_mode,
            optional,
            param_array,
            name,
            suffix,
            is_array,
            type_name,
            default,
            span,
        })
    }

    fn parse_procedure(
        &mut self,
        start: Span,
        kind: ProcedureKind,
        visibility: Visibility,
        is_static: bool,
        is_default: bool,
    ) -> Result<Procedure, ParseError> {
        match kind {
            ProcedureKind::Sub => {
                self.expect_keyword(Keyword::Sub, "Sub")?;
            }
            ProcedureKind::Function => {
                self.expect_keyword(Keyword::Function, "Function")?;
            }
            _ => {}
        }
        let (name, suffix, _) = self.parse_identifier_token("procedure name")?;
        let params = if self.check_at(&TokenKind::LParen) {
            self.parse_parameter_list()?
        } else {
            Vec::new()
        };
        let return_type = if self.consume_keyword(Keyword::As) {
            Some(self.parse_type_ref()?)
        } else {
            None
        };
        if self.check_at(&TokenKind::Newline) || self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else if !self.at_eof() {
            let token = self.peek().cloned().expect("peeked");
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!("unexpected token '{}' after procedure header", token.text),
                token.span,
            ));
        }
        let body_start = self.current_span();
        let mut body = Vec::new();
        loop {
            self.skip_separators();
            if self.at_eof() {
                return Err(ParseError::new(
                    ParseErrorKind::MissingEnd,
                    format!("missing End {} for '{}'", procedure_end_word(kind), name),
                    self.current_span(),
                ));
            }
            if self.peek_keyword(Keyword::End) {
                let next = self.peek_at(1).cloned();
                if let Some(next) = next
                    && next.is_keyword(procedure_end_keyword(kind))
                {
                    self.pos += 2;
                    break;
                }
            }
            let stmt = self.parse_statement()?;
            body.push(stmt);
        }
        let body_end = self.prev_span();
        self.consume_kind(&TokenKind::Newline);
        let span = merge(start, self.prev_span());
        Ok(Procedure {
            kind,
            visibility,
            is_static,
            is_default,
            name,
            suffix,
            params,
            return_type,
            body,
            span,
            body_span: merge(body_start, body_end),
        })
    }

    // ----- statements ------------------------------------------------------

    fn parse_statement(&mut self) -> Result<Stmt, ParseError> {
        let start = self.current_span();
        self.bump_node(start)?;
        self.enter_depth(start)?;
        let result = self.parse_statement_inner();
        self.leave_depth();
        result
    }

    fn parse_statement_inner(&mut self) -> Result<Stmt, ParseError> {
        let start = self.current_span();
        if let Some(token) = self.peek().cloned() {
            match &token.kind {
                TokenKind::Label(name) => {
                    self.pos += 1;
                    let _ = self.consume_kind(&TokenKind::Colon);
                    return Ok(Stmt {
                        kind: StmtKind::Label(JumpTarget::Label(name.clone())),
                        span: token.span,
                    });
                }
                TokenKind::LineNumber(number) => {
                    self.pos += 1;
                    return Ok(Stmt {
                        kind: StmtKind::Label(JumpTarget::Line(*number)),
                        span: token.span,
                    });
                }
                TokenKind::Question => {
                    self.pos += 1;
                    self.skip_to_line_end();
                    return Ok(Stmt {
                        kind: StmtKind::Unsupported {
                            operation: "print".to_string(),
                            detail: "console/file Print statement is not available in this slice"
                                .to_string(),
                        },
                        span: merge(start, self.prev_span()),
                    });
                }
                TokenKind::Keyword(keyword) => {
                    if *keyword == Keyword::Get
                        && self.structured_files
                        && matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::Hash))
                        && let Some(stmt) = self.parse_identifier_file_statement(start)?
                    {
                        return Ok(stmt);
                    }
                    if let Some(stmt) = self.parse_keyword_statement(*keyword, start)? {
                        return Ok(stmt);
                    }
                }
                TokenKind::Identifier => {
                    if let Some(stmt) = self.parse_identifier_file_statement(start)? {
                        return Ok(stmt);
                    }
                }
                _ => {}
            }
        }
        self.parse_assign_or_call()
    }

    fn parse_keyword_statement(
        &mut self,
        keyword: Keyword,
        start: Span,
    ) -> Result<Option<Stmt>, ParseError> {
        match keyword {
            Keyword::If => Ok(Some(self.parse_if()?)),
            Keyword::Select => Ok(Some(self.parse_select_case()?)),
            Keyword::For => Ok(Some(self.parse_for()?)),
            Keyword::Do => Ok(Some(self.parse_do()?)),
            Keyword::While => Ok(Some(self.parse_while()?)),
            Keyword::With => Ok(Some(self.parse_with()?)),
            Keyword::Exit => {
                self.pos += 1;
                let token = self.advance();
                let kind = if token.is_keyword(Keyword::For) {
                    ExitKind::For
                } else if token.is_keyword(Keyword::Do) {
                    ExitKind::Do
                } else if token.is_keyword(Keyword::Sub) {
                    ExitKind::Sub
                } else if token.is_keyword(Keyword::Function) {
                    ExitKind::Function
                } else if token.is_keyword(Keyword::Property) {
                    ExitKind::Property
                } else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "expected For, Do, Sub, Function, or Property after Exit",
                        token.span,
                    ));
                };
                Ok(Some(Stmt {
                    kind: StmtKind::Exit(kind),
                    span: merge(start, token.span),
                }))
            }
            Keyword::GoTo => {
                self.pos += 1;
                let target = self.parse_jump_target()?;
                Ok(Some(Stmt {
                    kind: StmtKind::GoTo(target),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::GoSub => {
                self.pos += 1;
                let target = self.parse_jump_target()?;
                Ok(Some(Stmt {
                    kind: StmtKind::GoSub(target),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Return => {
                self.pos += 1;
                Ok(Some(Stmt {
                    kind: StmtKind::Return,
                    span: start,
                }))
            }
            Keyword::On => {
                self.pos += 1;
                self.expect_keyword(Keyword::Error, "Error")?;
                let action = if self.consume_keyword(Keyword::Resume) {
                    self.expect_keyword(Keyword::Next, "Next")?;
                    OnErrorAction::ResumeNext
                } else if self.consume_keyword(Keyword::GoTo) {
                    if let Some(token) = self.peek() {
                        let is_zero = matches!(&token.kind, TokenKind::Number(n)
                            if n.value == Some(0.0)
                                || n.raw.trim_end_matches(['%', '&', '!', '#']) == "0");
                        if is_zero {
                            self.pos += 1;
                            OnErrorAction::GoToZero
                        } else if matches!(token.kind, TokenKind::Minus) {
                            self.pos += 1;
                            let _ = self.advance();
                            OnErrorAction::GoToZero
                        } else {
                            OnErrorAction::GoTo(self.parse_jump_target()?)
                        }
                    } else {
                        return Err(ParseError::new(
                            ParseErrorKind::UnexpectedEnd,
                            "expected GoTo target after On Error",
                            start,
                        ));
                    }
                } else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "expected Resume Next or GoTo after On Error",
                        self.current_span(),
                    ));
                };
                Ok(Some(Stmt {
                    kind: StmtKind::OnError(action),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Resume => {
                self.pos += 1;
                let kind = if self.consume_keyword(Keyword::Next) {
                    ResumeKind::Next
                } else if let Some(token) = self.peek() {
                    if matches!(token.kind, TokenKind::Newline | TokenKind::Colon) {
                        ResumeKind::Retry
                    } else if let TokenKind::Number(number) = &token.kind {
                        if number.value == Some(0.0) {
                            self.pos += 1;
                            ResumeKind::Retry
                        } else {
                            ResumeKind::Label(self.parse_jump_target()?)
                        }
                    } else {
                        ResumeKind::Label(self.parse_jump_target()?)
                    }
                } else {
                    ResumeKind::Retry
                };
                Ok(Some(Stmt {
                    kind: StmtKind::Resume(kind),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Stop | Keyword::End => {
                let next = self.peek_at(1).cloned();
                if keyword == Keyword::End
                    && next.as_ref().is_some_and(|token| {
                        matches!(
                            token.kind,
                            TokenKind::Keyword(
                                Keyword::If
                                    | Keyword::Select
                                    | Keyword::With
                                    | Keyword::Sub
                                    | Keyword::Function
                                    | Keyword::Property
                                    | Keyword::Type
                                    | Keyword::Enum
                            )
                        )
                    })
                {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        format!("unexpected End {}", next.map_or(String::new(), |t| t.text)),
                        self.current_span(),
                    ));
                }
                self.pos += 1;
                if keyword == Keyword::End
                    && next.is_some_and(|token| {
                        !matches!(token.kind, TokenKind::Newline | TokenKind::Colon)
                    })
                {
                    // `End Function`/`End Sub` are terminators handled by the
                    // procedure block parser; anything else is invalid.
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "unexpected tokens after End",
                        self.current_span(),
                    ));
                }
                Ok(Some(Stmt {
                    kind: StmtKind::End,
                    span: start,
                }))
            }
            Keyword::Error => {
                self.pos += 1;
                let expr = self.parse_expr()?;
                Ok(Some(Stmt {
                    kind: StmtKind::Error(expr),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Dim => {
                self.pos += 1;
                let decls = self.parse_variable_specs()?;
                Ok(Some(Stmt {
                    kind: StmtKind::Dim {
                        is_static: false,
                        decls,
                    },
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Static => {
                self.pos += 1;
                let decls = self.parse_variable_specs()?;
                Ok(Some(Stmt {
                    kind: StmtKind::Dim {
                        is_static: true,
                        decls,
                    },
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::ReDim => {
                self.pos += 1;
                let preserve = self.consume_keyword(Keyword::Preserve);
                let mut decls = Vec::new();
                loop {
                    let (name, suffix, spec_start) = self.parse_identifier_token("array name")?;
                    self.expect_kind(&TokenKind::LParen, "'('")?;
                    let mut bounds = Vec::new();
                    if !self.check_at(&TokenKind::RParen) {
                        loop {
                            bounds.push(self.parse_array_bound()?);
                            if !self.consume_kind(&TokenKind::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect_kind(&TokenKind::RParen, "')'")?;
                    decls.push(ReDimDecl {
                        name,
                        suffix,
                        bounds,
                        span: merge(spec_start, self.prev_span()),
                    });
                    if !self.consume_kind(&TokenKind::Comma) {
                        break;
                    }
                }
                Ok(Some(Stmt {
                    kind: StmtKind::ReDim { preserve, decls },
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Erase => {
                self.pos += 1;
                let mut targets = Vec::new();
                loop {
                    targets.push(self.parse_postfix()?);
                    if !self.consume_kind(&TokenKind::Comma) {
                        break;
                    }
                }
                Ok(Some(Stmt {
                    kind: StmtKind::Erase { targets },
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Const => {
                self.pos += 1;
                let decl = self.parse_const_decl(start, None)?;
                Ok(Some(Stmt {
                    kind: StmtKind::Const(decl),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Let => {
                self.pos += 1;
                let assignment = self.parse_assignment(start, false, true)?;
                Ok(Some(assignment))
            }
            Keyword::Set => {
                self.pos += 1;
                let assignment = self.parse_assignment(start, true, false)?;
                Ok(Some(assignment))
            }
            Keyword::Call => {
                self.pos += 1;
                let expr = self.parse_expr()?;
                Ok(Some(Stmt {
                    kind: StmtKind::Call(expr),
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Attribute => {
                let attribute = self.parse_attribute()?;
                Ok(Some(Stmt {
                    kind: StmtKind::Unsupported {
                        operation: "attribute".to_string(),
                        detail: format!(
                            "Attribute {} is only valid at module level",
                            attribute.name
                        ),
                    },
                    span: merge(start, self.prev_span()),
                }))
            }
            Keyword::Option => {
                let mut scratch = ModuleOptions::default();
                self.parse_option(&mut scratch)?;
                Ok(Some(Stmt {
                    kind: StmtKind::Unsupported {
                        operation: "option".to_string(),
                        detail: "Option statements are only valid at module level".to_string(),
                    },
                    span: merge(start, self.prev_span()),
                }))
            }
            _ => Ok(None),
        }
    }

    fn parse_identifier_file_statement(&mut self, start: Span) -> Result<Option<Stmt>, ParseError> {
        let Some(token) = self.peek().cloned() else {
            return Ok(None);
        };
        let (base, _) = split_identifier_suffix(&token.text);
        let lower = base.to_ascii_lowercase();
        if lower == "raiseevent" {
            self.pos += 1;
            let (name, _) = self.parse_plain_identifier("event name after RaiseEvent")?;
            let args = if self.check_at(&TokenKind::LParen) {
                self.parse_call_arguments(true)?
            } else {
                self.parse_call_arguments(false)?
            };
            return Ok(Some(Stmt {
                kind: StmtKind::RaiseEvent {
                    name,
                    args,
                    span: merge(start, self.prev_span()),
                },
                span: merge(start, self.prev_span()),
            }));
        }
        const FILE_OPS: [&str; 18] = [
            "open", "close", "print", "write", "input", "line", "kill", "mkdir", "rmdir", "chdir",
            "chdrive", "filecopy", "name", "seek", "lock", "unlock", "get", "put",
        ];
        if !FILE_OPS.contains(&lower.as_str()) {
            return Ok(None);
        }
        let next_kind = self.peek_at(1).map(|t| &t.kind);
        let looks_like_expression = matches!(
            next_kind,
            Some(TokenKind::Eq | TokenKind::Dot | TokenKind::LParen | TokenKind::ColonEq)
        );
        if looks_like_expression {
            return Ok(None);
        }
        if self.structured_files {
            let file_stmt = self.parse_structured_file_statement(&lower)?;
            return Ok(Some(Stmt {
                kind: StmtKind::File(file_stmt),
                span: merge(start, self.prev_span()),
            }));
        }
        self.pos += 1;
        self.skip_to_line_end();
        let detail = match lower.as_str() {
            "open" | "close" | "input" | "line" | "write" | "print" => {
                format!(
                    "file I/O statement '{}' requires the VFS capability bridge (not in this slice)",
                    token.text
                )
            }
            _ => format!(
                "file-system statement '{}' requires the VFS capability bridge (not in this slice)",
                token.text
            ),
        };
        Ok(Some(Stmt {
            kind: StmtKind::Unsupported {
                operation: lower,
                detail,
            },
            span: merge(start, self.prev_span()),
        }))
    }

    fn parse_structured_file_statement(&mut self, lower: &str) -> Result<FileStmt, ParseError> {
        self.pos += 1;
        let statement = match lower {
            "open" => {
                let path = self.parse_expr()?;
                self.expect_keyword(Keyword::For, "For")?;
                let mode_token = self.peek().cloned().ok_or_else(|| {
                    ParseError::new(
                        ParseErrorKind::UnexpectedEnd,
                        "expected file mode after For",
                        self.eof_span,
                    )
                })?;
                let mode = match mode_token.text.to_ascii_lowercase().as_str() {
                    "input" => FileMode::Input,
                    "output" => FileMode::Output,
                    "append" => FileMode::Append,
                    "binary" => FileMode::Binary,
                    "random" => FileMode::Random,
                    _ => {
                        return Err(ParseError::new(
                            ParseErrorKind::InvalidStatement,
                            format!("invalid Open mode '{}'", mode_token.text),
                            mode_token.span,
                        ));
                    }
                };
                self.pos += 1;
                let mut access = None;
                let mut lock = None;
                if self.consume_ident("access") {
                    let access_token = self.peek().cloned().ok_or_else(|| {
                        ParseError::new(
                            ParseErrorKind::UnexpectedEnd,
                            "expected access mode after Access",
                            self.eof_span,
                        )
                    })?;
                    access = Some(match access_token.text.to_ascii_lowercase().as_str() {
                        "read" => FileAccess::Read,
                        "write" => FileAccess::Write,
                        "readwrite" => FileAccess::ReadWrite,
                        _ => {
                            return Err(ParseError::new(
                                ParseErrorKind::InvalidStatement,
                                format!("invalid Access mode '{}'", access_token.text),
                                access_token.span,
                            ));
                        }
                    });
                    self.pos += 1;
                    if self.consume_ident("write") && access == Some(FileAccess::Read) {
                        access = Some(FileAccess::ReadWrite);
                    }
                }
                if self.consume_ident("shared") {
                    lock = Some("shared".to_string());
                } else if self.consume_ident("lock") {
                    let mut clause = "lock".to_string();
                    for _ in 0..2 {
                        if let Some(token) = self.peek().cloned()
                            && matches!(token.text.to_ascii_lowercase().as_str(), "read" | "write")
                        {
                            clause.push(' ');
                            clause.push_str(&token.text.to_ascii_lowercase());
                            self.pos += 1;
                        }
                    }
                    lock = Some(clause);
                }
                self.expect_keyword(Keyword::As, "As")?;
                let number = self.parse_file_number()?;
                let record_len = if self.consume_ident("len") {
                    self.consume_kind(&TokenKind::Eq);
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                FileStmt::Open {
                    path,
                    mode,
                    access,
                    lock,
                    number,
                    record_len,
                }
            }
            "close" => {
                let mut numbers = Vec::new();
                while !self.at_statement_end() {
                    numbers.push(self.parse_file_number()?);
                    if !self.consume_kind(&TokenKind::Comma) {
                        break;
                    }
                }
                FileStmt::Close { numbers }
            }
            "print" | "?" => self.parse_print_statement()?,
            "write" => {
                let number = self.parse_file_number()?;
                self.consume_kind(&TokenKind::Comma);
                let mut items = Vec::new();
                while !self.at_statement_end() {
                    if self.check_at(&TokenKind::Comma) {
                        items.push(Expr::new(
                            ExprKind::Literal(Literal::Empty),
                            self.current_span(),
                        ));
                        self.pos += 1;
                        continue;
                    }
                    items.push(self.parse_expr()?);
                    if !self.consume_kind(&TokenKind::Comma) {
                        break;
                    }
                }
                FileStmt::Write { number, items }
            }
            "input" => {
                let number = self.parse_file_number()?;
                self.consume_kind(&TokenKind::Comma);
                let targets = self
                    .parse_call_arguments(false)?
                    .into_iter()
                    .filter_map(|arg| arg.value)
                    .collect();
                FileStmt::Input { number, targets }
            }
            "line" => {
                if !self.consume_ident("input") {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "expected 'Input' after 'Line'",
                        self.current_span(),
                    ));
                }
                let number = self.parse_file_number()?;
                self.consume_kind(&TokenKind::Comma);
                let target = self.parse_expr()?;
                FileStmt::LineInput { number, target }
            }
            "get" => {
                let number = self.parse_file_number()?;
                let mut record = None;
                self.consume_kind(&TokenKind::Comma);
                if self.check_at(&TokenKind::Comma) {
                    self.pos += 1;
                } else if !self.at_statement_end() {
                    record = Some(self.parse_expr()?);
                    self.consume_kind(&TokenKind::Comma);
                }
                let target = self.parse_expr()?;
                FileStmt::Get {
                    number,
                    record,
                    target,
                }
            }
            "put" => {
                let number = self.parse_file_number()?;
                let mut record = None;
                self.consume_kind(&TokenKind::Comma);
                if self.check_at(&TokenKind::Comma) {
                    self.pos += 1;
                } else if !self.at_statement_end() {
                    record = Some(self.parse_expr()?);
                    self.consume_kind(&TokenKind::Comma);
                }
                let value = self.parse_expr()?;
                FileStmt::Put {
                    number,
                    record,
                    value,
                }
            }
            "seek" => {
                let number = self.parse_file_number()?;
                self.consume_kind(&TokenKind::Comma);
                let position = self.parse_expr()?;
                FileStmt::Seek { number, position }
            }
            "kill" => FileStmt::Kill {
                path: self.parse_expr()?,
            },
            "mkdir" => FileStmt::MkDir {
                path: self.parse_expr()?,
            },
            "rmdir" => FileStmt::RmDir {
                path: self.parse_expr()?,
            },
            "chdir" => FileStmt::ChDir {
                path: self.parse_expr()?,
            },
            "chdrive" => FileStmt::ChDrive {
                drive: self.parse_expr()?,
            },
            "filecopy" => {
                let source = self.parse_expr()?;
                self.expect_kind(&TokenKind::Comma, "','")?;
                let destination = self.parse_expr()?;
                FileStmt::FileCopy {
                    source,
                    destination,
                }
            }
            "name" => {
                let old_path = self.parse_expr()?;
                self.expect_keyword(Keyword::As, "As")?;
                let new_path = self.parse_expr()?;
                FileStmt::Name { old_path, new_path }
            }
            "reset" => FileStmt::Reset,
            "lock" | "unlock" => {
                self.skip_to_line_end();
                FileStmt::Unsupported {
                    operation: lower.to_string(),
                    detail: format!("file {lower} is not supported by the sandboxed VFS"),
                }
            }
            _ => {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidStatement,
                    format!("unsupported file statement '{lower}'"),
                    self.current_span(),
                ));
            }
        };
        Ok(statement)
    }

    fn parse_print_statement(&mut self) -> Result<FileStmt, ParseError> {
        let number = self.parse_file_number()?;
        self.consume_kind(&TokenKind::Comma);
        let mut items = Vec::new();
        loop {
            if self.at_statement_end() {
                break;
            }
            if self.check_at(&TokenKind::Comma) || self.check_at(&TokenKind::Semicolon) {
                let separator = if self.check_at(&TokenKind::Comma) {
                    PrintSeparator::Comma
                } else {
                    PrintSeparator::Semicolon
                };
                self.pos += 1;
                items.push(PrintItem {
                    expr: None,
                    separator,
                });
                continue;
            }
            let expr = self.parse_expr()?;
            let separator = if self.consume_kind(&TokenKind::Comma) {
                PrintSeparator::Comma
            } else if self.consume_kind(&TokenKind::Semicolon) {
                PrintSeparator::Semicolon
            } else {
                PrintSeparator::None
            };
            items.push(PrintItem {
                expr: Some(expr),
                separator,
            });
            if separator == PrintSeparator::None {
                break;
            }
        }
        Ok(FileStmt::Print { number, items })
    }

    fn parse_file_number(&mut self) -> Result<Expr, ParseError> {
        self.consume_kind(&TokenKind::Hash);
        self.parse_expr()
    }

    fn at_statement_end(&self) -> bool {
        self.at_eof()
            || self.check_at(&TokenKind::Newline)
            || self.check_at(&TokenKind::Colon)
            || self.peek_keyword(Keyword::Else)
    }

    fn consume_ident(&mut self, text: &str) -> bool {
        if let Some(token) = self.peek().cloned()
            && token.kind == TokenKind::Identifier
            && token.text.eq_ignore_ascii_case(text)
        {
            self.pos += 1;
            return true;
        }
        false
    }

    fn parse_jump_target(&mut self) -> Result<JumpTarget, ParseError> {
        let token = self.peek().cloned();
        let Some(token) = token else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                "expected label or line number",
                self.eof_span,
            ));
        };
        match &token.kind {
            TokenKind::Identifier => {
                self.pos += 1;
                let (name, _) = split_identifier_suffix(&token.text);
                Ok(JumpTarget::Label(name))
            }
            TokenKind::Label(name) => {
                self.pos += 1;
                Ok(JumpTarget::Label(name.clone()))
            }
            TokenKind::LineNumber(number) => {
                self.pos += 1;
                Ok(JumpTarget::Line(*number))
            }
            TokenKind::Number(number) => {
                self.pos += 1;
                let raw = number.raw.trim_end_matches(['%', '&', '!', '#']);
                if let Ok(value) = raw.parse::<u64>() {
                    Ok(JumpTarget::Line(value))
                } else {
                    Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "expected label or line number after GoTo",
                        token.span,
                    ))
                }
            }
            _ => Err(ParseError::new(
                ParseErrorKind::InvalidStatement,
                format!("expected label or line number, found '{}'", token.text),
                token.span,
            )),
        }
    }

    fn parse_assignment(
        &mut self,
        start: Span,
        set: bool,
        explicit_let: bool,
    ) -> Result<Stmt, ParseError> {
        let target = self.parse_postfix()?;
        self.expect_kind(&TokenKind::Eq, "'='")?;
        let value = self.parse_expr()?;
        Ok(Stmt {
            kind: StmtKind::Assign {
                target,
                value,
                set,
                explicit_let,
            },
            span: merge(start, self.prev_span()),
        })
    }

    fn parse_if(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect_keyword(Keyword::If, "If")?.span;
        let condition = self.parse_expr()?;
        self.expect_keyword(Keyword::Then, "Then")?;
        let single_line = !(self.at_eof()
            || self.check_at(&TokenKind::Newline)
            || self.check_at(&TokenKind::Colon));
        if single_line {
            let then_branch = self.parse_single_line_statements(false)?;
            let mut else_branch = Vec::new();
            if self.consume_keyword(Keyword::Else) {
                else_branch = self.parse_single_line_statements(true)?;
            }
            let span = merge(start, self.prev_span());
            return Ok(Stmt {
                kind: StmtKind::If(Box::new(IfStmt {
                    condition,
                    then_branch,
                    else_ifs: Vec::new(),
                    else_branch,
                    single_line: true,
                })),
                span,
            });
        }
        if self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else {
            self.consume_kind(&TokenKind::Newline);
        }
        let then_branch =
            self.parse_block_until(&[BlockEnd::EndIf, BlockEnd::Else, BlockEnd::ElseIf])?;
        let mut else_ifs = Vec::new();
        let mut else_branch = Vec::new();
        loop {
            self.skip_separators();
            if self.peek_keyword(Keyword::ElseIf) {
                let branch_start = self.advance().span;
                let branch_condition = self.parse_expr()?;
                self.expect_keyword(Keyword::Then, "Then")?;
                if self.check_at(&TokenKind::Colon) {
                    self.pos += 1;
                } else {
                    self.consume_kind(&TokenKind::Newline);
                }
                let body =
                    self.parse_block_until(&[BlockEnd::EndIf, BlockEnd::Else, BlockEnd::ElseIf])?;
                else_ifs.push(IfBranch {
                    condition: branch_condition,
                    body,
                    span: merge(branch_start, self.prev_span()),
                });
            } else if self.peek_keyword(Keyword::Else) {
                self.pos += 1;
                if self.check_at(&TokenKind::Colon) {
                    self.pos += 1;
                } else {
                    self.consume_kind(&TokenKind::Newline);
                }
                else_branch = self.parse_block_until(&[BlockEnd::EndIf])?;
                break;
            } else {
                break;
            }
        }
        self.expect_end_keyword(Keyword::If, "End If")?;
        let span = merge(start, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::If(Box::new(IfStmt {
                condition,
                then_branch,
                else_ifs,
                else_branch,
                single_line: false,
            })),
            span,
        })
    }

    fn parse_single_line_statements(
        &mut self,
        stop_at_else: bool,
    ) -> Result<Vec<Stmt>, ParseError> {
        let mut stmts = Vec::new();
        loop {
            while self.consume_kind(&TokenKind::Colon) {}
            if self.at_eof() || self.check_at(&TokenKind::Newline) {
                break;
            }
            if stop_at_else && self.peek_keyword(Keyword::Else) {
                break;
            }
            if !stop_at_else && self.peek_keyword(Keyword::Else) {
                break;
            }
            stmts.push(self.parse_statement()?);
            if self.check_at(&TokenKind::Colon) {
                continue;
            }
            break;
        }
        Ok(stmts)
    }

    fn parse_select_case(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect_keyword(Keyword::Select, "Select")?.span;
        self.expect_keyword(Keyword::Case, "Case")?;
        let expr = self.parse_expr()?;
        if self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else {
            self.consume_kind(&TokenKind::Newline);
        }
        let mut cases = Vec::new();
        loop {
            self.skip_separators();
            if self.at_eof() {
                return Err(ParseError::new(
                    ParseErrorKind::MissingEnd,
                    "missing End Select",
                    self.current_span(),
                ));
            }
            if self.peek_keyword(Keyword::End) {
                let next = self.peek_at(1).cloned();
                if next.is_some_and(|token| token.is_keyword(Keyword::Select)) {
                    self.pos += 2;
                    break;
                }
            }
            let case_start = self.expect_keyword(Keyword::Case, "Case")?.span;
            let is_else = self.consume_keyword(Keyword::Else);
            let mut patterns = Vec::new();
            if !is_else {
                loop {
                    patterns.push(self.parse_case_pattern()?);
                    if !self.consume_kind(&TokenKind::Comma) {
                        break;
                    }
                }
            }
            if self.check_at(&TokenKind::Colon) {
                self.pos += 1;
            } else {
                self.consume_kind(&TokenKind::Newline);
            }
            let body = self.parse_block_until(&[BlockEnd::Case, BlockEnd::EndSelect])?;
            cases.push(CaseClause {
                is_else,
                patterns,
                body,
                span: merge(case_start, self.prev_span()),
            });
        }
        let span = merge(start, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::SelectCase(Box::new(SelectCaseStmt { expr, cases })),
            span,
        })
    }

    fn parse_case_pattern(&mut self) -> Result<CasePattern, ParseError> {
        if self.consume_keyword(Keyword::Is) {
            let token = self.advance();
            let op = match token.kind {
                TokenKind::Eq => ComparisonOp::Eq,
                TokenKind::Ne => ComparisonOp::Ne,
                TokenKind::Lt => ComparisonOp::Lt,
                TokenKind::Le => ComparisonOp::Le,
                TokenKind::Gt => ComparisonOp::Gt,
                TokenKind::Ge => ComparisonOp::Ge,
                _ => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "expected comparison operator after Case Is",
                        token.span,
                    ));
                }
            };
            let operand = self.parse_expr()?;
            Ok(CasePattern::Is { op, operand })
        } else {
            let lower = self.parse_expr()?;
            if self.consume_keyword(Keyword::To) {
                let upper = self.parse_expr()?;
                Ok(CasePattern::Range { lower, upper })
            } else {
                Ok(CasePattern::Value(lower))
            }
        }
    }

    fn parse_for(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect_keyword(Keyword::For, "For")?.span;
        if self.consume_keyword(Keyword::Each) {
            let (variable, _, _) = self.parse_identifier_token("For Each variable")?;
            if !self.peek_ident_text("in") {
                return Err(ParseError::new(
                    ParseErrorKind::UnexpectedToken,
                    "expected 'In' after For Each variable",
                    self.current_span(),
                ));
            }
            self.pos += 1;
            let collection = self.parse_expr()?;
            if self.check_at(&TokenKind::Colon) {
                self.pos += 1;
            } else {
                self.consume_kind(&TokenKind::Newline);
            }
            let body = self.parse_block_until(&[BlockEnd::Next])?;
            self.expect_next_clause()?;
            return Ok(Stmt {
                kind: StmtKind::ForEach(Box::new(ForEachStmt {
                    variable,
                    collection,
                    body,
                    span: merge(start, self.prev_span()),
                })),
                span: merge(start, self.prev_span()),
            });
        }
        let (variable, _, _) = self.parse_identifier_token("For counter")?;
        self.expect_kind(&TokenKind::Eq, "'='")?;
        let start_expr = self.parse_expr()?;
        self.expect_keyword(Keyword::To, "To")?;
        let end_expr = self.parse_expr()?;
        let step = if self.consume_keyword(Keyword::Step) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        if self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else {
            self.consume_kind(&TokenKind::Newline);
        }
        let body = self.parse_block_until(&[BlockEnd::Next])?;
        self.expect_next_clause()?;
        let span = merge(start, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::For(Box::new(ForStmt {
                variable,
                start: start_expr,
                end: end_expr,
                step,
                body,
                span: merge(start, self.prev_span()),
            })),
            span,
        })
    }

    fn expect_next_clause(&mut self) -> Result<(), ParseError> {
        self.expect_keyword(Keyword::Next, "Next")?;
        // Optional loop variable(s): `Next i` or `Next i, j`.
        if let Some(token) = self.peek()
            && matches!(token.kind, TokenKind::Identifier)
        {
            self.pos += 1;
            while self.consume_kind(&TokenKind::Comma) {
                if self
                    .peek()
                    .is_some_and(|t| matches!(t.kind, TokenKind::Identifier))
                {
                    self.pos += 1;
                }
            }
        }
        Ok(())
    }

    fn parse_do(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect_keyword(Keyword::Do, "Do")?.span;
        let mut pre_condition = None;
        if self.consume_keyword(Keyword::While) {
            pre_condition = Some((LoopConditionKind::While, self.parse_expr()?));
        } else if self.consume_keyword(Keyword::Until) {
            pre_condition = Some((LoopConditionKind::Until, self.parse_expr()?));
        }
        if self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else {
            self.consume_kind(&TokenKind::Newline);
        }
        let body = self.parse_block_until(&[BlockEnd::Loop])?;
        self.expect_keyword(Keyword::Loop, "Loop")?;
        let mut post_condition = None;
        if self.consume_keyword(Keyword::While) {
            post_condition = Some((LoopConditionKind::While, self.parse_expr()?));
        } else if self.consume_keyword(Keyword::Until) {
            post_condition = Some((LoopConditionKind::Until, self.parse_expr()?));
        }
        let span = merge(start, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::DoLoop(Box::new(DoLoopStmt {
                pre_condition,
                post_condition,
                body,
            })),
            span,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect_keyword(Keyword::While, "While")?.span;
        let condition = self.parse_expr()?;
        if self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else {
            self.consume_kind(&TokenKind::Newline);
        }
        let body = self.parse_block_until(&[BlockEnd::Wend])?;
        self.expect_keyword(Keyword::Wend, "Wend")?;
        let span = merge(start, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::While(Box::new(WhileStmt { condition, body })),
            span,
        })
    }

    fn parse_with(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect_keyword(Keyword::With, "With")?.span;
        let expr = self.parse_expr()?;
        if self.check_at(&TokenKind::Colon) {
            self.pos += 1;
        } else {
            self.consume_kind(&TokenKind::Newline);
        }
        let body = self.parse_block_until(&[BlockEnd::EndWith])?;
        self.expect_end_keyword(Keyword::With, "End With")?;
        let span = merge(start, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::With(Box::new(WithStmt { expr, body })),
            span,
        })
    }

    fn parse_block_until(&mut self, stops: &[BlockEnd]) -> Result<Vec<Stmt>, ParseError> {
        let mut stmts = Vec::new();
        loop {
            self.skip_separators();
            if self.at_eof() {
                return Err(ParseError::new(
                    ParseErrorKind::MissingEnd,
                    "unexpected end of module while parsing block",
                    self.current_span(),
                ));
            }
            let stop = self.match_block_end(stops);
            if stop {
                break;
            }
            stmts.push(self.parse_statement()?);
        }
        Ok(stmts)
    }

    fn match_block_end(&self, stops: &[BlockEnd]) -> bool {
        let Some(token) = self.peek() else {
            return false;
        };
        let next = self.peek_at(1);
        for stop in stops {
            let matched = match stop {
                BlockEnd::EndIf => {
                    token.is_keyword(Keyword::End)
                        && next.is_some_and(|t| t.is_keyword(Keyword::If))
                }
                BlockEnd::EndSelect => {
                    token.is_keyword(Keyword::End)
                        && next.is_some_and(|t| t.is_keyword(Keyword::Select))
                }
                BlockEnd::EndWith => {
                    token.is_keyword(Keyword::End)
                        && next.is_some_and(|t| t.is_keyword(Keyword::With))
                }
                BlockEnd::Else => token.is_keyword(Keyword::Else),
                BlockEnd::ElseIf => token.is_keyword(Keyword::ElseIf),
                BlockEnd::Case => token.is_keyword(Keyword::Case),
                BlockEnd::Next => token.is_keyword(Keyword::Next),
                BlockEnd::Loop => token.is_keyword(Keyword::Loop),
                BlockEnd::Wend => token.is_keyword(Keyword::Wend),
            };
            if matched {
                return true;
            }
        }
        false
    }

    fn expect_end_keyword(&mut self, keyword: Keyword, label: &str) -> Result<(), ParseError> {
        self.expect_keyword(Keyword::End, label)?;
        self.expect_keyword(keyword, label)?;
        Ok(())
    }

    fn parse_assign_or_call(&mut self) -> Result<Stmt, ParseError> {
        let start = self.current_span();
        let saved = self.pos;
        let target = self.parse_postfix();
        if let Ok(target) = target
            && self.consume_kind(&TokenKind::Eq)
        {
            let value = self.parse_expr()?;
            return Ok(Stmt {
                kind: StmtKind::Assign {
                    target,
                    value,
                    set: false,
                    explicit_let: false,
                },
                span: merge(start, self.prev_span()),
            });
        }
        self.pos = saved;
        let expr = self.parse_expr()?;
        if self.at_eof()
            || self.check_at(&TokenKind::Newline)
            || self.check_at(&TokenKind::Colon)
            || self.peek_keyword(Keyword::Else)
        {
            let span = expr.span;
            return Ok(Stmt {
                kind: StmtKind::Call(expr),
                span,
            });
        }
        // Parenthesis-free call statement: `Foo a, b` / `obj.Method a`.
        if !matches!(
            expr.kind,
            ExprKind::Name { .. } | ExprKind::Member { .. } | ExprKind::WithMember { .. }
        ) {
            let token = self.peek().cloned();
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!(
                    "unexpected token '{}' after expression",
                    token.as_ref().map_or("", |t| t.text.as_str())
                ),
                token.map_or(self.eof_span, |t| t.span),
            ));
        }
        let args = self.parse_call_arguments(false)?;
        let span = merge(expr.span, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::Call(Expr::new(
                ExprKind::Call {
                    callee: Box::new(expr),
                    args,
                },
                span,
            )),
            span,
        })
    }

    // ----- expressions -----------------------------------------------------

    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        let span = self.current_span();
        self.bump_node(span)?;
        self.enter_depth(span)?;
        let result = self.parse_imp();
        self.leave_depth();
        result
    }

    fn parse_imp(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_eqv()?;
        while self.peek_keyword(Keyword::Imp) {
            self.pos += 1;
            let right = self.parse_eqv()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Imp,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_eqv(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_xor()?;
        while self.peek_keyword(Keyword::Eqv) {
            self.pos += 1;
            let right = self.parse_xor()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Eqv,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_xor(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_or()?;
        while self.peek_keyword(Keyword::Xor) {
            self.pos += 1;
            let right = self.parse_or()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Xor,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_or(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_and()?;
        loop {
            let op = if self.peek_keyword(Keyword::Or) {
                self.pos += 1;
                BinaryOp::Or
            } else if self.peek_ident_text("orelse") {
                self.pos += 1;
                BinaryOp::OrElse
            } else {
                break;
            };
            let right = self.parse_and()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_not()?;
        loop {
            let op = if self.peek_keyword(Keyword::And) {
                self.pos += 1;
                BinaryOp::And
            } else if self.peek_ident_text("andalso") {
                self.pos += 1;
                BinaryOp::AndAlso
            } else {
                break;
            };
            let right = self.parse_not()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expr, ParseError> {
        if self.consume_keyword(Keyword::Not) {
            let start = self.prev_span();
            let operand = self.parse_not()?;
            let span = merge(start, operand.span);
            return Ok(Expr::new(
                ExprKind::Unary {
                    op: UnaryOp::Not,
                    operand: Box::new(operand),
                },
                span,
            ));
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_concat()?;
        loop {
            let op = match self.peek_kind() {
                Some(TokenKind::Eq) => Some(BinaryOp::Eq),
                Some(TokenKind::Ne) => Some(BinaryOp::Ne),
                Some(TokenKind::Lt) => Some(BinaryOp::Lt),
                Some(TokenKind::Le) => Some(BinaryOp::Le),
                Some(TokenKind::Gt) => Some(BinaryOp::Gt),
                Some(TokenKind::Ge) => Some(BinaryOp::Ge),
                Some(TokenKind::Keyword(Keyword::Like)) => Some(BinaryOp::Like),
                Some(TokenKind::Keyword(Keyword::Is)) => Some(BinaryOp::Is),
                Some(TokenKind::Identifier) if self.peek_ident_text("isnot") => {
                    Some(BinaryOp::IsNot)
                }
                _ => None,
            };
            let Some(op) = op else {
                break;
            };
            self.pos += 1;
            let right = self.parse_concat()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_additive()?;
        while self.check_at(&TokenKind::Ampersand) {
            self.pos += 1;
            let right = self.parse_additive()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Concat,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_mod()?;
        loop {
            let op = if self.check_at(&TokenKind::Plus) {
                BinaryOp::Add
            } else if self.check_at(&TokenKind::Minus) {
                BinaryOp::Sub
            } else {
                break;
            };
            self.pos += 1;
            let right = self.parse_mod()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_mod(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_intdiv()?;
        while self.peek_keyword(Keyword::Mod) {
            self.pos += 1;
            let right = self.parse_intdiv()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Mod,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_intdiv(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_mul()?;
        while self.check_at(&TokenKind::Backslash) {
            self.pos += 1;
            let right = self.parse_mul()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::IntDiv,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = if self.check_at(&TokenKind::Star) {
                BinaryOp::Mul
            } else if self.check_at(&TokenKind::Slash) {
                BinaryOp::Div
            } else {
                break;
            };
            self.pos += 1;
            let right = self.parse_unary()?;
            let span = merge(left.span, right.span);
            left = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        if self.check_at(&TokenKind::Plus) || self.check_at(&TokenKind::Minus) {
            let token = self.advance();
            let op = if token.kind == TokenKind::Plus {
                UnaryOp::Plus
            } else {
                UnaryOp::Minus
            };
            let operand = self.parse_unary()?;
            let span = merge(token.span, operand.span);
            return Ok(Expr::new(
                ExprKind::Unary {
                    op,
                    operand: Box::new(operand),
                },
                span,
            ));
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<Expr, ParseError> {
        let base = self.parse_postfix()?;
        if self.check_at(&TokenKind::Caret) {
            self.pos += 1;
            let exponent = self.parse_unary()?;
            let span = merge(base.span, exponent.span);
            return Ok(Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Pow,
                    left: Box::new(base),
                    right: Box::new(exponent),
                },
                span,
            ));
        }
        Ok(base)
    }

    fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.consume_kind(&TokenKind::Dot) {
                let (name, span) = self.parse_member_name()?;
                let combined = merge(expr.span, span);
                expr = Expr::new(
                    ExprKind::Member {
                        object: Box::new(expr),
                        name,
                        bang: false,
                    },
                    combined,
                );
            } else if self.consume_kind(&TokenKind::Bang) {
                let (name, span) = self.parse_member_name()?;
                let combined = merge(expr.span, span);
                expr = Expr::new(
                    ExprKind::Member {
                        object: Box::new(expr),
                        name,
                        bang: true,
                    },
                    combined,
                );
            } else if self.check_at(&TokenKind::LParen) {
                let args = self.parse_call_arguments(true)?;
                let end = self.prev_span();
                let span = merge(expr.span, end);
                expr = Expr::new(
                    ExprKind::Call {
                        callee: Box::new(expr),
                        args,
                    },
                    span,
                );
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_member_name(&mut self) -> Result<(String, Span), ParseError> {
        let token = self.peek().cloned();
        let Some(token) = token else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                "expected member name after '.' or '!'",
                self.eof_span,
            ));
        };
        match &token.kind {
            TokenKind::StringLiteral(name) => {
                self.pos += 1;
                Ok((name.clone(), token.span))
            }
            TokenKind::Identifier | TokenKind::Keyword(_) => {
                self.pos += 1;
                let (name, _) = split_identifier_suffix(&token.text);
                Ok((name, token.span))
            }
            _ => Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!("expected member name, found '{}'", token.text),
                token.span,
            )),
        }
    }

    fn parse_call_arguments(&mut self, parenthesized: bool) -> Result<Vec<Arg>, ParseError> {
        let mut args = Vec::new();
        if parenthesized {
            self.expect_kind(&TokenKind::LParen, "'('")?;
            if self.consume_kind(&TokenKind::RParen) {
                return Ok(args);
            }
            loop {
                args.push(self.parse_argument(true)?);
                if self.consume_kind(&TokenKind::Comma) {
                    continue;
                }
                self.expect_kind(&TokenKind::RParen, "')'")?;
                break;
            }
        } else {
            loop {
                if self.at_eof()
                    || self.check_at(&TokenKind::Newline)
                    || self.check_at(&TokenKind::Colon)
                    || self.peek_keyword(Keyword::Else)
                {
                    break;
                }
                args.push(self.parse_argument(false)?);
                if !self.consume_kind(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(args)
    }

    fn parse_argument(&mut self, parenthesized: bool) -> Result<Arg, ParseError> {
        let start = self.current_span();
        if self.check_at(&TokenKind::Comma) || (parenthesized && self.check_at(&TokenKind::RParen))
        {
            return Ok(Arg {
                name: None,
                value: None,
                span: start,
            });
        }
        if let Some(token) = self.peek().cloned()
            && matches!(token.kind, TokenKind::Identifier)
            && let Some(next) = self.peek_at(1)
            && next.kind == TokenKind::ColonEq
        {
            self.pos += 2;
            let value = if self.check_at(&TokenKind::Comma)
                || (parenthesized && self.check_at(&TokenKind::RParen))
            {
                None
            } else {
                Some(self.parse_expr()?)
            };
            let span = merge(token.span, self.prev_span());
            return Ok(Arg {
                name: Some(token.text.clone()),
                value,
                span,
            });
        }
        let value = self.parse_expr()?;
        let span = merge(start, value.span);
        Ok(Arg {
            name: None,
            value: Some(value),
            span,
        })
    }

    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        let token = self.peek().cloned();
        let Some(token) = token else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                "expected expression",
                self.eof_span,
            ));
        };
        let span = token.span;
        match &token.kind {
            TokenKind::Number(number) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(
                    ExprKind::Literal(Literal::Number(number.clone())),
                    span,
                ))
            }
            TokenKind::StringLiteral(value) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(
                    ExprKind::Literal(Literal::String(value.clone())),
                    span,
                ))
            }
            TokenKind::DateLiteral(value) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(
                    ExprKind::Literal(Literal::DateLiteral(value.clone())),
                    span,
                ))
            }
            TokenKind::Keyword(Keyword::True) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Literal(Literal::Bool(true)), span))
            }
            TokenKind::Keyword(Keyword::False) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Literal(Literal::Bool(false)), span))
            }
            TokenKind::Keyword(Keyword::Empty) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Literal(Literal::Empty), span))
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Literal(Literal::Null), span))
            }
            TokenKind::Keyword(Keyword::Nothing) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Literal(Literal::Nothing), span))
            }
            TokenKind::Keyword(Keyword::Me) => {
                self.pos += 1;
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Me, span))
            }
            TokenKind::Keyword(Keyword::New) => {
                self.pos += 1;
                let (class_name, _) = self.parse_plain_identifier("class name after New")?;
                let combined = merge(span, self.prev_span());
                self.bump_node(combined)?;
                Ok(Expr::new(ExprKind::New { class_name }, combined))
            }
            TokenKind::Identifier => {
                if token.text.eq_ignore_ascii_case("addressof") {
                    return Err(ParseError::new(
                        ParseErrorKind::UnsupportedAddressOf,
                        "AddressOf is not supported in the sandboxed VBA slice",
                        span,
                    ));
                }
                if token.text.eq_ignore_ascii_case("typeof") {
                    self.pos += 1;
                    let operand = self.parse_postfix()?;
                    self.expect_keyword(Keyword::Is, "Is")?;
                    let (type_name, _) =
                        self.parse_plain_identifier("type name after TypeOf ... Is")?;
                    let combined = merge(span, self.prev_span());
                    self.bump_node(combined)?;
                    return Ok(Expr::new(
                        ExprKind::TypeOfIs {
                            expr: Box::new(operand),
                            type_name,
                        },
                        combined,
                    ));
                }
                self.pos += 1;
                let (name, suffix) = split_identifier_suffix(&token.text);
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Name { name, suffix }, span))
            }
            TokenKind::Keyword(keyword) if keyword_is_contextual_name(*keyword) => {
                self.pos += 1;
                let (name, suffix) = split_identifier_suffix(&token.text);
                self.bump_node(span)?;
                Ok(Expr::new(ExprKind::Name { name, suffix }, span))
            }
            TokenKind::Dot => {
                self.pos += 1;
                let bang = self.consume_kind(&TokenKind::Bang);
                let (name, name_span) = self.parse_member_name()?;
                let combined = merge(span, name_span);
                self.bump_node(combined)?;
                Ok(Expr::new(ExprKind::WithMember { name, bang }, combined))
            }
            TokenKind::Bang => {
                self.pos += 1;
                let (name, name_span) = self.parse_member_name()?;
                let combined = merge(span, name_span);
                self.bump_node(combined)?;
                Ok(Expr::new(
                    ExprKind::WithMember { name, bang: true },
                    combined,
                ))
            }
            TokenKind::Hash => {
                self.pos += 1;
                self.parse_primary()
            }
            TokenKind::LParen => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                self.expect_kind(&TokenKind::RParen, "')'")?;
                let combined = merge(span, self.prev_span());
                Ok(Expr::new(ExprKind::Paren(Box::new(inner)), combined))
            }
            TokenKind::LBracket => {
                self.pos += 1;
                let (name, _) = self.parse_plain_identifier("bracketed identifier")?;
                self.expect_kind(&TokenKind::RBracket, "']'")?;
                let combined = merge(span, self.prev_span());
                self.bump_node(combined)?;
                Ok(Expr::new(ExprKind::Name { name, suffix: None }, combined))
            }
            _ => Err(ParseError::new(
                ParseErrorKind::InvalidExpression,
                format!("expected expression, found '{}'", token.text),
                span,
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockEnd {
    EndIf,
    EndSelect,
    EndWith,
    Else,
    ElseIf,
    Case,
    Next,
    Loop,
    Wend,
}

fn procedure_end_keyword(kind: ProcedureKind) -> Keyword {
    match kind {
        ProcedureKind::Sub => Keyword::Sub,
        ProcedureKind::Function => Keyword::Function,
        ProcedureKind::PropertyGet | ProcedureKind::PropertyLet | ProcedureKind::PropertySet => {
            Keyword::Property
        }
        ProcedureKind::Event => Keyword::Sub,
    }
}

fn procedure_end_word(kind: ProcedureKind) -> &'static str {
    match kind {
        ProcedureKind::Sub => "Sub",
        ProcedureKind::Function => "Function",
        ProcedureKind::PropertyGet | ProcedureKind::PropertyLet | ProcedureKind::PropertySet => {
            "Property"
        }
        ProcedureKind::Event => "Sub",
    }
}

fn keyword_is_contextual_name(keyword: Keyword) -> bool {
    matches!(
        keyword,
        Keyword::Get
            | Keyword::Let
            | Keyword::Set
            | Keyword::Type
            | Keyword::Error
            | Keyword::Base
            | Keyword::Compare
            | Keyword::Module
            | Keyword::Class
            | Keyword::Event
            | Keyword::Property
            | Keyword::Preserve
            | Keyword::Database
            | Keyword::Alias
            | Keyword::Lib
    )
}

/// Splits a trailing VBA type-declaration suffix from an identifier.
#[must_use]
pub fn split_identifier_suffix(text: &str) -> (String, Option<char>) {
    let mut chars = text.chars();
    let Some(last) = chars.next_back() else {
        return (String::new(), None);
    };
    if matches!(last, '%' | '&' | '!' | '#' | '@' | '$') {
        (chars.as_str().to_string(), Some(last))
    } else {
        (text.to_string(), None)
    }
}

fn merge(a: Span, b: Span) -> Span {
    Span::new(
        a.start.min(b.start),
        a.end.max(b.end),
        a.start_line,
        a.start_column,
        b.end_line,
        b.end_column,
    )
}
