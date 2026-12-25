#![cfg(feature = "family-all")]

//! Completion-wave text tests: BAHTTEXT, PHONETIC, FORMATNUMBER, and the
//! capability-gated Microsoft 365 AI functions DETECTLANGUAGE/TRANSLATE.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{DIAG_CAPABILITY_UNAVAILABLE, Evaluation, Limits, Locale, MockEnvironment};
use teburu_core::value::ExcelError;

fn evaluate(fixture: &Fixture, formula: &str, env: &mut MockEnvironment) -> Evaluation {
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    fixture
        .eval_with("Sheet1", formula, env, &limits, &registry)
        .expect("evaluation succeeds")
}

fn value(formula: &str, env: &mut MockEnvironment) -> Value {
    let fixture = Fixture::new(&["Sheet1"]);
    evaluate(&fixture, formula, env).value
}

fn text(formula: &str, env: &mut MockEnvironment) -> String {
    match value(formula, env) {
        Value::Text(text) => text,
        other => panic!("expected text for {formula}, got {other:?}"),
    }
}

fn number(formula: &str, env: &mut MockEnvironment) -> f64 {
    match value(formula, env) {
        Value::Number(number) => number,
        other => panic!("expected number for {formula}, got {other:?}"),
    }
}

fn error(formula: &str, env: &mut MockEnvironment) -> ExcelError {
    match value(formula, env) {
        Value::Error(error) => error,
        other => panic!("expected error for {formula}, got {other:?}"),
    }
}

fn assert_capability_diag(evaluation: &Evaluation) {
    assert!(
        evaluation
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DIAG_CAPABILITY_UNAVAILABLE),
        "missing capability diagnostic: {:?}",
        evaluation.diagnostics
    );
}

// ---------------------------------------------------------------------------
// BAHTTEXT
// ---------------------------------------------------------------------------

#[test]
fn bahttext_documented_example_and_zero() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(1234)"),
        "หนึ่งพันสองร้อยสามสิบสี่บาทถ้วน"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=BAHTTEXT(0)"), "ศูนย์บาทถ้วน");
    assert_eq!(fixture.eval_text("Sheet1", "=BAHTTEXT(1)"), "หนึ่งบาทถ้วน");
}

#[test]
fn bahttext_teens_twenties_and_hundreds() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (value, expected) in [
        (11, "สิบเอ็ดบาทถ้วน"),
        (20, "ยี่สิบบาทถ้วน"),
        (21, "ยี่สิบเอ็ดบาทถ้วน"),
        (100, "หนึ่งร้อยบาทถ้วน"),
        (101, "หนึ่งร้อยเอ็ดบาทถ้วน"),
        (111, "หนึ่งร้อยสิบเอ็ดบาทถ้วน"),
    ] {
        assert_eq!(
            fixture.eval_text("Sheet1", &format!("=BAHTTEXT({value})")),
            expected,
            "{value}"
        );
    }
}

#[test]
fn bahttext_satang_and_rounding() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(1234.56)"),
        "หนึ่งพันสองร้อยสามสิบสี่บาทห้าสิบหกสตางค์"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(0.25)"),
        "ศูนย์บาทยี่สิบห้าสตางค์"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(0.256)"),
        "ศูนย์บาทยี่สิบหกสตางค์"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(1.005)"),
        "หนึ่งบาทหนึ่งสตางค์"
    );
}

#[test]
fn bahttext_millions_and_negative() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(1000000)"),
        "หนึ่งล้านบาทถ้วน"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(1000001)"),
        "หนึ่งล้านเอ็ดบาทถ้วน"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=BAHTTEXT(1234567.89)"),
        "หนึ่งล้านสองแสนสามหมื่นสี่พันห้าร้อยหกสิบเจ็ดบาทแปดสิบเก้าสตางค์"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=BAHTTEXT(-1)"), "ลบหนึ่งบาทถ้วน");
}

