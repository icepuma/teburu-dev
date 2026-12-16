//! Recursive-descent parser for the VBA language slice.
//!
//! The parser consumes the tokens produced by [`crate::lexer`] and builds the
//! span-carrying AST in [`crate::ast`]. It is case-insensitive for keywords and
//! identifiers, handles type-declaration suffixes, line continuations,
//! comments, colon statement separators, labels, numeric line numbers, and
//! basic conditional-compilation directives (`#If`/`#ElseIf`/`#Else`/`#End If`
//! and `#Const`). Unsupported constructs produce typed diagnostics with source
//! spans. All recursion is bounded by [`ParserLimits`].

mod blocks;
mod declarations;
mod expressions;
mod statements;

use crate::value::Value;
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
    parse_module_with_options(source, limits, false, None)
}

/// Parses a module with structured VFS file statements (`Open`, `Print #`, ...)
/// instead of legacy unsupported placeholders.
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered in source order.
pub fn parse_module_structured(source: &str, limits: &ParserLimits) -> Result<Module, ParseError> {
    parse_module_with_options(source, limits, true, None)
}

pub(crate) fn parse_module_with_options(
    source: &str,
    limits: &ParserLimits,
    structured_files: bool,
    project: Option<&BTreeMap<String, Value>>,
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
    let processed = preprocess_conditional_compilation(source, limits, project)?;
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
        default_types: BTreeMap::new(),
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

fn default_conditions(limits: &ParserLimits) -> Conditions<'_> {
    let mut constants = BTreeMap::new();
    constants.insert("vba7".to_string(), Value::Bool(true));
    constants.insert("vba6".to_string(), Value::Bool(true));
    constants.insert("win32".to_string(), Value::Bool(false));
    constants.insert("win64".to_string(), Value::Bool(false));
    constants.insert("mac".to_string(), Value::Bool(false));

    Conditions {
        project: None,
        constants,
        limits,
        text_left: limits.max_source_bytes,
    }
}

pub(crate) fn project_constants(
    text: Option<&str>,
    limits: &ParserLimits,
) -> Result<BTreeMap<String, Value>, ParseError> {
    let mut conditions = default_conditions(limits);
    if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
        let span = Span::new(0, 0, 1, 1, 1, 1);
        if text.len() > limits.max_source_bytes {
            return Err(ParseError::new(
                ParseErrorKind::Lex(LexErrorKind::SourceTooLong),
                "Project constants exceed source limit",
                span,
            ));
        }
        // Colons inside string literals and time literals belong to the value.
        let mut delimiter = None;
        for definition in text.split(|c| {
            match delimiter {
                Some(end) if c == end => delimiter = None,
                None if matches!(c, '"' | '#') => delimiter = Some(c),
                None if c == ':' => return true,
                _ => {}
            }
            false
        }) {
            parse_cond_const(definition, &mut conditions, span)?;
        }
    }
    Ok(conditions.constants)
}

