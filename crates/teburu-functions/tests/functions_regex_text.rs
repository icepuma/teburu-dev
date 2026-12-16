#![cfg(feature = "family-all")]

//! M6-07 bounded regex engine and legacy byte/text function tests.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{EvalError, Limits, MockEnvironment};
use teburu_core::value::ExcelError;

fn text(fixture: &Fixture, formula: &str) -> String {
    fixture.eval_text("Sheet1", formula)
}

fn number(fixture: &Fixture, formula: &str) -> f64 {
    fixture.eval_number("Sheet1", formula)
}

fn boolean(fixture: &Fixture, formula: &str) -> bool {
    fixture.eval_bool("Sheet1", formula)
}

fn error(fixture: &Fixture, formula: &str) -> ExcelError {
    fixture.eval_error("Sheet1", formula)
}

#[test]
fn regextest_basic_matching() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(boolean(&fixture, "=REGEXTEST(\"abc123\",\"[a-z]+\\d+\")"));
    assert!(!boolean(&fixture, "=REGEXTEST(\"abc\",\"\\d+\")"));
    assert!(boolean(&fixture, "=_xlfn.REGEXTEST(\"ABC\",\"abc\",1)"));
    assert!(!boolean(&fixture, "=REGEXTEST(\"ABC\",\"abc\")"));
}

#[test]
fn regextest_case_sensitivity_modes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(!boolean(&fixture, "=REGEXTEST(\"Hello\",\"hello\",0)"));
    assert!(boolean(&fixture, "=REGEXTEST(\"Hello\",\"hello\",1)"));
    assert_eq!(
        error(&fixture, "=REGEXTEST(\"a\",\"a\",2)"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXTEST(\"a\",\"a\",-1)"),
        ExcelError::Value
    );
}

#[test]
fn regextest_anchors_classes_quantifiers() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(boolean(&fixture, "=REGEXTEST(\"hello\",\"^h.*o$\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"123\",\"^\\d{3}$\")"));
    assert!(!boolean(&fixture, "=REGEXTEST(\"12\",\"^\\d{3}$\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"color\",\"colou?r\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"aaa\",\"a{2,3}\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"foo\",\"^(?:foo|bar)$\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"X1\",\"[^a-z]\\d\")"));
}

#[test]
fn regextest_escapes_boundaries_and_backreferences() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(boolean(
        &fixture,
        "=REGEXTEST(\"word test\",\"\\bword\\b\")"
    ));
    assert!(!boolean(&fixture, "=REGEXTEST(\"sword\",\"\\bword\\b\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"abab\",\"(ab)\\1\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"a.b\",\"a\\.b\")"));
    assert!(!boolean(&fixture, "=REGEXTEST(\"axb\",\"a\\.b\")"));
    assert!(!boolean(&fixture, "=REGEXTEST(\"line\",\"\\w+\\s\\w+\",0)"));
    assert!(boolean(&fixture, "=REGEXTEST(\"a b\",\"\\w+\\s\\w+\")"));
}

#[test]
fn regextest_unicode_characters() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(boolean(&fixture, "=REGEXTEST(\"café\",\"caf.\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"日本語\",\"^.{3}$\")"));
    assert!(boolean(&fixture, "=REGEXTEST(\"AÉ\",\"aé\",1)"));
    assert!(boolean(&fixture, "=REGEXTEST(\"αβγ\",\"\\w+\")"));
}

#[test]
fn regextest_invalid_pattern_and_argument_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        error(&fixture, "=REGEXTEST(\"a\",\"(\")"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXTEST(\"a\",\"*\")"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXTEST(\"a\",\"[z-a]\")"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXTEST(\"a\",\"(?=a)\")"),
        ExcelError::Value
    );
    assert_eq!(error(&fixture, "=REGEXTEST(1/0,\"a\")"), ExcelError::Div0);
}

#[test]
fn regex_redos_pattern_hits_typed_step_limit() {
    let fixture = Fixture::new(&["Sheet1"]);
    let input = format!("{}{}", "a".repeat(40), "!");
    let formula = format!("=REGEXTEST(\"{input}\",\"(a+)+$\")");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", &formula, &mut env, &limits, &registry);
    assert!(matches!(
        result,
        Err(EvalError::ResourceLimitExceeded {
            resource: "regex_steps",
            ..
        })
    ));
}

#[test]
fn regex_pattern_and_input_length_limits_are_typed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let long_pattern = "a".repeat(4_097);
    let formula = format!("=REGEXTEST(\"a\",\"{long_pattern}\")");
    let result = fixture.eval_with("Sheet1", &formula, &mut env, &limits, &registry);
    assert!(matches!(
        result,
        Err(EvalError::ResourceLimitExceeded {
            resource: "regex_pattern_length",
            ..
        })
    ));
    let mut big = Fixture::new(&["Sheet1"]);
    big.set_text("Sheet1", "A1", &"a".repeat(32_768));
    let result = big.eval_with(
        "Sheet1",
        "=REGEXTEST(A1,\"a\")",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(
        result,
        Err(EvalError::ResourceLimitExceeded {
            resource: "regex_input_length",
            ..
        })
    ));
}