#[test]
fn bahttext_lifts_arrays_and_uses_locale_parsing() {
    let fixture = Fixture::new(&["Sheet1"]);
    match fixture.eval("Sheet1", "=BAHTTEXT({1,11})").value {
        Value::Array(array) => {
            assert_eq!(
                array.values(),
                &[
                    Value::Text("หนึ่งบาทถ้วน".to_owned()),
                    Value::Text("สิบเอ็ดบาทถ้วน".to_owned()),
                ]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default().with_locale(Locale::de_de());
    let evaluation = fixture
        .eval_with("Sheet1", "=BAHTTEXT(\"1,5\")", &mut env, &limits, &registry)
        .expect("evaluation");
    assert_eq!(evaluation.value, Value::Text("หนึ่งบาทห้าสิบสตางค์".to_owned()));
}

#[test]
fn bahttext_errors_and_limits() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=BAHTTEXT(\"not a number\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BAHTTEXT(1/0)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BAHTTEXT(1000000000000)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BAHTTEXT(-1000000000000)"),
        ExcelError::Num
    );
}

// ---------------------------------------------------------------------------
// PHONETIC
// ---------------------------------------------------------------------------

#[test]
fn phonetic_returns_original_text_deterministically() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "A1", "東京");
    assert_eq!(fixture.eval_text("Sheet1", "=PHONETIC(\"大阪\")"), "大阪");
    assert_eq!(fixture.eval_text("Sheet1", "=PHONETIC(A1)"), "東京");
}

#[test]
fn phonetic_range_returns_upper_left_cell_text() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "A1", "大阪");
    fixture.set_text("Sheet1", "B1", "府");
    fixture.set_text("Sheet1", "A2", "東京");
    assert_eq!(fixture.eval_text("Sheet1", "=PHONETIC(A1:B2)"), "大阪");
}

#[test]
fn phonetic_multi_area_reference_is_na() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "A1", "大阪");
    fixture.set_text("Sheet1", "B1", "府");
    assert_eq!(
        fixture.eval_error("Sheet1", "=PHONETIC((A1,B1))"),
        ExcelError::Na
    );
}

#[test]
fn phonetic_empty_number_and_error_cases() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 12.5);
    assert_eq!(fixture.eval_text("Sheet1", "=PHONETIC(B9)"), "");
    assert_eq!(fixture.eval_text("Sheet1", "=PHONETIC(A1)"), "12.5");
    assert_eq!(
        fixture.eval_error("Sheet1", "=PHONETIC(1/0)"),
        ExcelError::Div0
    );
}

// ---------------------------------------------------------------------------
// FORMATNUMBER
// ---------------------------------------------------------------------------

#[test]
fn formatnumber_preserves_numeric_value() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture
            .eval("Sheet1", "=FORMATNUMBER(12.5,\"0.00\"\" hours\"\"\")")
            .value,
        Value::Number(12.5)
    );
    assert!(fixture.eval_bool(
        "Sheet1",
        "=ISNUMBER(FORMATNUMBER(12.5,\"0.00\"\" hours\"\"\"))"
    ));
    assert_eq!(
        fixture
            .eval("Sheet1", "=FORMATNUMBER(1234.5,\"$#,##0.00\")")
            .value,
        Value::Number(1234.5)
    );
}

#[test]
fn formatnumber_leaves_text_and_booleans_unchanged() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture
            .eval("Sheet1", "=FORMATNUMBER(\"abc\",\"0.00\")")
            .value,
        Value::Text("abc".to_owned())
    );
    assert_eq!(
        fixture.eval("Sheet1", "=FORMATNUMBER(TRUE,\"0.00\")").value,
        Value::Bool(true)
    );
}

#[test]
fn formatnumber_arrays_keep_shape_and_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    match fixture
        .eval("Sheet1", "=FORMATNUMBER({1,2;3,4},\"0.00\")")
        .value
    {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (2, 2));
            assert_eq!(
                array.values(),
                &[
                    Value::Number(1.0),
                    Value::Number(2.0),
                    Value::Number(3.0),
                    Value::Number(4.0)
                ]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn formatnumber_optional_and_empty_format() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval("Sheet1", "=FORMATNUMBER(42)").value,
        Value::Number(42.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=FORMATNUMBER(42,\"\")").value,
        Value::Number(42.0)
    );
    assert_eq!(
        fixture
            .eval("Sheet1", "=_xlfn.FORMATNUMBER(42,\"0.00\")")
            .value,
        Value::Number(42.0)
    );
}

