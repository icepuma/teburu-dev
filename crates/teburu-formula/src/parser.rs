//! Recursive-descent/Pratt parser for Excel formulas.
//!
//! Precedence follows Excel documentation, including the two notable Excel
//! rules: unary `-` binds tighter than `^` (`-1^2` parses as `(-1)^2`), and
//! `^` is left-associative (`2^3^2` parses as `(2^3)^2`). Reference operators
//! (`:`, significant-space intersection, parenthesized `,` union) bind tighter
//! than unary operators. All binary operators associate left-to-right.

use crate::ast::{
    ArrayConstant, BinaryOp, CellRef, ColumnRef, Expr, ExprKind, Formula, MAX_COLUMN, MAX_ROW,
    Name, ReferenceQualifier, RowRef, SheetRange, UnaryOp,
};
use crate::error::{ParseError, ParseErrorKind};
use crate::lexer::{Token, TokenKind, lex_with_limits};
use crate::limits::Limits;
use crate::metadata::normalize_function_name;
use crate::span::Span;

const BP_COMPARISON: u8 = 10;
const BP_CONCAT: u8 = 20;
const BP_ADD: u8 = 30;
const BP_MUL: u8 = 40;
const BP_POW: u8 = 50;
const BP_PERCENT: u8 = 60;
const BP_UNARY: u8 = 70;
const BP_UNION: u8 = 80;
const BP_INTERSECT: u8 = 90;
const BP_IMPLICIT: u8 = 95;
const BP_RANGE: u8 = 100;
const BP_SPILL: u8 = 110;

/// Parses a formula with default [`Limits`].
///
/// A leading `=` is accepted and stripped from the AST (the raw input is still
/// retained in [`Formula::raw`]). Canonical printing omits the leading `=`.
pub fn parse_formula(text: &str) -> Result<Formula, ParseError> {
    parse_formula_with_limits(text, &Limits::default())
}

/// Parses a formula with explicit limits.
pub fn parse_formula_with_limits(text: &str, limits: &Limits) -> Result<Formula, ParseError> {
    let tokens = lex_with_limits(text, limits)?;
    let mut parser = Parser {
        source: text,
        tokens,
        pos: 0,
        limits: *limits,
        depth: 0,
        nodes: 0,
    };
    parser.parse_formula_root(text)
}

