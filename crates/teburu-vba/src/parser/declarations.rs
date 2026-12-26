use super::{
    ArrayBound, AttributeDecl, ConstDecl, ConstSpec, EnumDecl, EnumMember, EventDecl, ExternalDecl,
    Keyword, ModuleDecl, ModuleOptions, OptionCompare, Parameter, ParseError, ParseErrorKind,
    Parser, PassMode, Procedure, ProcedureKind, Span, Token, TokenKind, TypeRef, UdtDecl, UdtField,
    VarDecl, VariableSpec, Visibility, keyword_is_contextual_name, merge, procedure_end_keyword,
    procedure_end_word, split_identifier_suffix,
};

impl Parser {
    pub(super) fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub(super) fn parse_identifier_token(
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

    pub(super) fn parse_plain_identifier(
        &mut self,
        context: &str,
    ) -> Result<(String, Span), ParseError> {
        let token = self.peek().cloned();
        let Some(token) = token else {
            return Err(ParseError::new(
                ParseErrorKind::UnexpectedEnd,
                format!("expected identifier for {context}"),
                self.eof_span,
            ));
        };
        match token.kind {
            TokenKind::Identifier | TokenKind::Keyword(_) => {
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

    pub(super) fn parse_type_word(&mut self) -> Result<String, ParseError> {
        let (mut name, _) = self.parse_plain_identifier("type name")?;
        while self.consume_kind(&TokenKind::Dot) {
            let (segment, _) = self.parse_plain_identifier("type name")?;
            name.push('.');
            name.push_str(&segment);
        }
        Ok(name)
    }

    pub(super) fn parse_attribute(&mut self) -> Result<AttributeDecl, ParseError> {
        let start = self.expect_keyword(Keyword::Attribute, "Attribute")?.span;
        let (mut name, _) = self.parse_plain_identifier("attribute name")?;
        while self.consume_kind(&TokenKind::Dot) {
            let (segment, _) = self.parse_plain_identifier("attribute name")?;
            name.push('.');
            name.push_str(&segment);
        }
        self.expect_kind(&TokenKind::Eq, "'='")?;
        let value = if let Some(token) = self.peek() {
            if let TokenKind::StringLiteral(text) = &token.kind {
                let text = text.clone();
                self.pos += 1;
                text
            } else {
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
        } else {
            String::new()
        };
        let span = merge(start, self.prev_span());
        Ok(AttributeDecl { name, value, span })
    }

    pub(super) fn parse_option(&mut self, options: &mut ModuleOptions) -> Result<(), ParseError> {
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

    pub(super) fn parse_module_decl(&mut self) -> Result<ModuleDecl, ParseError> {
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
            TokenKind::Keyword(Keyword::Dim | Keyword::Const | Keyword::Type | Keyword::Enum) => {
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
                    is_with_events |= self.consume_keyword(Keyword::WithEvents);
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
        if is_with_events
            && decls.iter().any(|d| {
                d.is_array
                    || d.type_name
                        .as_ref()
                        .is_some_and(|ty| ty.is_new || ty.is_array)
            })
        {
            return Err(ParseError::new(
                ParseErrorKind::InvalidDeclaration,
                "WithEvents cannot be combined with arrays or As New",
                span,
            ));
        }
        Ok(VarDecl {
            visibility,
            is_with_events,
            is_static,
            decls,
            span,
        })
    }

    pub(super) fn parse_variable_specs(&mut self) -> Result<Vec<VariableSpec>, ParseError> {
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
            self.default_type(&name, suffix, start)
        };
        let span = merge(start, self.prev_span());
        if let Some(ty) = &type_name
            && ty.is_new
            && (is_array
                || ty.is_array
                || !matches!(
                    crate::value::VbaType::from_name(&ty.name, ty.suffix),
                    Some(crate::value::VbaType::UserDefined(_))
                ))
        {
            return Err(ParseError::new(
                ParseErrorKind::InvalidDeclaration,
                "As New requires a single concrete object type",
                span,
            ));
        }
        Ok(VariableSpec {
            name,
            suffix,
            is_array,
            bounds,
            type_name,
            span,
        })
    }

    pub(super) fn parse_array_bound(&mut self) -> Result<ArrayBound, ParseError> {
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
        let (mut name, suffix, _) = self.parse_identifier_token("type name")?;
        if suffix.is_none() {
            while self.consume_kind(&TokenKind::Dot) {
                let (segment, _) = self.parse_plain_identifier("type name")?;
                name.push('.');
                name.push_str(&segment);
            }
        }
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

    pub(super) fn parse_const_decl(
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
            if param_array {
                None
            } else {
                self.default_type(&name, suffix, name_span)
            }
        };
        let default = if self.consume_kind(&TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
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
            if matches!(kind, ProcedureKind::Function | ProcedureKind::PropertyGet) {
                self.default_type(&name, suffix, start)
            } else {
                None
            }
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
            if body.is_empty() && self.peek_keyword(Keyword::Attribute) {
                let _ = self.parse_attribute()?;
                continue;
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
}