#[test]
fn regexextract_first_match_and_no_match() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text(&fixture, "=REGEXEXTRACT(\"abc 123 def\",\"\\d+\")"),
        "123"
    );
    assert_eq!(
        text(&fixture, "=REGEXEXTRACT(\"hello world\",\"(\\w+)\")"),
        "hello"
    );
    assert_eq!(
        error(&fixture, "=REGEXEXTRACT(\"abc\",\"\\d+\")"),
        ExcelError::Na
    );
}

#[test]
fn regexextract_all_matches_array() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval("Sheet1", "=REGEXEXTRACT(\"a1 b22 c333\",\"[a-z]\\d+\",1)");
    match result.value {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (3, 1));
            assert_eq!(
                array.values(),
                &[
                    Value::Text("a1".to_owned()),
                    Value::Text("b22".to_owned()),
                    Value::Text("c333".to_owned())
                ]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn regexextract_capture_groups_mode_two() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval(
        "Sheet1",
        "=REGEXEXTRACT(\"2024-06-15\",\"(\\d{4})-(\\d{2})-(\\d{2})\",2)",
    );
    match result.value {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (1, 3));
            assert_eq!(
                array.values(),
                &[
                    Value::Text("2024".to_owned()),
                    Value::Text("06".to_owned()),
                    Value::Text("15".to_owned())
                ]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(
        error(&fixture, "=REGEXEXTRACT(\"abc\",\"abc\",2)"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXEXTRACT(\"abc\",\"x\",2)"),
        ExcelError::Na
    );
    assert_eq!(
        error(&fixture, "=REGEXEXTRACT(\"abc\",\"a\",3)"),
        ExcelError::Value
    );
}

#[test]
fn regexextract_case_insensitive_mode() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text(&fixture, "=REGEXEXTRACT(\"Hello WORLD\",\"world\",0,1)"),
        "WORLD"
    );
    assert_eq!(
        error(&fixture, "=REGEXEXTRACT(\"Hello WORLD\",\"world\",0,0)"),
        ExcelError::Na
    );
    assert_eq!(
        error(&fixture, "=REGEXEXTRACT(\"Hello\",\"hello\",0,0)"),
        ExcelError::Na
    );
    assert_eq!(
        text(&fixture, "=REGEXEXTRACT(\"Hello\",\"hello\",0,1)"),
        "Hello"
    );
}

#[test]
fn regexreplace_all_and_nth_occurrence() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"a1b2c3\",\"\\d\",\"#\")"),
        "a#b#c#"
    );
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"a1b2c3\",\"\\d\",\"#\",2)"),
        "a1b#c3"
    );
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"a1b2c3\",\"\\d\",\"#\",0)"),
        "a#b#c#"
    );
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"a1\",\"\\d\",\"#\",9)"),
        "a1"
    );
}

#[test]
fn regexreplace_capture_references_and_literals() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text(
            &fixture,
            "=REGEXREPLACE(\"John Smith\",\"(\\w+) (\\w+)\",\"$2, $1\")"
        ),
        "Smith, John"
    );
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"abc\",\"(b)\",\"[${1}]$&$$\")"),
        "a[b]b$c"
    );
    assert_eq!(text(&fixture, "=REGEXREPLACE(\"aaa\",\"a\",\"\")"), "");
}