fn preprocess_conditional_compilation(
    source: &str,
    limits: &ParserLimits,
    project: Option<&BTreeMap<String, Value>>,
) -> Result<String, ParseError> {
    let mut output = String::with_capacity(source.len());
    let mut stack: Vec<CondBranch> = Vec::new();
    let mut conditions = match project {
        Some(_) => Conditions {
            constants: BTreeMap::new(),
            project,
            limits,
            text_left: limits.max_source_bytes,
        },
        None => default_conditions(limits),
    };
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
                    .take_while(char::is_ascii_alphabetic)
                    .map(char::len_utf8)
                    .sum::<usize>();
                if word_len == 0 {
                    None
                } else {
                    let suffix = rest[word_len..].trim_start();
                    // Apostrophes inside quoted constants are part of the text.
                    let mut quoted = false;
                    let comment = suffix.find(|c| {
                        if c == '"' {
                            quoted = !quoted;
                        }
                        c == '\'' && !quoted
                    });
                    Some((
                        &rest[..word_len],
                        suffix[..comment.unwrap_or(suffix.len())].trim_end(),
                    ))
                }
            });
        let active = stack.last().is_none_or(|branch| branch.active);
        if let Some((word, rest)) = directive {
            if word.eq_ignore_ascii_case("if") {
                let parent_active = active;
                if stack.len() >= limits.max_nesting_depth {
                    return Err(ParseError::new(
                        ParseErrorKind::NestingTooDeep,
                        "Too many nested #If directives",
                        span,
                    ));
                }
                let condition_text = condition_before_then(rest, span)?;
                let cond_true = parent_active && conditions.test(condition_text, span)?;
                stack.push(CondBranch {
                    parent_active,
                    branch_taken: cond_true,
                    seen_else: false,
                    active: cond_true,
                });
                append_spaces(&mut output, line_body, newline);
                continue;
            }
            let is_else = word.eq_ignore_ascii_case("else");
            if is_else || word.eq_ignore_ascii_case("elseif") {
                let Some(branch) = stack.last_mut() else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        format!("#{word} without matching #If"),
                        span,
                    ));
                };
                if branch.seen_else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "Unexpected branch after #Else",
                        span,
                    ));
                }
                let condition = if is_else {
                    if !rest.is_empty() {
                        return Err(invalid_condition(span));
                    }
                    None
                } else {
                    Some(condition_before_then(rest, span)?)
                };
                branch.seen_else = is_else;
                branch.active = branch.parent_active
                    && !branch.branch_taken
                    && match condition {
                        Some(expr) => conditions.test(expr, span)?,
                        None => true,
                    };
                branch.branch_taken |= branch.active;
                append_spaces(&mut output, line_body, newline);
                continue;
            }
            if word.eq_ignore_ascii_case("end") && rest.eq_ignore_ascii_case("if") {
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
            if word.eq_ignore_ascii_case("const") {
                if active {
                    parse_cond_const(rest, &mut conditions, span)?;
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
    debug_assert_eq!(output.len(), source.len());
    Ok(output)
}

fn eof_line_span(source: &str, line: u32) -> Span {
    Span::new(source.len(), source.len(), line, 1, line, 1)
}

fn append_spaces(output: &mut String, line_body: &str, newline: &str) {
    // Tokens after inactive Unicode source must retain their original byte offsets.
    output.extend(std::iter::repeat_n(' ', line_body.len()));
    output.push_str(newline);
}

fn condition_before_then(rest: &str, span: Span) -> Result<&str, ParseError> {
    rest.rsplit_once(char::is_whitespace)
        .filter(|(expr, keyword)| !expr.trim().is_empty() && keyword.eq_ignore_ascii_case("then"))
        .map(|(expr, _)| expr.trim())
        .ok_or_else(|| invalid_condition(span))
}

struct CondBranch {
    parent_active: bool,
    branch_taken: bool,
    seen_else: bool,
    active: bool,
}

fn parse_cond_const(
    rest: &str,
    conditions: &mut Conditions<'_>,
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
    if !name.starts_with(char::is_alphabetic)
        || name.len() > 1024
        || !name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
    {
        return Err(ParseError::new(
            ParseErrorKind::InvalidStatement,
            "invalid #Const name",
            span,
        ));
    }
    let value = conditions.eval(value.trim(), span)?;
    conditions
        .constants
        .insert(name.to_ascii_lowercase(), value);
    Ok(())
}

struct Conditions<'a> {
    project: Option<&'a BTreeMap<String, Value>>,
    constants: BTreeMap<String, Value>,
    limits: &'a ParserLimits,
    text_left: usize,
}

enum CondOp {
    Open,
    Prefix(UnaryOp),
    Binary(BinaryOp, u8),
}

impl CondOp {
    fn precedence(&self) -> u8 {
        match self {
            Self::Open => 0,
            Self::Prefix(UnaryOp::Not) => 6,
            Self::Prefix(_) => 13,
            Self::Binary(_, priority) => *priority,
        }
    }

    fn binary(token: &TokenKind) -> Option<Self> {
        use BinaryOp as B;
        use TokenKind as T;
        let (op, priority) = match token {
            T::Keyword(Keyword::Imp) => (B::Imp, 1),
            T::Keyword(Keyword::Eqv) => (B::Eqv, 2),
            T::Keyword(Keyword::Xor) => (B::Xor, 3),
            T::Keyword(Keyword::Or) => (B::Or, 4),
            T::Keyword(Keyword::And) => (B::And, 5),
            T::Keyword(Keyword::Like) => (B::Like, 7),
            T::Eq => (B::Eq, 7),
            T::Ne => (B::Ne, 7),
            T::Lt => (B::Lt, 7),
            T::Le => (B::Le, 7),
            T::Gt => (B::Gt, 7),
            T::Ge => (B::Ge, 7),
            T::Ampersand => (B::Concat, 8),
            T::Plus => (B::Add, 9),
            T::Minus => (B::Sub, 9),
            T::Keyword(Keyword::Mod) => (B::Mod, 10),
            T::Backslash => (B::IntDiv, 11),
            T::Star => (B::Mul, 12),
            T::Slash => (B::Div, 12),
            T::Caret => (B::Pow, 14),
            _ => return None,
        };
        Some(Self::Binary(op, priority))
    }
}

fn invalid_condition(span: Span) -> ParseError {
    ParseError::new(
        ParseErrorKind::InvalidExpression,
        "Invalid conditional compilation expression",
        span,
    )
}

impl Conditions<'_> {
    fn test(&mut self, text: &str, span: Span) -> Result<bool, ParseError> {
        self.eval(text, span)?
            .to_bool()
            .map_err(|_| invalid_condition(span))
    }

    // Charge both references and computed strings. A short sequence of
    // #Const declarations can otherwise double the allocation at each step.
    fn charge(&mut self, value: &Value, span: Span) -> Result<(), ParseError> {
        if let Value::String(s) = value {
            self.text_left = self.text_left.checked_sub(s.len()).ok_or_else(|| {
                ParseError::new(
                    ParseErrorKind::Lex(LexErrorKind::LiteralTooLong),
                    "Conditional text exceeds source byte budget",
                    span,
                )
            })?;
        }
        Ok(())
    }

    fn apply(&mut self, op: CondOp, values: &mut Vec<Value>, span: Span) -> Result<(), ParseError> {
        let invalid = || invalid_condition(span);
        let right = values.pop().ok_or_else(invalid)?;
        let result = match op {
            CondOp::Open => return Err(invalid()),
            CondOp::Prefix(op) => right.unary(op),
            CondOp::Binary(op, _) => {
                values
                    .pop()
                    .ok_or_else(invalid)?
                    .binary(&op, &right, OptionCompare::Binary)
            }
        }
        .map_err(|_| invalid())?;
        self.charge(&result, span)?;
        values.push(result);
        Ok(())
    }

    // Use explicit stacks for long prefix and exponent chains. Only literal
    // values and constants can enter this evaluator. No host calls are possible.
    fn eval(&mut self, text: &str, span: Span) -> Result<Value, ParseError> {
        // A leading '=' keeps the lexer from reading a number as a line label.
        let lexed = Lexer::with_limits(
            &format!("={text}"),
            LexerLimits {
                max_source_bytes: self.limits.max_source_bytes,
                max_tokens: self.limits.max_tokens.saturating_add(1),
                max_identifier_bytes: 1024,
                max_literal_bytes: 64 * 1024,
            },
        )
        .tokenize();
        if let Some(error) = lexed.errors.into_iter().next() {
            return Err(ParseError::new(
                ParseErrorKind::Lex(error.kind),
                error.message,
                span,
            ));
        }
        let invalid = || invalid_condition(span);
        let mut values = Vec::new();
        let mut ops = Vec::new();
        let mut depth = 0;
        let mut operand = true;
        for token in lexed.tokens.into_iter().skip(1) {
            if operand {
                let value = match token.kind {
                    TokenKind::LParen => {
                        depth += 1;
                        if depth > self.limits.max_nesting_depth.min(32) {
                            return Err(ParseError::new(
                                ParseErrorKind::NestingTooDeep,
                                "Too many nested conditional parentheses",
                                span,
                            ));
                        }
                        ops.push(CondOp::Open);
                        continue;
                    }
                    TokenKind::Keyword(Keyword::Not) | TokenKind::Plus | TokenKind::Minus => {
                        ops.push(CondOp::Prefix(match token.kind {
                            TokenKind::Plus => UnaryOp::Plus,
                            TokenKind::Minus => UnaryOp::Minus,
                            _ => UnaryOp::Not,
                        }));
                        continue;
                    }
                    TokenKind::Number(n) => {
                        crate::interpreter::number_literal_to_value(&n).map_err(|_| invalid())?
                    }
                    TokenKind::StringLiteral(s) => Value::String(s),
                    TokenKind::Keyword(Keyword::True) => Value::Bool(true),
                    TokenKind::Keyword(Keyword::False) => Value::Bool(false),
                    TokenKind::Keyword(Keyword::Empty) => Value::Empty,
                    TokenKind::Keyword(Keyword::Null) => Value::Null,
                    TokenKind::Keyword(Keyword::Nothing) => Value::Object(None),
                    TokenKind::DateLiteral(text) => {
                        Value::Date(crate::datetime::parse_date_text(&text).ok_or_else(invalid)?)
                    }
                    TokenKind::Identifier => {
                        let key = token.text.to_ascii_lowercase();
                        self.constants
                            .get(&key)
                            .or_else(|| self.project?.get(&key))
                            .cloned()
                            .unwrap_or(Value::Empty)
                    }
                    _ => return Err(invalid()),
                };
                self.charge(&value, span)?;
                values.push(value);
                operand = false;
            } else if token.kind == TokenKind::RParen {
                loop {
                    let op = ops.pop().ok_or_else(invalid)?;
                    if matches!(op, CondOp::Open) {
                        break;
                    }
                    self.apply(op, &mut values, span)?;
                }
                depth -= 1;
            } else {
                let next = CondOp::binary(&token.kind).ok_or_else(invalid)?;
                let right_assoc = matches!(next, CondOp::Binary(BinaryOp::Pow, _));
                while ops.last().is_some_and(|op| {
                    op.precedence() > next.precedence()
                        || (!right_assoc && op.precedence() == next.precedence())
                }) {
                    self.apply(ops.pop().ok_or_else(invalid)?, &mut values, span)?;
                }
                ops.push(next);
                operand = true;
            }
        }
        if operand || depth != 0 {
            return Err(invalid());
        }
        for op in ops.into_iter().rev() {
            self.apply(op, &mut values, span)?;
        }
        values.pop().ok_or_else(invalid)
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    limits: ParserLimits,
    node_count: usize,
    depth: usize,
    eof_span: Span,
    structured_files: bool,
    default_types: BTreeMap<char, &'static str>,
}

fn default_type_statement(word: &str) -> Option<&'static str> {
    match word.to_ascii_lowercase().as_str() {
        "defint" => Some("Integer"),
        "deflng" => Some("Long"),
        "defbool" => Some("Boolean"),
        "defstr" => Some("String"),
        "defbyte" => Some("Byte"),
        "defcur" => Some("Currency"),
        "defdbl" => Some("Double"),
        "defsng" => Some("Single"),
        "defdate" => Some("Date"),
        "defobj" => Some("Object"),
        "defvar" => Some("Variant"),
        _ => None,
    }
}

