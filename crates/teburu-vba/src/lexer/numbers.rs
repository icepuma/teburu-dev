use super::{
    Keyword, LexError, LexErrorKind, LexOutput, LexerLimits, NumberBase, NumberLiteral, Scanner,
    Token, TokenKind, is_ident_continue, is_number_suffix,
};

pub(super) fn scan_line_number(
    scanner: &mut Scanner<'_>,
    output: &mut LexOutput,
    start: usize,
    start_line: u32,
    start_column: u32,
) -> bool {
    let rest = scanner.remaining();
    let digit_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len == 0 {
        return false;
    }
    let after = rest[digit_len..].chars().next();
    let is_line_number = match after {
        None => true,
        Some(ch) => ch.is_whitespace() || ch == '\'' || ch == ':',
    };
    if !is_line_number {
        return false;
    }
    for _ in 0..digit_len {
        scanner.advance_char();
    }
    let span = scanner.span_from(start, start_line, start_column);
    let raw = &scanner.source[start..scanner.position];
    let value = raw.parse::<u64>().unwrap_or(u64::MAX);
    scanner.at_line_start = false;
    output.tokens.push(Token {
        kind: TokenKind::LineNumber(value),
        text: raw.to_string(),
        span,
    });
    true
}

pub(super) fn scan_number(
    scanner: &mut Scanner<'_>,
    start: usize,
    start_line: u32,
    start_column: u32,
    output: &mut LexOutput,
    limits: &LexerLimits,
) {
    let mut is_float = false;
    let mut invalid = false;

    if scanner.peek() == Some('.') {
        is_float = true;
        scanner.advance_char();
        while scanner.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            scanner.advance_char();
        }
    } else {
        while scanner.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            scanner.advance_char();
        }
        if scanner.peek() == Some('.') {
            is_float = true;
            scanner.advance_char();
            while scanner.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                scanner.advance_char();
            }
        }
    }
    if scanner.peek().is_some_and(|ch| matches!(ch, 'e' | 'E')) {
        scanner.advance_char();
        if scanner.peek().is_some_and(|ch| matches!(ch, '+' | '-')) {
            scanner.advance_char();
        }
        let digits_start = scanner.position;
        while scanner.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            scanner.advance_char();
        }
        if scanner.position == digits_start {
            invalid = true;
        }
        is_float = true;
    }
    let mut suffix = None;
    if let Some(ch) = scanner.peek()
        && is_number_suffix(ch)
    {
        suffix = Some(ch);
        scanner.advance_char();
    }

    let raw = scanner.source[start..scanner.position].to_string();
    let span = scanner.span_from(start, start_line, start_column);
    if raw.len() > limits.max_literal_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::LiteralTooLong,
            "numeric literal exceeds length limit",
            span,
        ));
    }
    if invalid {
        output.errors.push(LexError::new(
            LexErrorKind::InvalidNumber,
            "numeric exponent has no digits",
            span,
        ));
    }
    let numeric_text = match suffix {
        Some(_) => &raw[..raw.len() - 1],
        None => raw.as_str(),
    };
    let value = numeric_text
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite());
    output.tokens.push(Token {
        kind: TokenKind::Number(NumberLiteral {
            raw: raw.clone(),
            base: NumberBase::Decimal,
            suffix,
            is_float,
            value,
        }),
        text: raw,
        span,
    });
}

