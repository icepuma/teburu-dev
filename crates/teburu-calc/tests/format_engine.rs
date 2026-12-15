//! Golden tables for the shared number-format engine, independent of worksheet
//! functions. Expected values are hand-derived from Microsoft's custom-format
//! documentation and documented date-system invariants.

use teburu_calc::coerce::Locale;
use teburu_calc::format::{FormatError, format_number_code, format_text_code, format_value_code};
use teburu_calc::value::Value;
use teburu_core::date::DateSystem;

fn number(value: f64, code: &str) -> String {
    format_number_code(value, code, &Locale::en_us(), DateSystem::Date1900)
        .expect("format succeeds")
}

fn date(value: f64, code: &str) -> String {
    format_number_code(value, code, &Locale::en_us(), DateSystem::Date1900)
        .expect("date format succeeds")
}

#[test]
fn zero_and_hash_placeholder_padding() {
    assert_eq!(number(7.0, "0"), "7");
    assert_eq!(number(7.0, "00"), "07");
    assert_eq!(number(7.0, "0000"), "0007");
    assert_eq!(number(7.0, "####"), "7");
    assert_eq!(number(0.0, "0"), "0");
    assert_eq!(number(0.0, "#"), "");
}

#[test]
fn optional_and_question_decimals() {
    assert_eq!(number(1.2, "0.00"), "1.20");
    assert_eq!(number(1.2, "0.##"), "1.2");
    assert_eq!(number(1.2, "0.??"), "1.2 ");
    assert_eq!(number(1.0, "0.??"), "1.  ");
    assert_eq!(number(1.2345, "0.0#"), "1.23");
    assert_eq!(number(1.2001, "0.###"), "1.2");
}

#[test]
fn grouping_thresholds_and_scaling() {
    assert_eq!(number(999.0, "#,##0"), "999");
    assert_eq!(number(1000.0, "#,##0"), "1,000");
    assert_eq!(number(123456789.0, "#,##0"), "123,456,789");
    assert_eq!(number(1234567.0, "#,##0,,"), "1");
    assert_eq!(number(1234567.0, "#,##0.0,,"), "1.2");
    assert_eq!(number(1234567.0, "0.0,,,"), "0.0");
    assert_eq!(number(1500.0, "#,##0,\"K\""), "2K");
}

#[test]
fn percentages_scale_once_per_token() {
    assert_eq!(number(0.25, "0%"), "25%");
    assert_eq!(number(0.25, "0.0%"), "25.0%");
    assert_eq!(number(0.25, "0.00%%"), "2500.00%%");
    assert_eq!(number(2.0, "0%"), "200%");
}

#[test]
fn scientific_mantissa_rounding_carries_exponent() {
    assert_eq!(number(999.0, "0.0E+00"), "1.0E+03");
    assert_eq!(number(9.995, "0.00E+00"), "1.00E+01");
    assert_eq!(number(0.000099, "0.0E-00"), "9.9E-05");
    assert_eq!(number(-1234.0, "0.0E+00"), "-1.2E+03");
    assert_eq!(number(0.0, "0.0E+00"), "0.0E+00");
}

#[test]
fn fraction_patterns_and_whole_parts() {
    assert_eq!(number(1.25, "# ?/?"), "1 1/4");
    assert_eq!(number(2.5, "0 ?/?"), "2 1/2");
    assert_eq!(number(0.75, "# ?/?"), " 3/4");
    assert_eq!(number(1.5, "# ?/4"), "1 2/4");
    assert_eq!(number(0.333333, "?/?"), "1/3");
    assert_eq!(number(4.0, "# ?/?"), "4");
}

#[test]
fn text_placeholder_and_literal_escapes() {
    let locale = Locale::en_us();
    assert_eq!(format_text_code("@", "abc", &locale), "abc");
    assert_eq!(format_text_code("\"<\"@\">\"", "abc", &locale), "<abc>");
    assert_eq!(format_text_code("\"pre\"@", "x", &locale), "prex");
    assert_eq!(number(5.0, "\"USD \"0.00"), "USD 5.00");
    assert_eq!(number(5.0, "\\$0.00"), "$5.00");
    assert_eq!(number(5.0, "0.00_)"), "5.00 ");
    assert_eq!(number(5.0, "0.00* "), "5.00 ");
}

