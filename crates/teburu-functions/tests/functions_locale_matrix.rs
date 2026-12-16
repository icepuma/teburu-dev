#![cfg(feature = "family-all")]

//! M6-16 locale/culture matrix for en-US, de-DE, fr-FR, es-ES, ja-JP.
//!
//! Expected values follow documented locale separator, currency, month/day
//! name, and numeric date-order conventions; all locale state is injected
//! through `Locale`/`MockEnvironment` with no host-locale access.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{DateOrder, Limits, Locale, LocaleId, MockEnvironment, format_number_code};
use teburu_core::date::DateSystem;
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

fn matrix() -> [(&'static str, Locale); 5] {
    [
        ("en-US", Locale::en_us()),
        ("de-DE", Locale::de_de()),
        ("fr-FR", Locale::fr_fr()),
        ("es-ES", Locale::es_es()),
        ("ja-JP", Locale::ja_jp()),
    ]
}

#[test]
fn locale_constructors_expose_tags_separators_currency_and_date_order() {
    let cases = [
        (
            Locale::en_us(),
            "en-US",
            '.',
            Some(','),
            '$',
            DateOrder::MonthDayYear,
            LocaleId::EnUs,
        ),
        (
            Locale::de_de(),
            "de-DE",
            ',',
            Some('.'),
            '€',
            DateOrder::DayMonthYear,
            LocaleId::DeDe,
        ),
        (
            Locale::fr_fr(),
            "fr-FR",
            ',',
            Some(' '),
            '€',
            DateOrder::DayMonthYear,
            LocaleId::FrFr,
        ),
        (
            Locale::es_es(),
            "es-ES",
            ',',
            Some('.'),
            '€',
            DateOrder::DayMonthYear,
            LocaleId::EsEs,
        ),
        (
            Locale::ja_jp(),
            "ja-JP",
            '.',
            Some(','),
            '¥',
            DateOrder::YearMonthDay,
            LocaleId::JaJp,
        ),
    ];
    for (locale, tag, decimal, grouping, currency, order, id) in cases {
        assert_eq!(locale.tag(), tag);
        assert_eq!(locale.decimal_separator(), decimal);
        assert_eq!(locale.grouping_separator(), grouping);
        assert_eq!(locale.currency_symbol(), currency);
        assert_eq!(locale.date_order(), order);
        assert_eq!(locale.id(), id);
    }
    let custom = Locale::new(';', Some('_')).with_currency_symbol('£');
    assert_eq!(custom.tag(), "custom");
    assert_eq!(custom.id(), LocaleId::Custom);
    assert_eq!(custom.decimal_separator(), ';');
    assert_eq!(custom.grouping_separator(), Some('_'));
    assert_eq!(custom.currency_symbol(), '£');
    assert_eq!(custom.date_order(), DateOrder::MonthDayYear);
}

#[test]
fn locale_month_and_weekday_names_matrix() {
    assert_eq!(Locale::en_us().month_name(3, 4), "March");
    assert_eq!(Locale::en_us().month_name(3, 3), "Mar");
    assert_eq!(Locale::de_de().month_name(3, 4), "März");
    assert_eq!(Locale::de_de().month_name(3, 3), "Mär");
    assert_eq!(Locale::fr_fr().month_name(3, 4), "mars");
    assert_eq!(Locale::fr_fr().month_name(3, 3), "mars");
    assert_eq!(Locale::es_es().month_name(3, 4), "marzo");
    assert_eq!(Locale::es_es().month_name(3, 3), "mar");
    assert_eq!(Locale::ja_jp().month_name(3, 4), "3月");
    assert_eq!(Locale::ja_jp().month_name(12, 5), "12");
    assert_eq!(Locale::de_de().weekday_name(2, 4), "Dienstag");
    assert_eq!(Locale::de_de().weekday_name(2, 3), "Di");
    assert_eq!(Locale::fr_fr().weekday_name(2, 4), "mardi");
    assert_eq!(Locale::es_es().weekday_name(2, 4), "martes");
    assert_eq!(Locale::ja_jp().weekday_name(2, 4), "火曜日");
    assert_eq!(Locale::ja_jp().weekday_name(2, 3), "火");
    assert_eq!(Locale::de_de().month_from_name("März"), Some(3));
    assert_eq!(Locale::fr_fr().month_from_name("févr."), Some(2));
    assert_eq!(Locale::es_es().month_from_name("diciembre"), Some(12));
    assert_eq!(Locale::ja_jp().month_from_name("3月"), Some(3));
    assert_eq!(Locale::en_us().month_from_name("March"), Some(3));
}

#[test]
fn number_format_and_parse_matrix() {
    let fixture = Fixture::new(&["Sheet1"]);
    let cases = [
        (Locale::en_us(), "1,234.50", "$1,234.50"),
        (Locale::de_de(), "1.234,50", "€1.234,50"),
        (Locale::fr_fr(), "1 234,50", "€1 234,50"),
        (Locale::es_es(), "1.234,50", "€1.234,50"),
        (Locale::ja_jp(), "1,234.50", "¥1,234.50"),
    ];
    for (locale, formatted, prefixed) in cases {
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=TEXT(1234.5,\"#,##0.00\")"),
            formatted,
            "{}",
            locale.tag()
        );
        assert_close(
            number_with_locale(
                &fixture,
                locale.clone(),
                &format!("=VALUE(\"{formatted}\")"),
            ),
            1234.5,
        );
        assert_close(
            number_with_locale(&fixture, locale.clone(), &format!("=VALUE(\"{prefixed}\")")),
            1234.5,
        );
    }
}