#[derive(Debug)]
struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    limits: Limits,
    depth: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn parse_formula_root(&mut self, raw: &str) -> Result<Formula, ParseError> {
        if self.tokens.is_empty() {
            return Err(ParseError::new(
                ParseErrorKind::EmptyFormula,
                "formula contains no expression",
                Span::new(0, raw.len()),
            ));
        }
        if matches!(self.peek_kind(), Some(TokenKind::Eq)) {
            let eq = self.next_token().expect("peeked token exists");
            if self.peek().is_none() {
                return Err(ParseError::new(
                    ParseErrorKind::EmptyFormula,
                    "formula contains no expression after '='",
                    eq.span,
                ));
            }
        }
        let root = self.parse_expr_bp(0, true)?;
        if let Some(token) = self.peek() {
            return Err(ParseError::new(
                ParseErrorKind::TrailingTokens,
                format!(
                    "unexpected {} after expression",
                    token_description(&token.kind)
                ),
                token.span,
            ));
        }
        Ok(Formula::new(raw, root))
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_kind(&self) -> Option<&TokenKind> {
        self.peek().map(|token| &token.kind)
    }

    fn next_token(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn current_span(&self) -> Span {
        self.peek()
            .map_or_else(|| Span::empty(self.source.len()), |token| token.span)
    }

    fn build(&mut self, kind: ExprKind, span: Span) -> Result<Expr, ParseError> {
        self.nodes += 1;
        if self.nodes > self.limits.max_ast_nodes {
            return Err(ParseError::new(
                ParseErrorKind::NodeLimitExceeded,
                format!(
                    "formula exceeds AST node limit {}",
                    self.limits.max_ast_nodes
                ),
                span,
            ));
        }
        Ok(Expr::new(kind, span))
    }

    fn parse_expr_bp(&mut self, min_bp: u8, allow_union: bool) -> Result<Expr, ParseError> {
        self.depth += 1;
        if self.depth > self.limits.max_nesting_depth {
            let span = self.current_span();
            self.depth -= 1;
            return Err(ParseError::new(
                ParseErrorKind::NestingLimitExceeded,
                format!(
                    "formula nesting exceeds limit {}",
                    self.limits.max_nesting_depth
                ),
                span,
            ));
        }
        let result = self.parse_expr_bp_inner(min_bp, allow_union);
        self.depth -= 1;
        result
    }

    fn parse_expr_bp_inner(&mut self, min_bp: u8, allow_union: bool) -> Result<Expr, ParseError> {
        let mut left = self.parse_prefix(allow_union)?;
        loop {
            if matches!(self.peek_kind(), Some(TokenKind::LParen)) && self.can_take_call(&left) {
                let open = self.next_token().expect("peeked LParen exists");
                let (args, close_span) = self.parse_call_args(open.span)?;
                let span = Span::new(left.span.start, close_span.end);
                let cell_ref_name = match &left.kind {
                    ExprKind::CellRef(_) => {
                        left.span.slice(self.source).map(normalize_function_name)
                    }
                    _ => None,
                };
                match &mut left.kind {
                    ExprKind::Name(name) => {
                        if name.qualifier.is_none() {
                            name.text = normalize_function_name(&name.text);
                        }
                    }
                    ExprKind::Boolean(value) => {
                        let flag = *value;
                        left.kind = ExprKind::Name(Name {
                            qualifier: None,
                            text: if flag { "TRUE" } else { "FALSE" }.to_string(),
                        });
                    }
                    ExprKind::CellRef(_) => {
                        if let Some(text) = cell_ref_name {
                            left.kind = ExprKind::Name(Name {
                                qualifier: None,
                                text,
                            });
                        }
                    }
                    _ => {}
                }
                let callee = Box::new(left);
                left = self.build(ExprKind::Call { callee, args }, span)?;
                continue;
            }
            if matches!(self.peek_kind(), Some(TokenKind::Percent)) && BP_PERCENT > min_bp {
                let token = self.next_token().expect("peeked percent exists");
                let span = Span::new(left.span.start, token.span.end);
                let operand = Box::new(left);
                left = self.build(ExprKind::Percent(operand), span)?;
                continue;
            }
            if matches!(self.peek_kind(), Some(TokenKind::Hash)) && BP_SPILL > min_bp {
                let token = self.next_token().expect("peeked hash exists");
                let span = Span::new(left.span.start, token.span.end);
                if !is_reference_like(&left) {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidReferenceOperand,
                        "spill operator '#' requires a reference operand",
                        span,
                    ));
                }
                let operand = Box::new(left);
                left = self.build(ExprKind::Spill(operand), span)?;
                continue;
            }
            if let Some((op, bp)) = self.peek_binary_op(allow_union)
                && bp > min_bp
            {
                let operator = self.next_token();
                let mut right = self.parse_expr_bp(bp, allow_union)?;
                if op == BinaryOp::Range {
                    let span = Span::new(left.span.start, right.span.end);
                    convert_range_operands(&mut left, &mut right, self.source, span)?;
                }
                if op == BinaryOp::Union
                    && (!is_reference_like(&left) || !is_reference_like(&right))
                {
                    let span = Span::new(left.span.start, right.span.end);
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidReferenceOperand,
                        "union operator ',' requires reference operands",
                        span,
                    ));
                }
                let span = Span::new(left.span.start, right.span.end);
                let left_box = Box::new(left);
                let right_box = Box::new(right);
                left = self.build(
                    ExprKind::Binary {
                        op,
                        left: left_box,
                        right: right_box,
                    },
                    span,
                )?;
                // Lower trim references here so binding, translation and evaluation
                // all see the same range and the same TRIMRANGE call.
                if let Some(Token {
                    kind: TokenKind::TrimRange(code),
                    span: op_span,
                    ..
                }) = operator
                {
                    let callee = self.build(
                        ExprKind::Name(Name {
                            qualifier: None,
                            text: "TRIMRANGE".into(),
                        }),
                        op_span,
                    )?;
                    let rows = self.build(ExprKind::Number(code.into()), op_span)?;
                    let cols = self.build(ExprKind::Number(code.into()), op_span)?;
                    left = self.build(
                        ExprKind::Call {
                            callee: Box::new(callee),
                            args: vec![left, rows, cols],
                        },
                        span,
                    )?;
                }
                continue;
            }
            let is_intersection = matches!(
                self.peek(),
                Some(token)
                    if token.leading_whitespace
                        && starts_reference_primary(&token.kind)
                        && is_reference_like(&left)
                        && BP_INTERSECT > min_bp
            );
            if is_intersection {
                let right = self.parse_expr_bp(BP_INTERSECT, allow_union)?;
                let span = Span::new(left.span.start, right.span.end);
                if !is_reference_like(&right) {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidReferenceOperand,
                        "intersection operator requires reference operands",
                        span,
                    ));
                }
                let left_box = Box::new(left);
                let right_box = Box::new(right);
                left = self.build(
                    ExprKind::Binary {
                        op: BinaryOp::Intersect,
                        left: left_box,
                        right: right_box,
                    },
                    span,
                )?;
                continue;
            }
            break;
        }
        Ok(left)
    }

    fn can_take_call(&self, left: &Expr) -> bool {
        match &left.kind {
            ExprKind::Name(_) | ExprKind::Boolean(_) => true,
            ExprKind::Call { .. } => self.peek().is_some_and(|token| !token.leading_whitespace),
            ExprKind::CellRef(cell) => {
                !cell.col_abs
                    && !cell.row_abs
                    && self.peek().is_some_and(|token| !token.leading_whitespace)
            }
            _ => false,
        }
    }

    fn peek_binary_op(&self, allow_union: bool) -> Option<(BinaryOp, u8)> {
        let kind = self.peek_kind()?;
        match kind {
            TokenKind::Plus => Some((BinaryOp::Add, BP_ADD)),
            TokenKind::Minus => Some((BinaryOp::Sub, BP_ADD)),
            TokenKind::Star => Some((BinaryOp::Mul, BP_MUL)),
            TokenKind::Slash => Some((BinaryOp::Div, BP_MUL)),
            TokenKind::Caret => Some((BinaryOp::Pow, BP_POW)),
            TokenKind::Ampersand => Some((BinaryOp::Concat, BP_CONCAT)),
            TokenKind::Eq => Some((BinaryOp::Eq, BP_COMPARISON)),
            TokenKind::Ne => Some((BinaryOp::Ne, BP_COMPARISON)),
            TokenKind::Lt => Some((BinaryOp::Lt, BP_COMPARISON)),
            TokenKind::Gt => Some((BinaryOp::Gt, BP_COMPARISON)),
            TokenKind::Le => Some((BinaryOp::Le, BP_COMPARISON)),
            TokenKind::Ge => Some((BinaryOp::Ge, BP_COMPARISON)),
            TokenKind::Colon | TokenKind::TrimRange(_) => Some((BinaryOp::Range, BP_RANGE)),
            TokenKind::Comma if allow_union => Some((BinaryOp::Union, BP_UNION)),
            _ => None,
        }
    }

    fn parse_prefix(&mut self, allow_union: bool) -> Result<Expr, ParseError> {
        let Some(token) = self.peek().cloned() else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEof,
                "expected expression",
                Span::empty(self.source.len()),
            ));
        };
        if matches!(
            token.kind,
            TokenKind::Plus | TokenKind::Minus | TokenKind::At
        ) {
            self.next_token();
            let operand = match token.kind {
                TokenKind::Plus | TokenKind::Minus => self.parse_expr_bp(BP_UNARY, allow_union)?,
                TokenKind::At => self.parse_expr_bp(BP_IMPLICIT, allow_union)?,
                _ => unreachable!(),
            };
            let span = Span::new(token.span.start, operand.span.end);
            let operand_box = Box::new(operand);
            match token.kind {
                TokenKind::Plus => self.build(
                    ExprKind::Unary {
                        op: UnaryOp::Plus,
                        operand: operand_box,
                    },
                    span,
                ),
                TokenKind::Minus => self.build(
                    ExprKind::Unary {
                        op: UnaryOp::Minus,
                        operand: operand_box,
                    },
                    span,
                ),
                TokenKind::At => self.build(ExprKind::ImplicitIntersection(operand_box), span),
                _ => unreachable!(),
            }
        } else {
            self.parse_primary()
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        if let Some((qualifier, qualifier_span)) = self.try_parse_qualifier()? {
            let target_token = self.next_token().ok_or_else(|| {
                ParseError::new(
                    ParseErrorKind::InvalidReference,
                    "expected reference after sheet qualifier",
                    Span::new(qualifier_span.end, qualifier_span.end),
                )
            })?;
            let span = Span::new(qualifier_span.start, target_token.span.end);
            let expr = match target_token.kind {
                TokenKind::CellRef(cell) => Expr::new(
                    ExprKind::CellRef(CellRef {
                        qualifier: Some(qualifier),
                        col: cell.col,
                        row: cell.row,
                        col_abs: cell.col_abs,
                        row_abs: cell.row_abs,
                    }),
                    span,
                ),
                TokenKind::Identifier(text) => Expr::new(
                    ExprKind::Name(Name {
                        qualifier: Some(qualifier),
                        text,
                    }),
                    span,
                ),
                TokenKind::Number(_) => {
                    let row = row_from_token(self.source, &target_token).ok_or_else(|| {
                        ParseError::new(
                            ParseErrorKind::InvalidReference,
                            "invalid row reference after sheet qualifier",
                            target_token.span,
                        )
                    })?;
                    Expr::new(
                        ExprKind::RowRef(RowRef {
                            qualifier: Some(qualifier),
                            row,
                            abs: false,
                        }),
                        span,
                    )
                }
                other => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidReference,
                        format!(
                            "expected cell reference or name after sheet qualifier, found {}",
                            token_description(&other)
                        ),
                        target_token.span,
                    ));
                }
            };
            self.nodes += 1;
            if self.nodes > self.limits.max_ast_nodes {
                return Err(ParseError::new(
                    ParseErrorKind::NodeLimitExceeded,
                    format!(
                        "formula exceeds AST node limit {}",
                        self.limits.max_ast_nodes
                    ),
                    span,
                ));
            }
            return Ok(expr);
        }

        // Table-qualified structured reference: Table1[...]
        if let (Some(first), Some(second)) =
            (self.peek().cloned(), self.tokens.get(self.pos + 1).cloned())
            && matches!(first.kind, TokenKind::Identifier(_))
            && !second.leading_whitespace
            && let TokenKind::Bracket(raw) = second.kind
        {
            self.pos += 2;
            let table_raw = self
                .source
                .get(first.span.start..first.span.end)
                .unwrap_or_default();
            let combined = format!("{table_raw}{raw}");
            let reference = crate::structured::parse_structured_reference(&combined)
                .map_err(|error| error.shifted(first.span.start))?;
            let span = first.span.merge(second.span);
            return self.build(ExprKind::StructuredRef(reference), span);
        }

        let token = self.next_token().ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::UnexpectedEof,
                "expected expression",
                Span::empty(self.source.len()),
            )
        })?;
        let span = token.span;
        match token.kind {
            TokenKind::Number(value) => self.build(ExprKind::Number(value), span),
            TokenKind::String(value) => self.build(ExprKind::Text(value), span),
            TokenKind::Boolean(value) => self.build(ExprKind::Boolean(value), span),
            TokenKind::Error(literal) => self.build(ExprKind::Error(literal), span),
            TokenKind::CellRef(cell) => self.build(
                ExprKind::CellRef(CellRef {
                    qualifier: None,
                    col: cell.col,
                    row: cell.row,
                    col_abs: cell.col_abs,
                    row_abs: cell.row_abs,
                }),
                span,
            ),
            TokenKind::Identifier(text) => self.build(
                ExprKind::Name(Name {
                    qualifier: None,
                    text,
                }),
                span,
            ),
            TokenKind::Bracket(raw) => {
                let reference = crate::structured::parse_structured_reference(&raw)
                    .map_err(|error| error.shifted(span.start))?;
                self.build(ExprKind::StructuredRef(reference), span)
            }
            TokenKind::QuotedSheet(_) => Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "quoted sheet name must be followed by '!'",
                span,
            )),
            TokenKind::R1C1(text) => Err(ParseError::new(
                ParseErrorKind::UnsupportedR1C1,
                format!("R1C1 reference '{text}' is not supported in A1 formula text"),
                span,
            )),
            TokenKind::LParen => {
                if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                    let close = self.next_token().expect("peeked RParen exists");
                    return Err(ParseError::new(
                        ParseErrorKind::UnexpectedToken,
                        "empty parentheses are not a valid expression",
                        Span::new(span.start, close.span.end),
                    ));
                }
                let mut inner = self.parse_expr_bp(0, true)?;
                let close = self.next_token().ok_or_else(|| {
                    ParseError::new(
                        ParseErrorKind::ExpectedClosingParen,
                        "expected ')' to close '('",
                        Span::empty(self.source.len()),
                    )
                })?;
                if !matches!(close.kind, TokenKind::RParen) {
                    return Err(ParseError::new(
                        ParseErrorKind::ExpectedClosingParen,
                        format!(
                            "expected ')' to close '(', found {}",
                            token_description(&close.kind)
                        ),
                        close.span,
                    ));
                }
                inner.span = Span::new(span.start, close.span.end);
                Ok(inner)
            }
            TokenKind::LBrace => self.parse_array_constant(span),
            TokenKind::RParen | TokenKind::RBrace | TokenKind::Comma | TokenKind::Semicolon => {
                Err(ParseError::new(
                    ParseErrorKind::UnexpectedToken,
                    format!(
                        "expected expression, found {}",
                        token_description(&token.kind)
                    ),
                    span,
                ))
            }
            other => Err(ParseError::new(
                ParseErrorKind::UnexpectedToken,
                format!("expected expression, found {}", token_description(&other)),
                span,
            )),
        }
    }

    fn try_parse_qualifier(&mut self) -> Result<Option<(ReferenceQualifier, Span)>, ParseError> {
        let Some(first) = self.tokens.get(self.pos).cloned() else {
            return Ok(None);
        };
        match &first.kind {
            TokenKind::QuotedSheet(value) => {
                let Some(bang) = self.tokens.get(self.pos + 1).cloned() else {
                    return Ok(None);
                };
                if !matches!(bang.kind, TokenKind::Bang) {
                    return Ok(None);
                }
                let qualifier = parse_quoted_qualifier(value, first.span)?;
                let span = first.span.merge(bang.span);
                self.pos += 2;
                Ok(Some((qualifier, span)))
            }
            TokenKind::Bracket(raw) => {
                let Some(second) = self.tokens.get(self.pos + 1).cloned() else {
                    return Ok(None);
                };
                if matches!(second.kind, TokenKind::Bang) {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidReference,
                        "external workbook qualifier is missing a sheet name",
                        first.span.merge(second.span),
                    ));
                }
                let workbook = bracket_inner(raw, first.span)?;
                if let TokenKind::QuotedSheet(sheet_value) = &second.kind {
                    let Some(third) = self.tokens.get(self.pos + 2).cloned() else {
                        return Ok(None);
                    };
                    if matches!(third.kind, TokenKind::Bang) {
                        let sheets = parse_sheet_range(sheet_value, second.span)?;
                        let span = first.span.merge(third.span);
                        self.pos += 3;
                        return Ok(Some((
                            ReferenceQualifier {
                                workbook: Some(workbook),
                                sheets,
                            },
                            span,
                        )));
                    }
                    return Ok(None);
                }
                if is_sheet_name_token(&second.kind) {
                    if let Some(third) = self.tokens.get(self.pos + 2).cloned()
                        && matches!(third.kind, TokenKind::Bang)
                    {
                        let sheet = self.token_source(&second);
                        let span = first.span.merge(third.span);
                        self.pos += 3;
                        return Ok(Some((
                            ReferenceQualifier {
                                workbook: Some(workbook),
                                sheets: SheetRange::Single(sheet.to_string()),
                            },
                            span,
                        )));
                    }
                    if let Some(third) = self.tokens.get(self.pos + 2).cloned()
                        && matches!(third.kind, TokenKind::Colon)
                        && let (Some(fourth), Some(fifth)) = (
                            self.tokens.get(self.pos + 3).cloned(),
                            self.tokens.get(self.pos + 4).cloned(),
                        )
                        && is_sheet_name_token(&fourth.kind)
                        && matches!(fifth.kind, TokenKind::Bang)
                    {
                        let first_sheet = self.token_source(&second).to_string();
                        let last_sheet = self.token_source(&fourth).to_string();
                        let span = first.span.merge(fifth.span);
                        self.pos += 5;
                        return Ok(Some((
                            ReferenceQualifier {
                                workbook: Some(workbook),
                                sheets: SheetRange::Range {
                                    first: first_sheet,
                                    last: last_sheet,
                                },
                            },
                            span,
                        )));
                    }
                }
                Ok(None)
            }
            kind if is_sheet_name_token(kind) => {
                let Some(second) = self.tokens.get(self.pos + 1).cloned() else {
                    return Ok(None);
                };
                if matches!(second.kind, TokenKind::Bang) {
                    let sheet = self.token_source(&first).to_string();
                    let span = first.span.merge(second.span);
                    self.pos += 2;
                    return Ok(Some((
                        ReferenceQualifier {
                            workbook: None,
                            sheets: SheetRange::Single(sheet),
                        },
                        span,
                    )));
                }
                if matches!(second.kind, TokenKind::Colon)
                    && let (Some(third), Some(fourth)) = (
                        self.tokens.get(self.pos + 2).cloned(),
                        self.tokens.get(self.pos + 3).cloned(),
                    )
                    && is_sheet_name_token(&third.kind)
                    && matches!(fourth.kind, TokenKind::Bang)
                {
                    let first_sheet = self.token_source(&first).to_string();
                    let last_sheet = self.token_source(&third).to_string();
                    let span = first.span.merge(fourth.span);
                    self.pos += 4;
                    return Ok(Some((
                        ReferenceQualifier {
                            workbook: None,
                            sheets: SheetRange::Range {
                                first: first_sheet,
                                last: last_sheet,
                            },
                        },
                        span,
                    )));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn token_source(&self, token: &Token) -> &'a str {
        self.source
            .get(token.span.start..token.span.end)
            .unwrap_or_default()
    }

    fn parse_call_args(&mut self, _open_span: Span) -> Result<(Vec<Expr>, Span), ParseError> {
        let mut args = Vec::new();
        if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            let close = self.next_token().expect("peeked RParen exists");
            return Ok((args, close.span));
        }
        loop {
            if matches!(
                self.peek_kind(),
                Some(TokenKind::Comma | TokenKind::Semicolon)
            ) {
                let separator = self.next_token().expect("peeked separator exists");
                let missing = self.build(ExprKind::Missing, Span::empty(separator.span.start))?;
                args.push(missing);
                if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                    let close = self.next_token().expect("peeked RParen exists");
                    let missing = self.build(ExprKind::Missing, Span::empty(close.span.start))?;
                    args.push(missing);
                    return Ok((args, close.span));
                }
                continue;
            }
            if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                let close = self.next_token().expect("peeked RParen exists");
                return Ok((args, close.span));
            }
            if self.peek().is_none() {
                return Err(ParseError::new(
                    ParseErrorKind::UnexpectedEof,
                    "expected ')' to close function call",
                    Span::empty(self.source.len()),
                ));
            }
            let arg = self.parse_expr_bp(0, false)?;
            args.push(arg);
            match self.peek_kind() {
                Some(TokenKind::Comma | TokenKind::Semicolon) => {
                    self.next_token();
                    if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                        let close = self.next_token().expect("peeked RParen exists");
                        let missing =
                            self.build(ExprKind::Missing, Span::empty(close.span.start))?;
                        args.push(missing);
                        return Ok((args, close.span));
                    }
                }
                Some(TokenKind::RParen) => {
                    let close = self.next_token().expect("peeked RParen exists");
                    return Ok((args, close.span));
                }
                Some(_) => {
                    let token = self.peek().expect("peeked token exists");
                    return Err(ParseError::new(
                        ParseErrorKind::UnexpectedToken,
                        format!(
                            "expected ',' or ')' in function call, found {}",
                            token_description(&token.kind)
                        ),
                        token.span,
                    ));
                }
                None => {
                    return Err(ParseError::new(
                        ParseErrorKind::UnexpectedEof,
                        "expected ')' to close function call",
                        Span::empty(self.source.len()),
                    ));
                }
            }
        }
    }

    fn parse_array_constant(&mut self, open_span: Span) -> Result<Expr, ParseError> {
        if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
            let close = self.next_token().expect("peeked RBrace exists");
            return Err(ParseError::new(
                ParseErrorKind::InvalidArrayConstant,
                "array constant cannot be empty",
                Span::new(open_span.start, close.span.end),
            ));
        }
        let mut rows: Vec<Vec<Expr>> = Vec::new();
        let mut current_row: Vec<Expr> = Vec::new();
        let mut total_elements = 0usize;
        let close_span;
        loop {
            let element = self.parse_array_element()?;
            total_elements += 1;
            if total_elements > self.limits.max_array_elements {
                return Err(ParseError::new(
                    ParseErrorKind::ArrayLimitExceeded,
                    format!(
                        "array constant exceeds element limit {}",
                        self.limits.max_array_elements
                    ),
                    element.span,
                ));
            }
            current_row.push(element);
            match self.peek_kind() {
                Some(TokenKind::Comma) => {
                    self.next_token();
                    if matches!(
                        self.peek_kind(),
                        Some(TokenKind::Comma | TokenKind::Semicolon | TokenKind::RBrace)
                    ) {
                        let span = self.current_span();
                        return Err(ParseError::new(
                            ParseErrorKind::InvalidArrayConstant,
                            "missing element in array constant",
                            span,
                        ));
                    }
                    if self.peek().is_none() {
                        return Err(ParseError::new(
                            ParseErrorKind::ExpectedClosingBrace,
                            "expected '}' to close array constant",
                            Span::empty(self.source.len()),
                        ));
                    }
                }
                Some(TokenKind::Semicolon) => {
                    self.next_token();
                    rows.push(std::mem::take(&mut current_row));
                    if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                        let span = self.current_span();
                        return Err(ParseError::new(
                            ParseErrorKind::InvalidArrayConstant,
                            "trailing ';' in array constant",
                            span,
                        ));
                    }
                    if self.peek().is_none() {
                        return Err(ParseError::new(
                            ParseErrorKind::ExpectedClosingBrace,
                            "expected '}' to close array constant",
                            Span::empty(self.source.len()),
                        ));
                    }
                }
                Some(TokenKind::RBrace) => {
                    let close = self.next_token().expect("peeked RBrace exists");
                    close_span = close.span;
                    rows.push(std::mem::take(&mut current_row));
                    break;
                }
                Some(_) => {
                    let token = self.peek().expect("peeked token exists");
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidArrayConstant,
                        format!(
                            "expected ',', ';' or '}}' in array constant, found {}",
                            token_description(&token.kind)
                        ),
                        token.span,
                    ));
                }
                None => {
                    return Err(ParseError::new(
                        ParseErrorKind::ExpectedClosingBrace,
                        "expected '}' to close array constant",
                        Span::empty(self.source.len()),
                    ));
                }
            }
        }
        let Some(first_len) = rows.first().map(Vec::len) else {
            return Err(ParseError::new(
                ParseErrorKind::InvalidArrayConstant,
                "array constant cannot be empty",
                Span::new(open_span.start, close_span.end),
            ));
        };
        if rows.iter().any(|row| row.len() != first_len) {
            return Err(ParseError::new(
                ParseErrorKind::InvalidArrayConstant,
                "array constant rows must have equal length",
                Span::new(open_span.start, close_span.end),
            ));
        }
        let span = Span::new(open_span.start, close_span.end);
        self.build(ExprKind::Array(ArrayConstant { rows }), span)
    }

    fn parse_array_element(&mut self) -> Result<Expr, ParseError> {
        let Some(token) = self.tokens.get(self.pos).cloned() else {
            return Err(ParseError::new(
                ParseErrorKind::ExpectedClosingBrace,
                "expected '}' to close array constant",
                Span::empty(self.source.len()),
            ));
        };
        match token.kind {
            TokenKind::Number(value) => {
                self.next_token();
                self.build(ExprKind::Number(value), token.span)
            }
            TokenKind::String(value) => {
                self.next_token();
                self.build(ExprKind::Text(value), token.span)
            }
            TokenKind::Boolean(value) => {
                self.next_token();
                self.build(ExprKind::Boolean(value), token.span)
            }
            TokenKind::Error(literal) => {
                self.next_token();
                self.build(ExprKind::Error(literal), token.span)
            }
            TokenKind::Plus | TokenKind::Minus => {
                let op = if matches!(token.kind, TokenKind::Plus) {
                    UnaryOp::Plus
                } else {
                    UnaryOp::Minus
                };
                self.next_token();
                let Some(number) = self.tokens.get(self.pos).cloned() else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidArrayConstant,
                        "expected number after unary sign in array constant",
                        Span::empty(self.source.len()),
                    ));
                };
                let TokenKind::Number(value) = number.kind else {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidArrayConstant,
                        "array constants may only contain literals",
                        number.span,
                    ));
                };
                self.next_token();
                let span = Span::new(token.span.start, number.span.end);
                let number_expr = self.build(ExprKind::Number(value), number.span)?;
                let operand = Box::new(number_expr);
                self.build(ExprKind::Unary { op, operand }, span)
            }
            TokenKind::Identifier(_)
            | TokenKind::CellRef(_)
            | TokenKind::QuotedSheet(_)
            | TokenKind::Bracket(_)
            | TokenKind::R1C1(_) => Err(ParseError::new(
                ParseErrorKind::InvalidArrayConstant,
                "array constants may only contain literals",
                token.span,
            )),
            _ => Err(ParseError::new(
                ParseErrorKind::InvalidArrayConstant,
                format!(
                    "array constants may only contain literals, found {}",
                    token_description(&token.kind)
                ),
                token.span,
            )),
        }
    }
}

