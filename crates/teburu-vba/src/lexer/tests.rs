use super::*;

#[test]
fn keywords_are_case_insensitive_and_preserve_text() {
    let tokens = lex_checked("If Then ELSE End If").expect("lexes");
    assert!(tokens[0].is_keyword(Keyword::If));
    assert_eq!(tokens[0].text, "If");
    assert!(tokens[1].is_keyword(Keyword::Then));
    assert!(tokens[2].is_keyword(Keyword::Else));
    assert_eq!(tokens[2].text, "ELSE");
    assert!(tokens[3].is_keyword(Keyword::End));
    assert!(tokens[4].is_keyword(Keyword::If));
}

#[test]
fn strings_numbers_and_suffixes() {
    let tokens = lex_checked("x = \"a \"\"quoted\"\" value\" + &HFF& + &O77").expect("lexes");
    assert!(
        matches!(&tokens[2].kind, TokenKind::StringLiteral(value) if value == "a \"quoted\" value")
    );
    let numbers: Vec<&NumberLiteral> = tokens
        .iter()
        .filter_map(|token| match &token.kind {
            TokenKind::Number(number) => Some(number),
            _ => None,
        })
        .collect();
    assert_eq!(numbers.len(), 2);
    assert_eq!(numbers[0].base, NumberBase::Hex);
    assert_eq!(numbers[0].suffix, Some('&'));
    assert_eq!(numbers[0].value, Some(255.0));
    assert_eq!(numbers[1].base, NumberBase::Octal);
    assert_eq!(numbers[1].value, Some(63.0));
    let decimal = lex_checked("1.5e2 + 42% + 3.5#").expect("lexes");
    let numbers: Vec<&NumberLiteral> = decimal
        .iter()
        .filter_map(|token| match &token.kind {
            TokenKind::Number(number) => Some(number),
            _ => None,
        })
        .collect();
    assert!(numbers[0].is_float);
    assert_eq!(numbers[0].value, Some(150.0));
    assert_eq!(numbers[1].suffix, Some('%'));
    assert_eq!(numbers[2].suffix, Some('#'));
}

#[test]
fn date_literals_and_hash_operator() {
    let tokens = lex_checked("#1/2/2020 3:45 PM#").expect("lexes");
    assert_eq!(
        tokens[0].kind,
        TokenKind::DateLiteral("1/2/2020 3:45 PM".to_string())
    );
    let errors = lex("#1/2/2020");
    assert_eq!(errors.errors[0].kind, LexErrorKind::UnterminatedDateLiteral);
    let errors = lex("##");
    assert_eq!(errors.errors[0].kind, LexErrorKind::EmptyDateLiteral);
}

#[test]
fn comments_and_rem() {
    let tokens = lex_checked("x = 1 ' comment\nRem full line\n10 Rem numbered\n").expect("lexes");
    assert!(
        tokens
            .iter()
            .any(|token| token.kind == TokenKind::Comment && token.text == "' comment")
    );
    assert!(
        tokens
            .iter()
            .any(|token| token.kind == TokenKind::Comment && token.text.starts_with("Rem full"))
    );
    assert!(
        tokens
            .iter()
            .any(|token| matches!(token.kind, TokenKind::LineNumber(10)))
    );
    let not_comment = lex_checked("x = Rem").expect("lexes");
    assert!(
        not_comment
            .iter()
            .any(|token| token.is_keyword(Keyword::Rem))
    );
}

#[test]
fn line_continuations_join_logical_lines() {
    let tokens = lex_checked("Public Sub Foo( _\n ByVal x As Long)\nEnd Sub").expect("lexes");
    let continuation = tokens
        .iter()
        .find(|token| token.kind == TokenKind::LineContinuation)
        .expect("continuation token");
    assert!(continuation.text.contains('_'));
    assert!(continuation.span.start_line == 1);
    assert!(
        tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Newline)
            .count()
            == 1
    );
}

