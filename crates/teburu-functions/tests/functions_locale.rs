#![cfg(feature = "family-all")]

//! M6-16/M6-17 partial locale-culture matrix, accuracy, and determinism tests.
//!
//! Every locale is injected through [`MockEnvironment`] / [`Locale`]; no test
//! relies on the host locale. Culture expectations follow the documented
//! separators of the injected locale.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{Limits, Locale, MockEnvironment};
use teburu_core::value::ExcelError;

fn eval_with_locale(fixture: &Fixture, locale: Locale, formula: &str) -> Value {
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default().with_locale(locale);
    fixture
        .eval_with("Sheet1", formula, &mut env, &limits, &registry)
        .expect("evaluation succeeds")
        .value
}

fn number_with_locale(fixture: &Fixture, locale: Locale, formula: &str) -> f64 {
    match eval_with_locale(fixture, locale, formula) {
        Value::Number(number) => number,
        other => panic!("expected number for {formula}, got {other:?}"),
    }
}

fn text_with_locale(fixture: &Fixture, locale: Locale, formula: &str) -> String {
    match eval_with_locale(fixture, locale, formula) {
        Value::Text(text) => text,
        other => panic!("expected text for {formula}, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn de() -> Locale {
    Locale::new(',', Some('.')).with_currency_symbol('€')
}

fn fr() -> Locale {
    Locale::new(',', Some(' ')).with_currency_symbol('€')
}

#[test]
fn number_formatting_and_parsing_across_locales() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text_with_locale(&fixture, Locale::en_us(), "=TEXT(1234.5,\"#,##0.00\")"),
        "1,234.50"
    );
    assert_eq!(
        text_with_locale(&fixture, de(), "=TEXT(1234.5,\"#,##0.00\")"),
        "1.234,50"
    );
    assert_eq!(
        text_with_locale(&fixture, fr(), "=TEXT(1234.5,\"#,##0.00\")"),
        "1 234,50"
    );
    assert_close(
        number_with_locale(&fixture, Locale::en_us(), "=VALUE(\"1,234.50\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, de(), "=VALUE(\"1.234,50\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, fr(), "=VALUE(\"1 234,50\")"),
        1234.5,
    );
}

#[test]
fn numbervalue_separator_matrix_and_invalid_grouping() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(
            &fixture,
            Locale::en_us(),
            "=NUMBERVALUE(\"1.234,5\",\",\",\".\")",
        ),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, de(), "=NUMBERVALUE(\"1,234.5\",\".\",\",\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, fr(), "=NUMBERVALUE(\"1 234,5\",\",\",\" \")"),
        1234.5,
    );
    assert_eq!(
        eval_with_locale(&fixture, de(), "=VALUE(\"12.34,5\")"),
        Value::Error(ExcelError::Value)
    );
}

#[test]
fn currency_formatting_and_coercion_use_injected_symbol() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text_with_locale(&fixture, de(), "=DOLLAR(1234.5,2)"),
        "€1.234,50"
    );
    assert_close(
        number_with_locale(&fixture, de(), "=VALUE(\"€1.234,50\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, Locale::en_us(), "=VALUE(\"$1,234.50\")"),
        1234.5,
    );
}

#[test]
fn criteria_numeric_text_parsing_uses_locale() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        number_with_locale(&fixture, de(), "=COUNTIF({\"1,5\",\"2,5\",\"3,5\"},\">2\")"),
        2.0
    );
    assert_eq!(
        number_with_locale(
            &fixture,
            Locale::en_us(),
            "=COUNTIF({\"1,5\",\"2,5\",\"3,5\"},\">2\")"
        ),
        0.0
    );
    assert_eq!(
        number_with_locale(&fixture, de(), "=COUNTIF({1,2,3},\">1,5\")"),
        2.0
    );
    assert_eq!(
        number_with_locale(&fixture, Locale::en_us(), "=COUNTIF({1,2,3},\">1,5\")"),
        0.0
    );
}

#[test]
fn conditional_aggregates_follow_locale_criteria_and_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(
            &fixture,
            de(),
            "=AVERAGEIF({\"1,5\",\"2,5\"},\">1\",{10,20})",
        ),
        15.0,
    );
    assert_eq!(
        eval_with_locale(
            &fixture,
            Locale::en_us(),
            "=AVERAGEIF({\"1,5\",\"2,5\"},\">1\",{10,20})"
        ),
        Value::Error(ExcelError::Div0)
    );
    assert_close(
        number_with_locale(&fixture, de(), "=MAXIFS({10,20},{\"1,5\",\"2,5\"},\">2\")"),
        20.0,
    );
    assert_eq!(
        number_with_locale(
            &fixture,
            de(),
            "=COUNTIFS({\"1,5\",\"2,5\"},\">2\",{\"2,5\",\"3,5\"},\">2\")"
        ),
        1.0
    );
}