fn token_description(kind: &TokenKind) -> String {
    match kind {
        TokenKind::Number(_) => "number".to_string(),
        TokenKind::String(_) => "string".to_string(),
        TokenKind::Boolean(_) => "boolean".to_string(),
        TokenKind::Error(_) => "error literal".to_string(),
        TokenKind::Identifier(text) => format!("identifier '{text}'"),
        TokenKind::CellRef(_) => "cell reference".to_string(),
        TokenKind::QuotedSheet(_) => "quoted sheet name".to_string(),
        TokenKind::Bracket(_) => "bracketed reference".to_string(),
        TokenKind::R1C1(_) => "R1C1 reference".to_string(),
        other => format!("'{}'", operator_spelling(other)),
    }
}

fn operator_spelling(kind: &TokenKind) -> &'static str {
    match kind {
        TokenKind::Plus => "+",
        TokenKind::Minus => "-",
        TokenKind::Star => "*",
        TokenKind::Slash => "/",
        TokenKind::Caret => "^",
        TokenKind::Ampersand => "&",
        TokenKind::Percent => "%",
        TokenKind::Eq => "=",
        TokenKind::Ne => "<>",
        TokenKind::Lt => "<",
        TokenKind::Gt => ">",
        TokenKind::Le => "<=",
        TokenKind::Ge => ">=",
        TokenKind::Colon => ":",
        TokenKind::TrimRange(1) => ".:",
        TokenKind::TrimRange(2) => ":.",
        TokenKind::TrimRange(_) => ".:.",
        TokenKind::Comma => ",",
        TokenKind::Semicolon => ";",
        TokenKind::Bang => "!",
        TokenKind::At => "@",
        TokenKind::Hash => "#",
        TokenKind::LParen => "(",
        TokenKind::RParen => ")",
        TokenKind::LBrace => "{",
        TokenKind::RBrace => "}",
        _ => "token",
    }
}