#[test]
fn formatnumber_rejects_malformed_codes_and_propagates_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORMATNUMBER(1,\"[>1\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORMATNUMBER(1,\"0.00\"\"\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORMATNUMBER(1/0,\"0.00\")"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORMATNUMBER(1,1/0)"),
        ExcelError::Div0
    );
}

#[test]
fn formatnumber_accepts_date_and_locale_format_codes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture
            .eval("Sheet1", "=FORMATNUMBER(DATE(2026,3,14),\"d mmm yyyy\")")
            .value,
        Value::Number(46_095.0)
    );
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default().with_locale(Locale::de_de());
    let evaluation = fixture
        .eval_with(
            "Sheet1",
            "=FORMATNUMBER(1234.5,\"#.##0,00\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation");
    assert_eq!(evaluation.value, Value::Number(1234.5));
}

// ---------------------------------------------------------------------------
// DETECTLANGUAGE
// ---------------------------------------------------------------------------

#[test]
fn detectlanguage_requires_ai_capability_with_diagnostic() {
    let fixture = Fixture::new(&["Sheet1"]);
    let mut env = MockEnvironment::default();
    let evaluation = evaluate(&fixture, "=DETECTLANGUAGE(\"Hola mundo\")", &mut env);
    assert_eq!(evaluation.value, Value::Error(ExcelError::Na));
    assert_capability_diag(&evaluation);
}

#[test]
fn detectlanguage_mock_payload_contract() {
    let mut env = MockEnvironment::default().with_capability("ai", "text:en");
    assert_eq!(text("=DETECTLANGUAGE(\"Hello\")", &mut env), "en");
    let mut keyed = MockEnvironment::default()
        .with_capability("ai", "mock")
        .with_capability("ai.DETECTLANGUAGE.Hola mundo", "text:es");
    assert_eq!(text("=DETECTLANGUAGE(\"Hola mundo\")", &mut keyed), "es");
    let mut function_key = MockEnvironment::default()
        .with_capability("ai", "mock")
        .with_capability("ai.DETECTLANGUAGE", "text:fr");
    assert_eq!(
        text("=DETECTLANGUAGE(\"Bonjour\")", &mut function_key),
        "fr"
    );
}

#[test]
fn detectlanguage_pending_and_blocked_payloads() {
    let mut pending = MockEnvironment::default().with_capability("ai", "pending");
    assert_eq!(
        error("=DETECTLANGUAGE(\"Hola\")", &mut pending),
        ExcelError::GettingData
    );
    let mut blocked = MockEnvironment::default().with_capability("ai", "blocked");
    assert_eq!(
        error("=DETECTLANGUAGE(\"Hola\")", &mut blocked),
        ExcelError::Blocked
    );
}