#[test]
fn regexreplace_case_sensitivity_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"ABC\",\"b\",\"x\",0,1)"),
        "AxC"
    );
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"ABC\",\"b\",\"x\",0,0)"),
        "ABC"
    );
    assert_eq!(
        error(&fixture, "=REGEXREPLACE(\"a\",\"a\",\"b\",-1)"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXREPLACE(\"a\",\"(\",\"b\")"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=REGEXREPLACE(\"a\",\"a\",\"b\",0,2)"),
        ExcelError::Value
    );
}

#[test]
fn regex_lazy_quantifiers_and_alternation() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=REGEXEXTRACT(\"<a><b>\",\"<.*?>\")"), "<a>");
    assert_eq!(
        text(&fixture, "=REGEXEXTRACT(\"<a><b>\",\"<.*>\")"),
        "<a><b>"
    );
    assert_eq!(
        text(&fixture, "=REGEXEXTRACT(\"cat dog\",\"dog|cat\")"),
        "cat"
    );
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"a1b2\",\"\\d+?\",\"X\")"),
        "aXbX"
    );
}

#[test]
fn regex_zero_length_and_multiple_matches_do_not_hang() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text(&fixture, "=REGEXREPLACE(\"ab\",\"x*\",\"-\")"),
        "-a-b-"
    );
    let result = fixture.eval("Sheet1", "=REGEXEXTRACT(\"ab\",\"x*\",1)");
    match result.value {
        Value::Array(array) => assert_eq!(array.rows(), 3),
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn lenb_ascii_and_wide_policy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(number(&fixture, "=LENB(\"Hello\")"), 5.0);
    assert_eq!(number(&fixture, "=LENB(\"日本\")"), 4.0);
    assert_eq!(number(&fixture, "=LENB(\"\")"), 0.0);
    assert_eq!(number(&fixture, "=LENB(\"A日B\")"), 4.0);
}

#[test]
fn leftb_and_rightb_whole_character_policy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=LEFTB(\"abcdef\",3)"), "abc");
    assert_eq!(text(&fixture, "=LEFTB(\"abcdef\")"), "a");
    assert_eq!(text(&fixture, "=LEFTB(\"日本語\",3)"), "日");
    assert_eq!(text(&fixture, "=LEFTB(\"日本語\",1)"), "");
    assert_eq!(text(&fixture, "=LEFTB(\"abc\",10)"), "abc");
    assert_eq!(text(&fixture, "=RIGHTB(\"abcdef\",3)"), "def");
    assert_eq!(text(&fixture, "=RIGHTB(\"日本語\",3)"), "語");
    assert_eq!(text(&fixture, "=RIGHTB(\"abc\",0)"), "");
    assert_eq!(error(&fixture, "=LEFTB(\"abc\",-1)"), ExcelError::Value);
}

#[test]
fn midb_ascii_wide_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=MIDB(\"abcdef\",2,3)"), "bcd");
    assert_eq!(text(&fixture, "=MIDB(\"日本語\",3,2)"), "本");
    assert_eq!(text(&fixture, "=MIDB(\"abc\",10,2)"), "");
    assert_eq!(text(&fixture, "=MIDB(\"abc\",1,0)"), "");
    assert_eq!(error(&fixture, "=MIDB(\"abc\",0,2)"), ExcelError::Value);
    assert_eq!(error(&fixture, "=MIDB(\"abc\",1,-1)"), ExcelError::Value);
}

#[test]
fn replaceb_ascii_wide_and_zero_length() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=REPLACEB(\"abcdef\",2,3,\"X\")"), "aXef");
    assert_eq!(text(&fixture, "=REPLACEB(\"abcdef\",2,0,\"X\")"), "aXbcdef");
    assert_eq!(text(&fixture, "=REPLACEB(\"日本語\",1,2,\"X\")"), "X本語");
    assert_eq!(
        error(&fixture, "=REPLACEB(\"abc\",0,1,\"X\")"),
        ExcelError::Value
    );
}

#[test]
fn findb_searchb_start_and_missing() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(number(&fixture, "=FINDB(\"b\",\"abc\")"), 2.0);
    assert_eq!(number(&fixture, "=FINDB(\"b\",\"日b\")"), 3.0);
    assert_eq!(number(&fixture, "=FINDB(\"a\",\"banana\",2)"), 2.0);
    assert_eq!(number(&fixture, "=FINDB(\"a\",\"banana\",3)"), 4.0);
    assert_eq!(number(&fixture, "=SEARCHB(\"B\",\"abc\")"), 2.0);
    assert_eq!(number(&fixture, "=SEARCHB(\"a?c\",\"xABC\")"), 2.0);
    assert_eq!(error(&fixture, "=FINDB(\"z\",\"abc\")"), ExcelError::Value);
    assert_eq!(
        error(&fixture, "=FINDB(\"a\",\"abc\",0)"),
        ExcelError::Value
    );
    assert_eq!(
        error(&fixture, "=SEARCHB(\"z\",\"abc\")"),
        ExcelError::Value
    );
}