#[test]
fn statistical_direct_text_coercion_uses_locale() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(&fixture, de(), "=AVERAGE(\"1,5\",\"2,5\")"),
        2.0,
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::en_us(), "=AVERAGE(\"1,5\",\"2,5\")"),
        Value::Error(ExcelError::Value)
    );
    assert_close(
        number_with_locale(&fixture, de(), "=MEDIAN(\"1,5\",\"2,5\",\"3,5\")"),
        2.5,
    );
    assert_close(
        number_with_locale(&fixture, de(), "=MAX(\"1.000,5\",\"2.000,0\")"),
        2000.0,
    );
    assert_eq!(
        number_with_locale(&fixture, de(), "=COUNT(\"1,5\",\"2,5\")"),
        2.0
    );
    assert_eq!(
        number_with_locale(&fixture, Locale::en_us(), "=COUNT(\"1,5\",\"2,5\")"),
        0.0
    );
    assert_close(
        number_with_locale(&fixture, de(), "=STDEV.S(\"1,5\",\"2,5\")"),
        (0.5_f64).sqrt(),
    );
}

#[test]
fn distributions_accept_locale_coerced_text_arguments() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(&fixture, de(), "=NORM.S.DIST(\"1,96\",TRUE)"),
        0.975_002_104_851_779_5,
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::en_us(), "=NORM.S.DIST(\"1,96\",TRUE)"),
        Value::Error(ExcelError::Value)
    );
    assert_close(
        number_with_locale(&fixture, de(), "=PHI(\"0\")"),
        0.398_942_280_401_432_7,
    );
}

#[test]
fn numeric_functions_are_locale_independent_for_numeric_inputs() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formulas = [
        "=STDEV.S({2,4,4,4,5,5,7,9})",
        "=CORREL({1,2,3,4},{2,4,5,9})",
        "=NORM.S.INV(0.975)",
        "=GAMMA.DIST(2,3,2,TRUE)",
        "=BETA.INV(0.6875,2,3)",
        "=T.INV(0.975,10)",
        "=F.INV(0.95,3,4)",
        "=CHISQ.TEST({58,35;11,25;10,23},{45.35,47.65;17.56,18.44;16.09,16.91})",
        "=SLOPE({2,4,5,9},{1,2,3,4})",
    ];
    for formula in formulas {
        let en = eval_with_locale(&fixture, Locale::en_us(), formula);
        let de_value = eval_with_locale(&fixture, de(), formula);
        let fr_value = eval_with_locale(&fixture, fr(), formula);
        assert_eq!(en, de_value, "{formula} en/de");
        assert_eq!(en, fr_value, "{formula} en/fr");
    }
}

#[test]
fn case_conversion_is_locale_injected_and_deterministic() {
    let fixture = Fixture::new(&["Sheet1"]);
    for locale in [Locale::en_us(), de(), fr()] {
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=UPPER(\"straße\")"),
            "STRASSE"
        );
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=LOWER(\"ÄÖÜ\")"),
            "äöü"
        );
        assert_eq!(
            text_with_locale(&fixture, locale, "=PROPER(\"hello world\")"),
            "Hello World"
        );
    }
}

#[test]
fn criteria_case_and_wildcards_are_locale_invariant() {
    let fixture = Fixture::new(&["Sheet1"]);
    for locale in [Locale::en_us(), de(), fr()] {
        assert_eq!(
            number_with_locale(
                &fixture,
                locale.clone(),
                "=COUNTIF({\"Apple\",\"APPLE\",\"banana\"},\"apple\")"
            ),
            2.0
        );
        assert_eq!(
            number_with_locale(&fixture, locale, "=COUNTIF({\"a*b\",\"axb\"},\"a~*b\")"),
            1.0
        );
    }
}

#[test]
fn date_text_and_serials_do_not_depend_on_locale() {
    let fixture = Fixture::new(&["Sheet1"]);
    for locale in [Locale::en_us(), de(), fr()] {
        assert_eq!(
            text_with_locale(
                &fixture,
                locale.clone(),
                "=TEXT(DATE(2024,1,1),\"yyyy-mm-dd\")"
            ),
            "2024-01-01"
        );
        assert_close(
            number_with_locale(&fixture, locale, "=DATEVALUE(\"2024-01-02\")"),
            number_with_locale(&fixture, Locale::en_us(), "=DATE(2024,1,2)"),
        );
    }
}

#[test]
fn extreme_magnitudes_return_finite_or_documented_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(&fixture, Locale::en_us(), "=AVERAGE(1E308,1E308)"),
        1e308,
    );
    assert_close(
        number_with_locale(&fixture, Locale::en_us(), "=STDEV.S({1E308,1E308})"),
        0.0,
    );
    assert_close(
        number_with_locale(&fixture, Locale::en_us(), "=GEOMEAN({1E308,1E308})"),
        1e308,
    );
    assert!(
        (number_with_locale(&fixture, Locale::en_us(), "=HARMEAN({1E-308,1E-308})") - 1e-308).abs()
            <= 1e-320
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::en_us(), "=GAMMA(200)"),
        Value::Error(ExcelError::Num)
    );
    assert_eq!(
        number_with_locale(&fixture, Locale::en_us(), "=NORM.S.DIST(-100,TRUE)"),
        0.0
    );
    assert_eq!(
        number_with_locale(&fixture, Locale::en_us(), "=NORM.S.DIST(100,TRUE)"),
        1.0
    );
    assert!(number_with_locale(&fixture, Locale::en_us(), "=EXPON.DIST(1000,1,TRUE)").is_finite());
    assert_eq!(
        number_with_locale(&fixture, Locale::en_us(), "=EXPON.DIST(1000,1,TRUE)"),
        1.0
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::en_us(), "=GEOMEAN({1E308,-1})"),
        Value::Error(ExcelError::Num)
    );
}

