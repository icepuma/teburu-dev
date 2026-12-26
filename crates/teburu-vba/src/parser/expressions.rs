use super::{
    Arg, BinaryOp, Expr, ExprKind, Keyword, Literal, ParseError, ParseErrorKind, Parser, Span,
    TokenKind, UnaryOp, keyword_is_contextual_name, merge, split_identifier_suffix,
};

/// Precedence level of the prefix operator `Not`.
const NOT_LEVEL: u8 = 6;

impl Parser {
    /// Parses operators whose precedence level is at least `min_level`.
    ///
    /// One function handles every left-associative level, so a nested operand
    /// needs few native stack frames. `Not` binds between `And` and the
    /// comparison operators.
    pub(super) fn parse_binary(&mut self, min_level: u8) -> Result<Expr, ParseError> {
        let mut left = if min_level <= NOT_LEVEL && self.consume_keyword(Keyword::Not) {
            let start = self.prev_span();
            self.parse_operand(UnaryOp::Not, start)?
        } else {
            self.parse_unary()?
        };
        while let Some((op, level)) = self.peek_binary_operator()
            && level >= min_level
        {
            self.pos += 1;
            self.bump_operator()?;
            let right = self.parse_binary(level + 1)?;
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

    fn peek_binary_operator(&self) -> Option<(BinaryOp, u8)> {
        Some(match self.peek_kind()? {
            TokenKind::Keyword(Keyword::Imp) => (BinaryOp::Imp, 1),
            TokenKind::Keyword(Keyword::Eqv) => (BinaryOp::Eqv, 2),
            TokenKind::Keyword(Keyword::Xor) => (BinaryOp::Xor, 3),
            TokenKind::Keyword(Keyword::Or) => (BinaryOp::Or, 4),
            TokenKind::Identifier if self.peek_ident_text("orelse") => (BinaryOp::OrElse, 4),
            TokenKind::Keyword(Keyword::And) => (BinaryOp::And, 5),
            TokenKind::Identifier if self.peek_ident_text("andalso") => (BinaryOp::AndAlso, 5),
            // Level 6 is the prefix operator `Not`.
            TokenKind::Eq => (BinaryOp::Eq, 7),
            TokenKind::Ne => (BinaryOp::Ne, 7),
            TokenKind::Lt => (BinaryOp::Lt, 7),
            TokenKind::Le => (BinaryOp::Le, 7),
            TokenKind::Gt => (BinaryOp::Gt, 7),
            TokenKind::Ge => (BinaryOp::Ge, 7),
            TokenKind::Keyword(Keyword::Like) => (BinaryOp::Like, 7),
            TokenKind::Keyword(Keyword::Is) => (BinaryOp::Is, 7),
            TokenKind::Identifier if self.peek_ident_text("isnot") => (BinaryOp::IsNot, 7),
            TokenKind::Ampersand => (BinaryOp::Concat, 8),
            TokenKind::Plus => (BinaryOp::Add, 9),
            TokenKind::Minus => (BinaryOp::Sub, 9),
            TokenKind::Keyword(Keyword::Mod) => (BinaryOp::Mod, 10),
            TokenKind::Backslash => (BinaryOp::IntDiv, 11),
            TokenKind::Star => (BinaryOp::Mul, 12),
            TokenKind::Slash => (BinaryOp::Div, 12),
            _ => return None,
        })
    }

    /// Parses the operand of a prefix operator. Each prefix counts as one
    /// nesting level because the parser recurses for it.
    fn parse_operand(&mut self, op: UnaryOp, start: Span) -> Result<Expr, ParseError> {
        self.enter_depth(start)?;
        let operand = if op == UnaryOp::Not {
            self.parse_binary(NOT_LEVEL)
        } else {
            self.parse_unary()
        };
        self.leave_depth();
        let operand = operand?;
        let span = merge(start, operand.span);
        Ok(Expr::new(
            ExprKind::Unary {
                op,
                operand: Box::new(operand),
            },
            span,
        ))
    }

    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        let op = match self.peek_kind() {
            Some(TokenKind::Plus) => UnaryOp::Plus,
            Some(TokenKind::Minus) => UnaryOp::Minus,
            _ => return self.parse_power(),
        };
        let start = self.advance().span;
        self.parse_operand(op, start)
    }

    fn parse_power(&mut self) -> Result<Expr, ParseError> {
        let base = self.parse_postfix()?;
        if self.check_at(&TokenKind::Caret) {
            self.pos += 1;
            self.enter_depth(base.span)?;
            let exponent = self.parse_unary();
            self.leave_depth();
            let exponent = exponent?;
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

    pub(super) fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
        self.parse_postfix_with_call_pos().map(|(expr, _)| expr)
    }

    pub(super) fn parse_postfix_with_call_pos(
        &mut self,
    ) -> Result<(Expr, Option<usize>), ParseError> {
        let mut expr = self.parse_primary()?;
        let mut last_call_lparen = None;
        loop {
            if self.consume_kind(&TokenKind::Dot) {
                self.bump_operator()?;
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
                last_call_lparen = None;
            } else if self.consume_kind(&TokenKind::Bang) {
                self.bump_operator()?;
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
                last_call_lparen = None;
            } else if self.check_at(&TokenKind::LParen) {
                let lparen_pos = self.pos;
                self.bump_operator()?;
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
                last_call_lparen = Some(lparen_pos);
            } else {
                break;
            }
        }
        Ok((expr, last_call_lparen))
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

    pub(super) fn parse_call_arguments(
        &mut self,
        parenthesized: bool,
    ) -> Result<Vec<Arg>, ParseError> {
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
            && matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_))
            && let Some(next) = self.peek_at(1)
            && next.kind == TokenKind::ColonEq
        {
            self.pos += 2;
            let value = if self.check_at(&TokenKind::Comma)
                || (parenthesized && self.check_at(&TokenKind::RParen))
            {
                None
            } else {
                let by_val = self.consume_keyword(Keyword::ByVal);
                let expr = self.parse_expr()?;
                let value = if by_val {
                    let span = expr.span;
                    Expr::new(ExprKind::Paren(Box::new(expr)), span)
                } else {
                    expr
                };
                Some(value)
            };
            let span = merge(token.span, self.prev_span());
            return Ok(Arg {
                name: Some(token.text.clone()),
                value,
                span,
            });
        }
        let by_val = self.consume_keyword(Keyword::ByVal);
        let value = self.parse_expr()?;
        let span = merge(start, value.span);
        let value = if by_val {
            Expr::new(ExprKind::Paren(Box::new(value)), span)
        } else {
            value
        };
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
                    self.pos += 1;
                    self.enter_depth(span)?;
                    let target = self.parse_postfix();
                    self.leave_depth();
                    let target = target?;
                    if !matches!(target.kind, ExprKind::Name { .. } | ExprKind::Member { .. }) {
                        return Err(ParseError::new(
                            ParseErrorKind::InvalidExpression,
                            "AddressOf requires a procedure name",
                            target.span,
                        ));
                    }
                    let target_span = target.span;
                    let combined = merge(span, target_span);
                    self.bump_node(combined)?;
                    return Ok(Expr::new(
                        ExprKind::Call {
                            callee: Box::new(Expr::new(
                                ExprKind::Name {
                                    name: token.text,
                                    suffix: None,
                                },
                                span,
                            )),
                            args: vec![Arg {
                                name: None,
                                value: Some(target),
                                span: target_span,
                            }],
                        },
                        combined,
                    ));
                }
                if token.text.eq_ignore_ascii_case("typeof") {
                    self.pos += 1;
                    self.enter_depth(span)?;
                    let operand = self.parse_postfix();
                    self.leave_depth();
                    let operand = operand?;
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
                while self.consume_kind(&TokenKind::Hash) {}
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