#[test]
fn labels_line_numbers_and_colons() {
    let tokens = lex_checked("Done:\n20 x = 1: GoTo Done").expect("lexes");
    assert!(
        tokens
            .iter()
            .any(|token| token.kind == TokenKind::Label("Done".to_string()))
    );
    assert!(
        tokens
            .iter()
            .any(|token| matches!(token.kind, TokenKind::LineNumber(20)))
    );
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Colon));
}

#[test]
fn operators_and_spans() {
    let tokens = lex_checked("a := b <> c <= d >= e \\ f ^ g & h").expect("lexes");
    assert!(tokens.iter().any(|token| token.kind == TokenKind::ColonEq));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Ne));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Le));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Ge));
    assert!(
        tokens
            .iter()
            .any(|token| token.kind == TokenKind::Backslash)
    );
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Caret));
    for window in tokens.windows(2) {
        assert!(window[0].span.end <= window[1].span.start);
    }
    let first = &tokens[0];
    assert_eq!((first.span.start, first.span.end), (0, 1));
    assert_eq!((first.span.start_line, first.span.start_column), (1, 1));
}

#[test]
fn unicode_identifiers_and_strings() {
    let tokens = lex_checked("変数 = \"日本語\"").expect("lexes");
    assert_eq!(tokens[0].kind, TokenKind::Identifier);
    assert_eq!(tokens[0].text, "変数");
    assert_eq!(
        tokens[2].kind,
        TokenKind::StringLiteral("日本語".to_string())
    );
}

#[test]
fn preprocessor_directives_are_not_date_literals() {
    let tokens = lex_checked("#If VBA7 Then\n#Else\n#End If").expect("lexes");
    assert!(
        tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Hash)
            .count()
            == 3
    );
}

#[test]
fn errors_are_typed_and_recoverable() {
    let output = lex("\"unterminated\n&H\n@ $");
    assert!(
        output
            .errors
            .iter()
            .any(|e| e.kind == LexErrorKind::UnterminatedString)
    );
    assert!(
        output
            .errors
            .iter()
            .any(|e| e.kind == LexErrorKind::InvalidNumber)
    );
    assert!(
        output
            .errors
            .iter()
            .any(|e| e.kind == LexErrorKind::UnexpectedCharacter)
    );
    let error = lex_checked("\"unterminated").expect_err("error");
    assert_eq!(error.code(), "vba.lex.unterminated_string");
    assert!(error.to_string().contains("1:1"));
}

#[test]
fn limits_are_enforced() {
    let limits = LexerLimits {
        max_source_bytes: 4,
        ..LexerLimits::default()
    };
    let output = Lexer::with_limits("abcdef", limits).tokenize();
    assert_eq!(output.errors[0].kind, LexErrorKind::SourceTooLong);
    assert!(output.tokens.is_empty());

    let limits = LexerLimits {
        max_tokens: 2,
        ..LexerLimits::default()
    };
    let output = Lexer::with_limits("a b c d", limits).tokenize();
    assert_eq!(output.errors[0].kind, LexErrorKind::TooManyTokens);
    assert_eq!(output.tokens.len(), 2);
}

#[test]
fn deterministic_fuzz_never_panics_and_spans_are_bounded() {
    let alphabet: Vec<char> = "abcXYZ0123_ \t\r\n'\"#&%$@()[]{}<>:=,.;!+\\^/ ?日本語"
        .chars()
        .collect();
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    for iteration in 0..300 {
        let length = (iteration * 37) % 180;
        let mut source = String::new();
        for _ in 0..length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            source.push(alphabet[(state as usize) % alphabet.len()]);
        }
        let output = Lexer::new(&source).tokenize();
        for token in &output.tokens {
            assert!(token.span.start <= token.span.end);
            assert!(token.span.end <= source.len());
            assert!(source.is_char_boundary(token.span.start));
            assert!(source.is_char_boundary(token.span.end));
        }
        for error in &output.errors {
            assert!(error.span.start <= error.span.end);
            assert!(error.span.end <= source.len());
        }
    }
}
