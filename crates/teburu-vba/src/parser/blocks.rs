use super::{
    BlockEnd, CaseClause, CasePattern, ComparisonOp, DoLoopStmt, Expr, ExprKind, FileStmt,
    ForEachStmt, ForStmt, IfBranch, IfStmt, JumpTarget, Keyword, LoopConditionKind, ParseError,
    ParseErrorKind, Parser, PrintItem, PrintSeparator, SelectCaseStmt, Span, Stmt, StmtKind,
    TokenKind, WhileStmt, WithStmt, merge, split_identifier_suffix,
};

impl Parser {
    pub(super) fn parse_print_statement(&mut self) -> Result<FileStmt, ParseError> {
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

    pub(super) fn parse_file_number(&mut self) -> Result<Expr, ParseError> {
        self.consume_kind(&TokenKind::Hash);
        self.parse_expr()
    }

    pub(super) fn at_statement_end(&self) -> bool {
        self.at_eof()
            || self.check_at(&TokenKind::Newline)
            || self.check_at(&TokenKind::Colon)
            || self.peek_keyword(Keyword::Else)
    }

    pub(super) fn consume_ident(&mut self, text: &str) -> bool {
        if let Some(token) = self.peek().cloned()
            && token.kind == TokenKind::Identifier
            && token.text.eq_ignore_ascii_case(text)
        {
            self.pos += 1;
            return true;
        }
        false
    }

    pub(super) fn parse_jump_target(&mut self) -> Result<JumpTarget, ParseError> {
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

    pub(super) fn parse_assignment(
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

    pub(super) fn parse_if(&mut self) -> Result<Stmt, ParseError> {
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

    pub(super) fn parse_select_case(&mut self) -> Result<Stmt, ParseError> {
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

    pub(super) fn parse_for(&mut self) -> Result<Stmt, ParseError> {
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

    pub(super) fn parse_do(&mut self) -> Result<Stmt, ParseError> {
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

    pub(super) fn parse_while(&mut self) -> Result<Stmt, ParseError> {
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

    pub(super) fn parse_with(&mut self) -> Result<Stmt, ParseError> {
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

    pub(super) fn parse_assign_or_call(&mut self) -> Result<Stmt, ParseError> {
        let start = self.current_span();
        let (target, last_call_lparen) = self.parse_postfix_with_call_pos()?;
        if self.consume_kind(&TokenKind::Eq) {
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
        if self.at_statement_end() {
            let span = target.span;
            return Ok(Stmt {
                kind: StmtKind::Call(target),
                span,
            });
        }
        // Parenthesis-free call statement whose first argument starts with `(`
        // (for example `Swap (x), y` or `MsgBox (a + b) & "!"`).
        let callee = match (last_call_lparen, target.kind) {
            (Some(lparen_pos), ExprKind::Call { callee, .. })
                if matches!(
                    callee.kind,
                    ExprKind::Name { .. } | ExprKind::Member { .. } | ExprKind::WithMember { .. }
                ) =>
            {
                self.pos = lparen_pos;
                *callee
            }
            (
                _,
                kind @ (ExprKind::Name { .. }
                | ExprKind::Member { .. }
                | ExprKind::WithMember { .. }),
            ) => Expr::new(kind, target.span),
            _ => {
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
        };
        let args = self.parse_call_arguments(false)?;
        let span = merge(callee.span, self.prev_span());
        Ok(Stmt {
            kind: StmtKind::Call(Expr::new(
                ExprKind::Call {
                    callee: Box::new(callee),
                    args,
                },
                span,
            )),
            span,
        })
    }

    pub(super) fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        let span = self.current_span();
        self.bump_node(span)?;
        self.enter_depth(span)?;
        let operators = self.operators;
        let result = self.parse_binary(0);
        self.operators = operators;
        self.leave_depth();
        result
    }
}