#[test]
fn broad_extreme_input_sweep_never_returns_nan_or_infinity() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formulas = [
        "=NORM.DIST(-1000,0,1,TRUE)",
        "=NORM.DIST(1000,0,1,FALSE)",
        "=NORM.S.INV(1E-300)",
        "=LOGNORM.DIST(1E300,0,1,TRUE)",
        "=GAMMA(171)",
        "=GAMMA.DIST(1E300,1,1,TRUE)",
        "=GAMMA.INV(1E-12,1,1)",
        "=BETA.DIST(1E-12,0.5,0.5,TRUE)",
        "=BETA.INV(1E-12,0.5,0.5)",
        "=CHISQ.DIST(1E300,2,TRUE)",
        "=CHISQ.INV(1E-12,2)",
        "=T.DIST(1E100,2,TRUE)",
        "=T.INV(1E-12,2)",
        "=F.DIST(1E300,2,2,TRUE)",
        "=F.INV(1E-12,2,2)",
        "=BINOM.DIST(0,1000,1E-12,TRUE)",
        "=POISSON.DIST(0,1E300,FALSE)",
        "=WEIBULL.DIST(1E100,1,1,TRUE)",
        "=LOGISTIC.DIST(1E100,0,1,TRUE)",
        "=LAPLACE.DIST(1E100,0,1,TRUE)",
    ];
    for formula in formulas {
        let value = eval_with_locale(&fixture, Locale::en_us(), formula);
        match value {
            Value::Number(number) => {
                assert!(number.is_finite(), "{formula} produced non-finite {number}");
            }
            Value::Error(error) => {
                assert!(
                    matches!(
                        error,
                        ExcelError::Num | ExcelError::Value | ExcelError::Div0
                    ),
                    "{formula} produced unexpected error {error}"
                );
            }
            other => panic!("{formula} produced unexpected value {other:?}"),
        }
    }
}

#[test]
fn deterministic_special_math_across_repeated_evaluations_and_locales() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formulas = [
        "=GAMMA.INV(0.123456789,3.14159,2.71828)",
        "=BETA.INV(0.987654321,0.5,4.5)",
        "=T.INV.2T(0.012345,7.5)",
        "=F.INV.RT(0.037,2.5,6.5)",
        "=CHISQ.INV(0.77,3.25)",
        "=NORM.S.INV(0.000123)",
    ];
    for formula in formulas {
        let baseline = eval_with_locale(&fixture, Locale::en_us(), formula);
        for _ in 0..3 {
            assert_eq!(
                baseline,
                eval_with_locale(&fixture, Locale::en_us(), formula)
            );
        }
        assert_eq!(baseline, eval_with_locale(&fixture, de(), formula));
        assert_eq!(baseline, eval_with_locale(&fixture, fr(), formula));
    }
}

#[test]
fn statistical_tolerance_policy_is_met_for_known_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    let checks = [
        ("=GAMMALN(10)", 362_880.0_f64.ln(), 1e-11),
        ("=NORM.S.INV(0.975)", 1.959_963_984_540_054, 1e-11),
        ("=T.INV(0.975,10)", 2.228_138_852_2, 1e-8),
        ("=CHISQ.INV.RT(0.05,4)", 9.487_729, 1e-5),
        ("=F.INV.RT(0.05,3,4)", 6.591_382, 1e-4),
        ("=BETA.INV(0.6875,2,3)", 0.5, 1e-9),
    ];
    for (formula, expected, tolerance) in checks {
        let actual = number_with_locale(&fixture, Locale::en_us(), formula);
        assert!(
            (actual - expected).abs() <= tolerance,
            "{formula}: expected {expected}, got {actual}"
        );
    }
}

#[test]
fn width_conversions_coerce_references_and_preserve_array_shape() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_text("Sheet1", "B1", "ｴｸｾﾙ");
    f.set_number("Sheet1", "B2", 12.5);
    f.set_bool("Sheet1", "C1", true);
    for name in ["DBCS", "JIS"] {
        let value = eval_with_locale(&f, Locale::new(',', Some('.')), &format!("={name}(B1:C2)"));
        let Value::Array(array) = value else {
            panic!("expected array for {name}, got {value:?}")
        };
        assert_eq!(
            array.values(),
            &["エクセル", "ＴＲＵＥ", "１２，５", ""].map(|s| Value::Text(s.into()))
        );
        assert_eq!(
            f.eval_error("Sheet1", &format!("={name}(1/0)")),
            ExcelError::Div0
        );
    }
    assert_eq!(
        text_with_locale(&f, Locale::new(',', Some('.')), "=ASC(B2)"),
        "12,5"
    );
    assert_eq!(f.eval_text("Sheet1", "=ASC(C2)"), "");
}