#[test]
fn locale_trailing_currency_symbols_parse() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(&fixture, Locale::de_de(), "=VALUE(\"1.234,50 €\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, Locale::fr_fr(), "=VALUE(\"1 234,50 €\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, Locale::es_es(), "=VALUE(\"1.234,50 €\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, Locale::ja_jp(), "=VALUE(\"1,234.50 ¥\")"),
        1234.5,
    );
    assert_close(
        number_with_locale(&fixture, Locale::en_us(), "=VALUE(\"1,234.50 $\")"),
        1234.5,
    );
}

#[test]
fn locale_negative_parentheses_and_trailing_currency() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(&fixture, Locale::de_de(), "=VALUE(\"(€1.234,50)\")"),
        -1234.5,
    );
    assert_close(
        number_with_locale(&fixture, Locale::de_de(), "=VALUE(\"-1.234,50 €\")"),
        -1234.5,
    );
}

#[test]
fn dollar_function_uses_locale_currency_and_separators() {
    let fixture = Fixture::new(&["Sheet1"]);
    let cases = [
        (Locale::en_us(), "$1,234.50"),
        (Locale::de_de(), "€1.234,50"),
        (Locale::fr_fr(), "€1 234,50"),
        (Locale::es_es(), "€1.234,50"),
        (Locale::ja_jp(), "¥1,234.50"),
    ];
    for (locale, expected) in cases {
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=DOLLAR(1234.5,2)"),
            expected,
            "{}",
            locale.tag()
        );
    }
}

#[test]
fn fixed_and_numbervalue_follow_locale_separators() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        text_with_locale(&fixture, Locale::de_de(), "=FIXED(1234.5,2)"),
        "1.234,50"
    );
    assert_eq!(
        text_with_locale(&fixture, Locale::es_es(), "=FIXED(1234.5,2)"),
        "1.234,50"
    );
    assert_eq!(
        text_with_locale(&fixture, Locale::fr_fr(), "=FIXED(1234.5,2)"),
        "1 234,50"
    );
    assert_close(
        number_with_locale(&fixture, Locale::fr_fr(), "=NUMBERVALUE(\"1 234 567,89\")"),
        1_234_567.89,
    );
    assert_close(
        number_with_locale(&fixture, Locale::ja_jp(), "=NUMBERVALUE(\"1,234.5\")"),
        1234.5,
    );
}

#[test]
fn locale_rejects_wrong_separator_shapes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        eval_with_locale(&fixture, Locale::en_us(), "=VALUE(\"1.234,50\")"),
        Value::Error(ExcelError::Value)
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::de_de(), "=VALUE(\"1,234.50\")"),
        Value::Error(ExcelError::Value)
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::fr_fr(), "=VALUE(\"1,234.50\")"),
        Value::Error(ExcelError::Value)
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::ja_jp(), "=VALUE(\"1.234,50\")"),
        Value::Error(ExcelError::Value)
    );
}