#[test]
fn detectlanguage_arrays_prefix_and_type_errors() {
    let mut env = MockEnvironment::default().with_capability("ai", "text:en");
    match value("=_xlfn.DETECTLANGUAGE({\"Hello\",\"Hola\"})", &mut env) {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (1, 2));
            assert_eq!(
                array.values(),
                &[Value::Text("en".to_owned()), Value::Text("en".to_owned())]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(error("=DETECTLANGUAGE(123)", &mut env), ExcelError::Value);
    assert_eq!(error("=DETECTLANGUAGE(1/0)", &mut env), ExcelError::Div0);
}

// ---------------------------------------------------------------------------
// TRANSLATE
// ---------------------------------------------------------------------------

#[test]
fn translate_requires_transform_capability_with_diagnostic() {
    let fixture = Fixture::new(&["Sheet1"]);
    let mut env = MockEnvironment::default();
    let evaluation = evaluate(&fixture, "=TRANSLATE(\"Hola\",\"es\",\"en\")", &mut env);
    assert_eq!(evaluation.value, Value::Error(ExcelError::Na));
    assert_capability_diag(&evaluation);
}

#[test]
fn translate_mock_payload_keyed_by_arguments() {
    let mut env = MockEnvironment::default()
        .with_capability("transform", "mock")
        .with_capability("transform.TRANSLATE.Hola|es|en", "text:Hello");
    assert_eq!(
        text("=TRANSLATE(\"Hola\",\"es\",\"en\")", &mut env),
        "Hello"
    );
    let mut fallback = MockEnvironment::default().with_capability("transform", "text:Bonjour");
    assert_eq!(
        text("=TRANSLATE(\"Hello\",\"en\",\"fr\")", &mut fallback),
        "Bonjour"
    );
}

#[test]
fn translate_optional_language_arguments_map_to_empty_segments() {
    let mut env = MockEnvironment::default()
        .with_capability("transform", "mock")
        .with_capability("transform.TRANSLATE.Hola||en", "text:Hello");
    assert_eq!(text("=TRANSLATE(\"Hola\",, \"en\")", &mut env), "Hello");
}

#[test]
fn translate_pending_blocked_arrays_and_errors() {
    let mut pending = MockEnvironment::default().with_capability("transform", "pending");
    assert_eq!(
        error("=TRANSLATE(\"Hola\",\"es\",\"en\")", &mut pending),
        ExcelError::GettingData
    );
    let mut blocked = MockEnvironment::default().with_capability("transform", "blocked");
    assert_eq!(
        error("=TRANSLATE(\"Hola\")", &mut blocked),
        ExcelError::Blocked
    );
    let mut env = MockEnvironment::default().with_capability("transform", "text:ok");
    match value("=TRANSLATE({\"a\",\"b\"})", &mut env) {
        Value::Array(array) => {
            assert_eq!(array.values().len(), 2);
            assert_eq!(array.values()[0], Value::Text("ok".to_owned()));
        }
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(error("=TRANSLATE(123)", &mut env), ExcelError::Value);
    assert_eq!(error("=TRANSLATE(1/0)", &mut env), ExcelError::Div0);
}

#[test]
fn ai_functions_number_results_remain_finite() {
    let mut env = MockEnvironment::default().with_capability("ai", "num:42");
    assert_eq!(number("=DETECTLANGUAGE(\"Hello\")", &mut env), 42.0);
}

#[test]
fn phonetic_uses_imported_guide_until_the_text_is_replaced() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_text("Sheet1", "B2", "東京");
    let id = f.sheet_id("Sheet1");
    let addr = teburu_core::CellAddr::parse_a1("B2").unwrap();
    assert!(
        f.workbook
            .sheet_mut(&id)
            .unwrap()
            .data_mut()
            .set_phonetic(addr, "トウキョウ".into())
    );
    assert_eq!(f.eval_text("Sheet1", "=PHONETIC(B2:C5)"), "トウキョウ");
    f.set_text("Sheet1", "B2", "大阪");
    assert_eq!(f.eval_text("Sheet1", "=PHONETIC(B2)"), "大阪");
}

#[test]
fn string_expansion_is_bounded_and_charges_fuel() {
    let f = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let default_limits = Limits::default();
    for formula in [
        r#"=LET(a,REPT("x",16384),a&a)"#,
        r#"=SUBSTITUTE(REPT("a",32767),"a",REPT("b",32767))"#,
        r#"=CONCAT(REPT("a",20000),REPT("b",20000))"#,
        r#"=TEXTJOIN(REPT("d",10000),FALSE,"","","","","")"#,
    ] {
        assert_eq!(
            f.eval_with("Sheet1", formula, &mut env, &default_limits, &registry)
                .expect("bounded error")
                .value,
            Value::Error(ExcelError::Value),
            "{formula}"
        );
    }

    let tight_limits = Limits::default().with_max_eval_steps(100);
    for formula in [
        r#"=REPT("a",200)&"b""#,
        r#"=SUBSTITUTE(REPT("a",200),"b","c")"#,
        r#"=CONCAT(REPT("a",200),"b")"#,
        r#"=TEXTJOIN(REPT("d",120),FALSE,"a","b")"#,
        r#"=SEARCH("a*b*c",REPT("a",60))"#,
    ] {
        let res = f.eval_with("Sheet1", formula, &mut env, &tight_limits, &registry);
        assert!(
            matches!(res, Err(teburu_calc::EvalError::FuelExhausted { .. })),
            "{formula}: {res:?}"
        );
    }
}