fn is_sheet_name_token(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Identifier(_) | TokenKind::Boolean(_) | TokenKind::CellRef(_)
    )
}

fn bracket_inner(raw: &str, span: Span) -> Result<String, ParseError> {
    let inner = raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| {
            ParseError::new(
                ParseErrorKind::InvalidReference,
                "malformed external workbook bracket",
                span,
            )
        })?;
    if inner.is_empty() {
        return Err(ParseError::new(
            ParseErrorKind::InvalidReference,
            "empty external workbook name",
            span,
        ));
    }
    Ok(inner.to_string())
}

fn parse_quoted_qualifier(value: &str, span: Span) -> Result<ReferenceQualifier, ParseError> {
    if let Some(rest) = value.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "quoted external workbook qualifier is missing ']'",
                span,
            ));
        };
        let workbook = &rest[..close];
        if workbook.is_empty() {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "empty external workbook name",
                span,
            ));
        }
        let sheet_part = &rest[close + 1..];
        if sheet_part.is_empty() {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "quoted external workbook qualifier is missing a sheet name",
                span,
            ));
        }
        let sheets = parse_sheet_range(sheet_part, span)?;
        Ok(ReferenceQualifier {
            workbook: Some(workbook.to_string()),
            sheets,
        })
    } else {
        let sheets = parse_sheet_range(value, span)?;
        Ok(ReferenceQualifier {
            workbook: None,
            sheets,
        })
    }
}