#[test]
fn criteria_numeric_text_and_condition_matrix() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        number_with_locale(
            &fixture,
            Locale::de_de(),
            "=COUNTIF({\"1,5\";\"2,5\";\"3,5\"},\">2,4\")"
        ),
        2.0
    );
    assert_eq!(
        number_with_locale(
            &fixture,
            Locale::fr_fr(),
            "=COUNTIF({\"1,5\";\"2,5\";\"3,5\"},\">2,4\")"
        ),
        2.0
    );
    assert_eq!(
        number_with_locale(
            &fixture,
            Locale::es_es(),
            "=COUNTIF({\"1,5\";\"2,5\";\"3,5\"},\">2,4\")"
        ),
        2.0
    );
    assert_eq!(
        number_with_locale(
            &fixture,
            Locale::ja_jp(),
            "=COUNTIF({\"1.5\";\"2.5\";\"3.5\"},\">2.4\")"
        ),
        2.0
    );
    assert_eq!(
        number_with_locale(
            &fixture,
            Locale::en_us(),
            "=COUNTIF({\"1.5\";\"2.5\";\"3.5\"},\">2.4\")"
        ),
        2.0
    );
    assert_close(
        number_with_locale(
            &fixture,
            Locale::fr_fr(),
            "=SUMIF({\"1,5\";\"2,5\"},\">2\",{10;20})",
        ),
        20.0,
    );
    assert_close(
        number_with_locale(
            &fixture,
            Locale::es_es(),
            "=AVERAGEIF({\"1,5\";\"2,5\"},\">1\",{10;20})",
        ),
        15.0,
    );
}

#[test]
fn criteria_case_and_wildcards_are_locale_invariant() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (_, locale) in matrix() {
        assert_eq!(
            number_with_locale(
                &fixture,
                locale.clone(),
                "=COUNTIF({\"École\",\"école\",\"other\"},\"école\")"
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
fn case_conversion_matrix_is_deterministic_and_locale_safe() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (name, locale) in matrix() {
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=UPPER(\"straße\")"),
            "STRASSE",
            "{name}"
        );
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=LOWER(\"ÄÖÜ ÉCOLE\")"),
            "äöü école",
            "{name}"
        );
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=PROPER(\"hello world\")"),
            "Hello World",
            "{name}"
        );
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=UPPER(\"東京\")"),
            "東京",
            "{name}"
        );
        assert_eq!(locale.upper("straße"), "STRASSE");
        assert_eq!(locale.lower("ÄÖÜ"), "äöü");
        assert_eq!(locale.proper("hello world"), "Hello World");
    }
}

#[test]
fn date_format_month_and_weekday_names_matrix() {
    let fixture = Fixture::new(&["Sheet1"]);
    let cases = [
        (Locale::en_us(), "March", "Tue", "Tuesday 5 March 2024"),
        (Locale::de_de(), "März", "Di", "Dienstag 5 März 2024"),
        (Locale::fr_fr(), "mars", "mar.", "mardi 5 mars 2024"),
        (Locale::es_es(), "marzo", "mar", "martes 5 marzo 2024"),
        (Locale::ja_jp(), "3月", "火", "火曜日 5 3月 2024"),
    ];
    for (locale, month, weekday_short, full) in cases {
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=TEXT(DATE(2024,3,5),\"mmmm\")"),
            month,
            "{} mmmm",
            locale.tag()
        );
        assert_eq!(
            text_with_locale(&fixture, locale.clone(), "=TEXT(DATE(2024,3,5),\"ddd\")"),
            weekday_short,
            "{} ddd",
            locale.tag()
        );
        assert_eq!(
            text_with_locale(
                &fixture,
                locale.clone(),
                "=TEXT(DATE(2024,3,5),\"dddd d mmmm yyyy\")"
            ),
            full,
            "{} full",
            locale.tag()
        );
    }
}

#[test]
fn format_engine_direct_date_names_use_injected_locale() {
    let serial = 45_356.0; // 2024-03-05 in the 1900 date system
    assert_eq!(
        format_number_code(serial, "dddd", &Locale::de_de(), DateSystem::Date1900).expect("format"),
        "Dienstag"
    );
    assert_eq!(
        format_number_code(serial, "mmmm", &Locale::fr_fr(), DateSystem::Date1900).expect("format"),
        "mars"
    );
    assert_eq!(
        format_number_code(serial, "ddd", &Locale::ja_jp(), DateSystem::Date1900).expect("format"),
        "火"
    );
}

#[test]
fn datevalue_numeric_orders_follow_injected_locale() {
    let fixture = Fixture::new(&["Sheet1"]);
    let en = number_with_locale(&fixture, Locale::en_us(), "=DATEVALUE(\"03/05/2024\")");
    let de = number_with_locale(&fixture, Locale::de_de(), "=DATEVALUE(\"05.03.2024\")");
    let fr = number_with_locale(&fixture, Locale::fr_fr(), "=DATEVALUE(\"05/03/2024\")");
    let es = number_with_locale(&fixture, Locale::es_es(), "=DATEVALUE(\"05/03/2024\")");
    let ja = number_with_locale(&fixture, Locale::ja_jp(), "=DATEVALUE(\"2024/03/05\")");
    assert_close(en, de);
    assert_close(en, fr);
    assert_close(en, es);
    assert_close(en, ja);
    let de_different_order =
        number_with_locale(&fixture, Locale::de_de(), "=DATEVALUE(\"05/03/2024\")");
    assert_close(de_different_order, en);
    let en_other_order =
        number_with_locale(&fixture, Locale::en_us(), "=DATEVALUE(\"05/03/2024\")");
    assert!(en_other_order > en, "en-US 05/03 is May 3, not March 5");
}