impl Parser {
    fn parse_default_types(&mut self, ty: &'static str) -> Result<(), ParseError> {
        let span = self.advance().span;
        let invalid = || {
            ParseError::new(
                ParseErrorKind::InvalidDeclaration,
                "Expected disjoint DefType letter ranges A-Z",
                span,
            )
        };
        let letter = |parser: &mut Self| {
            let (name, suffix, _) = parser.parse_identifier_token("DefType letter")?;
            if name.len() != 1 || suffix.is_some() {
                return Err(invalid());
            }
            name.chars()
                .next()
                .filter(char::is_ascii_alphabetic)
                .map(|c| c.to_ascii_lowercase())
                .ok_or_else(invalid)
        };
        loop {
            let first = letter(self)?;
            let last = if self.consume_kind(&TokenKind::Minus) {
                letter(self)?
            } else {
                first
            };
            if last < first || self.default_types.range(first..=last).next().is_some() {
                return Err(invalid());
            }
            self.default_types.extend((first..=last).map(|c| (c, ty)));
            if !self.consume_kind(&TokenKind::Comma) {
                break;
            }
        }
        self.expect_line_end()
    }

    fn default_type(&self, name: &str, suffix: Option<char>, span: Span) -> Option<TypeRef> {
        if suffix.is_some() {
            return None;
        }
        let &ty = self
            .default_types
            .get(&name.chars().next()?.to_ascii_lowercase())?;
        Some(TypeRef {
            name: ty.into(),
            suffix: None,
            is_new: false,
            is_array: false,
            span,
        })
    }