fn parse_sheet_range(text: &str, span: Span) -> Result<SheetRange, ParseError> {
    if let Some((first, last)) = text.split_once(':') {
        if first.is_empty() || last.is_empty() || last.contains(':') {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "malformed 3D sheet range qualifier",
                span,
            ));
        }
        Ok(SheetRange::Range {
            first: first.to_string(),
            last: last.to_string(),
        })
    } else {
        if text.is_empty() {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "empty sheet qualifier",
                span,
            ));
        }
        Ok(SheetRange::Single(text.to_string()))
    }
}

fn starts_reference_primary(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::CellRef(_)
            | TokenKind::Identifier(_)
            | TokenKind::QuotedSheet(_)
            | TokenKind::Bracket(_)
            | TokenKind::LParen
            | TokenKind::At
            | TokenKind::Number(_)
    )
}

fn is_reference_like(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::CellRef(_)
        | ExprKind::ColumnRef(_)
        | ExprKind::RowRef(_)
        | ExprKind::Name(_)
        | ExprKind::StructuredRef(_)
        | ExprKind::Spill(_)
        | ExprKind::ImplicitIntersection(_)
        | ExprKind::Call { .. } => true,
        ExprKind::Binary { op, .. } => {
            matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union)
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Copy)]
enum RangeCandidate {
    Column(u32, bool),
    Row(u32, bool),
    Other,
}

