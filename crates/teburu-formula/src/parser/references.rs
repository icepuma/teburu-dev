use super::{
    ArrayConstant, BinaryOp, ColumnRef, Expr, ExprKind, MAX_COLUMN, MAX_ROW, ParseError,
    ParseErrorKind, Parser, RangeCandidate, ReferenceQualifier, RowRef, SheetRange, Span, Token,
    TokenKind, bracket_inner, is_sheet_name_token, parse_quoted_qualifier, parse_sheet_range,
    token_description,
};

impl<'a> Parser<'a> {
    pub(super) fn try_parse_qualifier(
        &mut self,
    ) -> Result<Option<(ReferenceQualifier, Span)>, ParseError> {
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

    pub(super) fn parse_call_args(
        &mut self,
        _open_span: Span,
    ) -> Result<(Vec<Expr>, Span), ParseError> {
        let mut args = Vec::new();
        let mut height = 1;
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
            height = height.max(self.height);
            self.height = height;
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

    pub(super) fn parse_array_constant(&mut self, open_span: Span) -> Result<Expr, ParseError> {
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
}

pub(super) fn is_reference_like(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::CellRef(_)
        | ExprKind::ColumnRef(_)
        | ExprKind::RowRef(_)
        | ExprKind::Name(_)
        | ExprKind::StructuredRef(_)
        | ExprKind::Spill(_)
        | ExprKind::ImplicitIntersection(_)
        | ExprKind::Call { .. }
        | ExprKind::Error(super::ErrorLiteral::Ref) => true,
        ExprKind::Binary { op, .. } => {
            matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union)
        }
        _ => false,
    }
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

pub(super) fn convert_range_operands(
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

pub(super) fn row_from_token(source: &str, token: &Token) -> Option<u32> {
    match token.kind {
        TokenKind::Number(_) => row_from_span(source, token.span),
        _ => None,
    }
}