    fn parse_module_inner(&mut self) -> Result<Module, ParseError> {
        let mut module = Module {
            name: None,
            attributes: Vec::new(),
            options: ModuleOptions::default(),
            default_types: BTreeMap::new(),
            declarations: Vec::new(),
        };
        loop {
            self.skip_separators();
            let Some(token) = self.peek() else {
                break;
            };
            if token.kind == TokenKind::Identifier
                && let Some(ty) = default_type_statement(&token.text)
            {
                if module.procedures().next().is_some() {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidDeclaration,
                        "DefType must precede procedures",
                        token.span,
                    ));
                }
                self.parse_default_types(ty)?;
                continue;
            }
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
        module.default_types = std::mem::take(&mut self.default_types);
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

    // ----- module header items --------------------------------------------

    // ----- module declarations --------------------------------------------

    // ----- statements ------------------------------------------------------

    // ----- expressions -----------------------------------------------------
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
        ProcedureKind::Sub | ProcedureKind::Event => Keyword::Sub,
        ProcedureKind::Function => Keyword::Function,
        ProcedureKind::PropertyGet | ProcedureKind::PropertyLet | ProcedureKind::PropertySet => {
            Keyword::Property
        }
    }
}

fn procedure_end_word(kind: ProcedureKind) -> &'static str {
    match kind {
        ProcedureKind::Sub | ProcedureKind::Event => "Sub",
        ProcedureKind::Function => "Function",
        ProcedureKind::PropertyGet | ProcedureKind::PropertyLet | ProcedureKind::PropertySet => {
            "Property"
        }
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
