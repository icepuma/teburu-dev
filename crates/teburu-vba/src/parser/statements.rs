use super::{
    ExitKind, Expr, ExprKind, FileAccess, FileMode, FileStmt, JumpTarget, Keyword, Literal,
    ModuleOptions, OnErrorAction, ParseError, ParseErrorKind, Parser, ReDimDecl, ResumeKind, Span,
    Stmt, StmtKind, TokenKind, merge, split_identifier_suffix,
};

impl Parser {
    pub(super) fn parse_statement(&mut self) -> Result<Stmt, ParseError> {
        let start = self.current_span();
        self.bump_node(start)?;
        self.enter_depth(start)?;
        let operators = std::mem::take(&mut self.operators);
        let result = self.parse_statement_inner();
        self.operators = operators;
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
                            if !matches!(self.peek_at(1).map(|t| &t.kind),Some(TokenKind::Number(n)) if n.raw == "1")
                            {
                                return Err(ParseError::new(
                                    ParseErrorKind::InvalidStatement,
                                    "Only -1 can reset an active error",
                                    token.span,
                                ));
                            }
                            self.pos += 2;
                            OnErrorAction::GoToMinusOne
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
                if !self.at_statement_end() {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidStatement,
                        "unexpected tokens after On Error",
                        self.current_span(),
                    ));
                }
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
        const FILE_OPS: [&str; 18] = [
            "open", "close", "print", "write", "input", "line", "kill", "mkdir", "rmdir", "chdir",
            "chdrive", "filecopy", "name", "seek", "lock", "unlock", "get", "put",
        ];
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
                let number = self.parse_file_number()?;
                let (start, end) = if !self.consume_kind(&TokenKind::Comma) {
                    (None, None)
                } else if self.consume_keyword(Keyword::To) {
                    (None, Some(self.parse_expr()?))
                } else {
                    let start = self.parse_expr()?;
                    let end = self
                        .consume_keyword(Keyword::To)
                        .then(|| self.parse_expr())
                        .transpose()?;
                    (Some(start), end)
                };
                FileStmt::Lock {
                    number,
                    start,
                    end,
                    unlock: lower == "unlock",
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
}