#[test]
fn datevalue_ambiguous_order_differs_between_en_and_european_locales() {
    let fixture = Fixture::new(&["Sheet1"]);
    let en = number_with_locale(&fixture, Locale::en_us(), "=DATEVALUE(\"03/04/2024\")");
    let de = number_with_locale(&fixture, Locale::de_de(), "=DATEVALUE(\"03/04/2024\")");
    assert_close(de - en, 30.0);
}

#[test]
fn datevalue_invalid_orders_fail_per_locale() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        eval_with_locale(&fixture, Locale::en_us(), "=DATEVALUE(\"31/12/2024\")"),
        Value::Error(ExcelError::Value)
    );
    assert_eq!(
        eval_with_locale(&fixture, Locale::de_de(), "=DATEVALUE(\"12/31/2024\")"),
        Value::Error(ExcelError::Value)
    );
}

#[test]
fn datevalue_month_names_are_localized() {
    let fixture = Fixture::new(&["Sheet1"]);
    let expected = number_with_locale(&fixture, Locale::en_us(), "=DATE(2024,3,5)");
    for (locale, formula) in [
        (Locale::en_us(), "=DATEVALUE(\"March 5, 2024\")"),
        (Locale::de_de(), "=DATEVALUE(\"5 März 2024\")"),
        (Locale::fr_fr(), "=DATEVALUE(\"5 mars 2024\")"),
        (Locale::es_es(), "=DATEVALUE(\"5 marzo 2024\")"),
        (Locale::ja_jp(), "=DATEVALUE(\"2024/03/05\")"),
    ] {
        let actual = number_with_locale(&fixture, locale.clone(), formula);
        assert_close(actual, expected);
    }
}

#[test]
fn date_functions_text_parsing_uses_locale_order() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        number_with_locale(
            &fixture,
            Locale::de_de(),
            "=DAYS(\"05.03.2024\",\"01.03.2024\")",
        ),
        4.0,
    );
    assert_close(
        number_with_locale(
            &fixture,
            Locale::fr_fr(),
            "=DAYS(\"05/03/2024\",\"01/03/2024\")",
        ),
        4.0,
    );
    assert_close(
        number_with_locale(
            &fixture,
            Locale::en_us(),
            "=DAYS(\"03/05/2024\",\"03/01/2024\")",
        ),
        4.0,
    );
}

#[test]
fn custom_locale_separators_and_names_are_deterministic() {
    let fixture = Fixture::new(&["Sheet1"]);
    let custom = Locale::new(';', Some('_')).with_currency_symbol('£');
    assert_eq!(
        text_with_locale(&fixture, custom.clone(), "=TEXT(1234.5,\"#,##0.00\")"),
        "1_234;50"
    );
    assert_close(
        number_with_locale(&fixture, custom.clone(), "=VALUE(\"1_234;50\")"),
        1234.5,
    );
    assert_eq!(
        text_with_locale(&fixture, custom.clone(), "=TEXT(DATE(2024,3,5),\"mmmm\")"),
        "March"
    );
    assert_eq!(
        text_with_locale(&fixture, custom.clone(), "=DOLLAR(1234.5,2)"),
        "£1_234;50"
    );
    assert_close(
        number_with_locale(&fixture, custom, "=DATEVALUE(\"03/05/2024\")"),
        number_with_locale(&fixture, Locale::en_us(), "=DATE(2024,3,5)"),
    );
}

#[test]
fn locale_matrix_has_no_host_locale_leakage_or_cross_run_state() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formula = "=TEXT(1234.5,\"#,##0.00\")";
    let expected = ["1,234.50", "1.234,50", "1 234,50", "1.234,50", "1,234.50"];
    for _ in 0..3 {
        for ((_, locale), expected) in matrix().into_iter().zip(expected) {
            assert_eq!(text_with_locale(&fixture, locale, formula), expected);
        }
    }
}

#[test]
fn locale_date_formatting_repeated_evaluations_are_equal() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (_, locale) in matrix() {
        let formula = "=TEXT(DATE(2024,12,31),\"dddd, d mmmm yyyy\")";
        let baseline = eval_with_locale(&fixture, locale.clone(), formula);
        for _ in 0..3 {
            assert_eq!(
                baseline,
                eval_with_locale(&fixture, locale.clone(), formula)
            );
        }
    }
}