fn classify_range_candidate(expr: &Expr, source: &str) -> RangeCandidate {
    match &expr.kind {
        ExprKind::ColumnRef(column) => RangeCandidate::Column(column.col, column.abs),
        ExprKind::RowRef(row) => RangeCandidate::Row(row.row, row.abs),
        ExprKind::Name(name) => {
            if let Some((col, abs)) = parse_column_text(&name.text) {
                RangeCandidate::Column(col, abs)
            } else if let Some((row, abs)) = parse_row_text(&name.text) {
                RangeCandidate::Row(row, abs)
            } else {
                RangeCandidate::Other
            }
        }
        ExprKind::Number(_) => {
            if let Some(row) = row_from_span(source, expr.span) {
                RangeCandidate::Row(row, false)
            } else {
                RangeCandidate::Other
            }
        }
        _ => RangeCandidate::Other,
    }
}

fn convert_range_operands(
    left: &mut Expr,
    right: &mut Expr,
    source: &str,
    span: Span,
) -> Result<(), ParseError> {
    let left_candidate = classify_range_candidate(left, source);
    let right_candidate = classify_range_candidate(right, source);
    match (left_candidate, right_candidate) {
        (
            RangeCandidate::Column(left_col, left_abs),
            RangeCandidate::Column(right_col, right_abs),
        ) => {
            apply_column(left, left_col, left_abs);
            apply_column(right, right_col, right_abs);
        }
        (RangeCandidate::Row(left_row, left_abs), RangeCandidate::Row(right_row, right_abs)) => {
            apply_row(left, left_row, left_abs);
            apply_row(right, right_row, right_abs);
        }
        (RangeCandidate::Other, RangeCandidate::Other) => {}
        _ => {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReferenceOperand,
                "incompatible operands for range operator ':'",
                span,
            ));
        }
    }
    if !is_reference_like(left) || !is_reference_like(right) {
        return Err(ParseError::new(
            ParseErrorKind::InvalidReferenceOperand,
            "range operator ':' requires reference operands",
            span,
        ));
    }
    Ok(())
}