#[test]
fn byte_functions_array_and_error_cases() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval("Sheet1", "=LEFTB({\"ab\",\"cd\"},1)");
    match result.value {
        Value::Array(array) => assert_eq!(
            array.values(),
            &[Value::Text("a".to_owned()), Value::Text("c".to_owned())]
        ),
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(error(&fixture, "=LENB(1/0)"), ExcelError::Div0);
    assert_eq!(error(&fixture, "=FINDB(\"a\",1/0)"), ExcelError::Div0);
}

#[test]
fn asc_converts_fullwidth_ascii_and_space() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=ASC(\"ＡＢＣ１２３\")"), "ABC123");
    assert_eq!(text(&fixture, "=ASC(\"　\")"), " ");
    assert_eq!(text(&fixture, "=ASC(\"abc日\")"), "abc日");
    assert_eq!(text(&fixture, "=ASC(\"！＠＃\")"), "!@#");
}

#[test]
fn dbcs_and_jis_convert_halfwidth_to_fullwidth() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=DBCS(\"ABC 123\")"), "ＡＢＣ　１２３");
    assert_eq!(text(&fixture, "=JIS(\"!~\")"), "！～");
    assert_eq!(
        text(&fixture, "=ASC(DBCS(\"Hello World!\"))"),
        "Hello World!"
    );
    assert_eq!(text(&fixture, "=DBCS(\"日本\")"), "日本");
}

#[test]
fn asc_dbcs_jis_arrays_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval("Sheet1", "=DBCS({\"a\",\"b\"})");
    match result.value {
        Value::Array(array) => assert_eq!(
            array.values(),
            &[Value::Text("ａ".to_owned()), Value::Text("ｂ".to_owned())]
        ),
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(error(&fixture, "=ASC(1/0)"), ExcelError::Div0);
}

#[test]
fn regex_and_text_functions_are_deterministic_repeatable() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=REGEXREPLACE(\"a1b2\",\"\\d\",\"X\")",
        "=REGEXEXTRACT(\"foo123\",\"\\d+\")",
        "=LEFTB(\"日本語\",4)",
        "=ASC(\"ＡＢＣ\")",
    ] {
        let first = fixture.eval("Sheet1", formula).value;
        let second = fixture.eval("Sheet1", formula).value;
        assert_eq!(first, second);
    }
}

#[test]
fn japanese_width_and_voice_marks() {
    let f = Fixture::new(&["Sheet1"]);
    for (full, half) in [
        ("エクセル", "ｴｸｾﾙ"),
        ("。「」、・ヲァィゥェォャュョッー", "｡｢｣､･ｦｧｨｩｪｫｬｭｮｯｰ"),
        (
            "アイウエオカキクケコサシスセソタチツテトナニヌネノ",
            "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉ",
        ),
        (
            "ハヒフヘホマミムメモヤユヨラリルレロワン゛゜",
            "ﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝﾞﾟ",
        ),
        (
            "ガギグゲゴザジズゼゾダヂヅデドバビブベボ",
            "ｶﾞｷﾞｸﾞｹﾞｺﾞｻﾞｼﾞｽﾞｾﾞｿﾞﾀﾞﾁﾞﾂﾞﾃﾞﾄﾞﾊﾞﾋﾞﾌﾞﾍﾞﾎﾞ",
        ),
        ("パピプペポヴあ漢🙂", "ﾊﾟﾋﾟﾌﾟﾍﾟﾎﾟｳﾞあ漢🙂"),
    ] {
        assert_eq!(text(&f, &format!(r#"=ASC("{full}")"#)), half);
        for name in ["DBCS", "JIS"] {
            assert_eq!(text(&f, &format!(r#"={name}("{half}")"#)), full);
        }
    }
    assert_eq!(text(&f, r#"=DBCS("ｱﾞｶﾟ")"#), "ア゛カ゜");
    assert_eq!(text(&f, r#"=ASC("ガパ")"#), "ｶﾞﾊﾟ");
}
