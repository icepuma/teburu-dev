//! Evaluate conditional compilation directives within parser limits.

use super::{
    BTreeMap, BinaryOp, Keyword, LexErrorKind, Lexer, LexerLimits, OptionCompare, ParseError,
    ParseErrorKind, ParserLimits, Span, TokenKind, UnaryOp, Value,
};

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

pub(super) fn preprocess_conditional_compilation(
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