fn apply_column(expr: &mut Expr, col: u32, abs: bool) {
    let qualifier = match &expr.kind {
        ExprKind::Name(name) => name.qualifier.clone(),
        ExprKind::ColumnRef(column) => column.qualifier.clone(),
        _ => None,
    };
    expr.kind = ExprKind::ColumnRef(ColumnRef {
        qualifier,
        col,
        abs,
    });
}

fn apply_row(expr: &mut Expr, row: u32, abs: bool) {
    let qualifier = match &expr.kind {
        ExprKind::Name(name) => name.qualifier.clone(),
        ExprKind::RowRef(existing) => existing.qualifier.clone(),
        _ => None,
    };
    expr.kind = ExprKind::RowRef(RowRef {
        qualifier,
        row,
        abs,
    });
}

fn parse_column_text(text: &str) -> Option<(u32, bool)> {
    let (abs, letters) = match text.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if letters.is_empty()
        || letters.len() > 3
        || !letters.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return None;
    }
    let mut col = 0u32;
    for byte in letters.bytes() {
        let digit = u32::from(byte.to_ascii_uppercase().wrapping_sub(b'A')) + 1;
        col = col.checked_mul(26)?.checked_add(digit)?;
    }
    if col == 0 || col > MAX_COLUMN {
        return None;
    }
    Some((col, abs))
}

fn parse_row_text(text: &str) -> Option<(u32, bool)> {
    let (abs, digits) = match text.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if digits.starts_with('0') {
        return None;
    }
    let row = digits.parse::<u32>().ok()?;
    if row == 0 || row > MAX_ROW {
        return None;
    }
    Some((row, abs))
}

fn row_from_span(source: &str, span: Span) -> Option<u32> {
    let raw = span.slice(source)?;
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) || raw.starts_with('0') {
        return None;
    }
    let row = raw.parse::<u32>().ok()?;
    if row == 0 || row > MAX_ROW {
        return None;
    }
    Some(row)
}

fn row_from_token(source: &str, token: &Token) -> Option<u32> {
    match token.kind {
        TokenKind::Number(_) => row_from_span(source, token.span),
        _ => None,
    }
}