pub(super) fn scan_prefixed_number(
    scanner: &mut Scanner<'_>,
    start: usize,
    start_line: u32,
    start_column: u32,
    output: &mut LexOutput,
    limits: &LexerLimits,
) {
    scanner.advance_char();
    let prefix = scanner.advance_char().unwrap_or('H');
    let (base, radix) = if matches!(prefix, 'h' | 'H') {
        (NumberBase::Hex, 16u32)
    } else {
        (NumberBase::Octal, 8u32)
    };
    let digits_start = scanner.position;
    while let Some(ch) = scanner.peek() {
        if ch.is_ascii_alphanumeric() && !is_number_suffix(ch) {
            scanner.advance_char();
        } else {
            break;
        }
    }
    let digits_end = scanner.position;
    let mut suffix = None;
    if let Some(ch) = scanner.peek()
        && is_number_suffix(ch)
    {
        suffix = Some(ch);
        scanner.advance_char();
    }
    let raw = scanner.source[start..scanner.position].to_string();
    let digits = &scanner.source[digits_start..digits_end];
    let valid = !digits.is_empty()
        && digits.chars().all(|ch| {
            if radix == 16 {
                ch.is_ascii_hexdigit()
            } else {
                matches!(ch, '0'..='7')
            }
        });
    let span = scanner.span_from(start, start_line, start_column);
    if !valid {
        output.errors.push(LexError::new(
            LexErrorKind::InvalidNumber,
            if radix == 16 {
                "hexadecimal literal requires at least one hex digit"
            } else {
                "octal literal requires at least one octal digit"
            },
            span,
        ));
    }
    if raw.len() > limits.max_literal_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::LiteralTooLong,
            "numeric literal exceeds length limit",
            span,
        ));
    }
    let value = if valid {
        u64::from_str_radix(digits, radix)
            .ok()
            .map(|value| value as f64)
            .filter(|value| value.is_finite())
    } else {
        None
    };
    output.tokens.push(Token {
        kind: TokenKind::Number(NumberLiteral {
            raw: raw.clone(),
            base,
            suffix,
            is_float: false,
            value,
        }),
        text: raw,
        span,
    });
}

pub(super) fn scan_identifier(
    scanner: &mut Scanner<'_>,
    start: usize,
    start_line: u32,
    start_column: u32,
    output: &mut LexOutput,
    limits: &LexerLimits,
) {
    while scanner.peek().is_some_and(is_ident_continue) {
        scanner.advance_char();
    }
    let ident_end = scanner.position;
    let mut has_suffix = false;
    if let Some(ch) = scanner.peek()
        && is_number_suffix(ch)
    {
        let next_is_ident = {
            let mut chars = scanner.remaining().chars();
            chars.next();
            chars.next().is_some_and(is_ident_continue)
        };
        if !next_is_ident {
            has_suffix = true;
            scanner.advance_char();
        }
    }
    let raw = scanner.source[start..scanner.position].to_string();
    let ident = &scanner.source[start..ident_end];
    let span = scanner.span_from(start, start_line, start_column);
    if raw.len() > limits.max_identifier_bytes {
        output.errors.push(LexError::new(
            LexErrorKind::IdentifierTooLong,
            "identifier exceeds length limit",
            span,
        ));
    }

    if !has_suffix && scanner.at_statement_start && ident.eq_ignore_ascii_case("rem") {
        while let Some(ch) = scanner.peek() {
            if ch == '\r' || ch == '\n' {
                break;
            }
            scanner.advance_char();
        }
        let span = scanner.span_from(start, start_line, start_column);
        scanner.at_line_start = false;
        output.tokens.push(Token {
            kind: TokenKind::Comment,
            text: scanner.source[start..scanner.position].to_string(),
            span,
        });
        return;
    }

    if !has_suffix && scanner.at_statement_start && keyword_or_none(ident).is_none() {
        let lookahead = scanner.remaining().trim_start_matches([' ', '\t']);
        if lookahead.starts_with(':') && !lookahead.starts_with(":=") {
            scanner.at_line_start = false;
            output.tokens.push(Token {
                kind: TokenKind::Label(ident.to_string()),
                text: raw,
                span,
            });
            return;
        }
    }

    let kind = if has_suffix {
        TokenKind::Identifier
    } else if let Some(keyword) = keyword_or_none(ident) {
        TokenKind::Keyword(keyword)
    } else {
        TokenKind::Identifier
    };
    scanner.at_line_start = false;
    scanner.at_statement_start = false;
    output.tokens.push(Token {
        kind,
        text: raw,
        span,
    });
}

fn keyword_or_none(ident: &str) -> Option<Keyword> {
    Keyword::from_ident(ident)
}