#[test]
fn sections_and_conditions_select_sections() {
    assert_eq!(number(5.0, "0;(0)"), "5");
    assert_eq!(number(-5.0, "0;(0)"), "(5)");
    assert_eq!(number(0.0, "0;(0);\"zero\""), "zero");
    assert_eq!(number(200.0, "[>100]\"big\"0;0"), "big200");
    assert_eq!(number(50.0, "[>100]\"big\";0"), "50");
    assert_eq!(number(-1.0, "[>100]\"big\";[<0]\"neg\"0;0"), "neg1");
    assert_eq!(number(1.0, "[>100]\"big\";[<0]\"neg\"0;0"), "1");
    assert_eq!(number(200.0, "[>100]\"big\""), "big");
}

#[test]
fn hidden_and_conditional_sections_can_produce_empty_text() {
    assert_eq!(number(5.0, ";;;"), "");
    assert_eq!(number(0.0, ";;;"), "");
    assert_eq!(format_text_code(";;;", "x", &Locale::en_us()), "");
}

#[test]
fn colors_and_locale_brackets_are_ignored_or_emit_currency() {
    assert_eq!(number(5.0, "[Red]0.00"), "5.00");
    assert_eq!(number(5.0, "[Color10]0.00"), "5.00");
    assert_eq!(number(5.0, "[$-409]0.00"), "5.00");
    assert_eq!(number(5.0, "[$€-407]0.00"), "€5.00");
    assert_eq!(number(5.0, "[$$-409]0.00"), "$5.00");
}

#[test]
fn date_year_month_day_tokens() {
    let serial = 44562.0; // 2022-01-01
    assert_eq!(date(serial, "yyyy-mm-dd"), "2022-01-01");
    assert_eq!(date(serial, "yy-m-d"), "22-1-1");
    assert_eq!(date(serial, "mmm d, yyyy"), "Jan 1, 2022");
    assert_eq!(date(serial, "mmmm d, yyyy"), "January 1, 2022");
    assert_eq!(date(serial, "mmmmm"), "J");
    assert_eq!(date(serial, "ddd"), "Sat");
    assert_eq!(date(serial, "dddd"), "Saturday");
}

#[test]
fn time_tokens_and_ampm() {
    let serial = 44562.75; // 18:00
    assert_eq!(date(serial, "h:mm:ss"), "18:00:00");
    assert_eq!(date(serial, "hh:mm"), "18:00");
    assert_eq!(date(serial, "h:mm AM/PM"), "6:00 PM");
    assert_eq!(date(serial, "h:mm A/P"), "6:00 P");
    assert_eq!(date(serial, "h:mm am/pm"), "6:00 pm");
    assert_eq!(date(0.5, "h:mm:ss AM/PM"), "12:00:00 PM");
}

#[test]
fn elapsed_time_tokens_ignore_day_boundary() {
    assert_eq!(date(1.5, "[h]:mm"), "36:00");
    assert_eq!(date(1.5, "[m]"), "2160");
    assert_eq!(date(1.5, "[s]"), "129600");
    assert_eq!(date(0.25, "[hh]:mm"), "06:00");
}

