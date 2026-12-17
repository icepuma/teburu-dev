use super::{
    Arg, BinaryOp, Expr, ExprKind, Keyword, Literal, ParseError, ParseErrorKind, Parser, Span,
    TokenKind, UnaryOp, keyword_is_contextual_name, merge, split_identifier_suffix,
};

impl Parser {
    pub(super) fn parse_imp(&mut self) -> Result<Expr, ParseError> {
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

    pub(super) fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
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