#[test]
fn date_boundaries_and_epochs() {
    let system = DateSystem::Date1900;
    assert_eq!(
        format_number_code(0.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("zero"),
        "1900-01-00"
    );
    assert_eq!(
        format_number_code(59.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("59"),
        "1900-02-28"
    );
    assert_eq!(
        format_number_code(60.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("60"),
        "1900-02-29"
    );
    assert_eq!(
        format_number_code(61.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("61"),
        "1900-03-01"
    );
    assert_eq!(
        format_number_code(0.0, "yyyy-mm-dd", &Locale::en_us(), DateSystem::Date1904)
            .expect("1904 zero"),
        "1904-01-01"
    );
    assert_eq!(
        format_number_code(59.0, "yyyy-mm-dd", &Locale::en_us(), DateSystem::Date1904)
            .expect("1904 leap"),
        "1904-02-29"
    );
}

#[test]
fn locale_separators_and_currency_symbol() {
    let locale = Locale::new(',', Some('.')).with_currency_symbol('€');
    assert_eq!(
        format_number_code(1234.5, "#,##0.00", &locale, DateSystem::Date1900).expect("locale"),
        "1.234,50"
    );
    assert_eq!(
        format_number_code(12.5, "0.0", &locale, DateSystem::Date1900).expect("decimal"),
        "12,5"
    );
    assert_eq!(locale.currency_symbol(), '€');
}

#[test]
fn general_and_text_value_paths() {
    let locale = Locale::en_us();
    assert_eq!(
        format_value_code(
            &Value::Number(1234.5),
            "General",
            &locale,
            DateSystem::Date1900
        )
        .expect("general"),
        "1234.5"
    );
    assert_eq!(
        format_value_code(
            &Value::Text("x".to_owned()),
            "\"[\"@\"]\"",
            &locale,
            DateSystem::Date1900
        )
        .expect("text"),
        "[x]"
    );
    assert_eq!(
        format_value_code(&Value::Bool(false), "@", &locale, DateSystem::Date1900).expect("bool"),
        "FALSE"
    );
    assert_eq!(
        format_value_code(&Value::Empty, "0.00", &locale, DateSystem::Date1900).expect("empty"),
        ""
    );
}

#[test]
fn malformed_codes_are_typed_errors() {
    let locale = Locale::en_us();
    assert_eq!(
        format_number_code(1.0, "", &locale, DateSystem::Date1900),
        Err(FormatError::EmptyCode)
    );
    assert_eq!(
        format_number_code(1.0, "\"", &locale, DateSystem::Date1900),
        Err(FormatError::UnterminatedQuote)
    );
    assert_eq!(
        format_number_code(1.0, "[", &locale, DateSystem::Date1900),
        Err(FormatError::UnterminatedBracket)
    );
    assert_eq!(
        format_number_code(1.0, "[>x]0", &locale, DateSystem::Date1900),
        Err(FormatError::InvalidCondition)
    );
    assert_eq!(
        format_number_code(1.0, "0;0;0;0;0", &locale, DateSystem::Date1900),
        Err(FormatError::TooManySections)
    );
    assert_eq!(
        format_number_code(f64::INFINITY, "0", &locale, DateSystem::Date1900),
        Err(FormatError::NonFinite)
    );
    assert_eq!(
        format_number_code(-1.0, "yyyy", &locale, DateSystem::Date1900),
        Err(FormatError::DateOutOfRange)
    );
    assert_eq!(
        format_number_code(3_000_000.0, "yyyy", &locale, DateSystem::Date1900),
        Err(FormatError::DateOutOfRange)
    );
}

#[test]
fn format_error_excel_mapping() {
    assert_eq!(
        FormatError::NonFinite.excel_error(),
        teburu_core::value::ExcelError::Num
    );
    assert_eq!(
        FormatError::InvalidCondition.excel_error(),
        teburu_core::value::ExcelError::Value
    );
    assert_eq!(
        FormatError::DateOutOfRange.excel_error(),
        teburu_core::value::ExcelError::Value
    );
}

#[test]
fn date_format_detection_is_token_driven() {
    assert!(teburu_calc::is_date_format("yyyy-mm-dd"));
    assert!(teburu_calc::is_date_format("h:mm AM/PM"));
    assert!(teburu_calc::is_date_format("[h]"));
    assert!(!teburu_calc::is_date_format("0.00"));
    assert!(!teburu_calc::is_date_format("# ?/?"));
    assert!(!teburu_calc::is_date_format("\"day\"0"));
}
