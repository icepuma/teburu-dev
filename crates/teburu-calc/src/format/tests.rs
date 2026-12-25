use super::*;

fn number(value: f64, code: &str) -> String {
    format_number_code(value, code, &Locale::en_us(), DateSystem::Date1900)
        .expect("format succeeds")
}

fn number_with(value: f64, code: &str, locale: &Locale) -> String {
    format_number_code(value, code, locale, DateSystem::Date1900).expect("format succeeds")
}

fn text(value: &str, code: &str) -> String {
    format_text_code(code, value, &Locale::en_us())
}

#[test]
fn general_tokens_and_plain_numbers() {
    assert_eq!(number(1234.5678, "General"), "1234.5678");
    assert_eq!(number(12.0, "0"), "12");
    assert_eq!(number(12.0, "000"), "012");
    assert_eq!(number(-12.5, "0.0"), "-12.5");
    assert_eq!(number(0.0, "0.00"), "0.00");
}

#[test]
fn decimals_and_placeholders() {
    assert_eq!(number(1.2, "0.000"), "1.200");
    assert_eq!(number(1.2, "0.##"), "1.2");
    assert_eq!(number(1.2, "0.??"), "1.2 ");
    assert_eq!(number(1.234, "0.00"), "1.23");
    assert_eq!(number(1.235, "0.00"), "1.24");
    assert_eq!(number(-1.235, "0.00"), "-1.24");
    assert_eq!(number(2.5, "0"), "3");
    assert_eq!(number(3.5, "0"), "4");
}

#[test]
fn grouping_and_scaling() {
    assert_eq!(number(1_234_567.0, "#,##0"), "1,234,567");
    assert_eq!(number(1_234_567.0, "#,##0,,"), "1");
    assert_eq!(number(1_234_567.0, "#,##0.0,,"), "1.2");
    assert_eq!(number(1234.0, "#,##0,\"K\""), "1K");
    assert_eq!(number(0.5, "#,##0"), "1");
    assert_eq!(number(999.0, "#,##0"), "999");
}

#[test]
fn percentages() {
    assert_eq!(number(0.25, "0%"), "25%");
    assert_eq!(number(0.256, "0.0%"), "25.6%");
    assert_eq!(number(1.5, "0.00%%"), "15000.00%%");
}

#[test]
fn scientific_notation() {
    assert_eq!(number(12345.0, "0.00E+00"), "1.23E+04");
    assert_eq!(number(0.000123, "0.00E+00"), "1.23E-04");
    assert_eq!(number(12345.0, "0.0E-0"), "1.2E4");
    assert_eq!(number(0.0, "0.00E+00"), "0.00E+00");
}

#[test]
fn fractions() {
    assert_eq!(number(1.25, "# ?/?"), "1 1/4");
    assert_eq!(number(0.5, "# ?/?"), " 1/2");
    assert_eq!(number(1.25, "# ?/4"), "1 1/4");
    assert_eq!(number(2.75, "# ??/??"), "2  3/4");
    assert_eq!(number(0.333333, "?/?"), "1/3");
}

#[test]
fn text_placeholder_and_literals() {
    assert_eq!(text("abc", "@"), "abc");
    assert_eq!(text("abc", "\"[\"@\"]\""), "[abc]");
    assert_eq!(number(5.0, "\"$\"0.00"), "$5.00");
    assert_eq!(number(5.0, "\\$0.00"), "$5.00");
    assert_eq!(number(5.0, "0.00_);(0.00)"), "5.00 ");
}

#[test]
fn sections_and_conditions() {
    assert_eq!(number(5.0, "0;[Red]-0"), "5");
    assert_eq!(number(-5.0, "0;[Red]-0"), "-5");
    assert_eq!(number(-5.0, "0;(0)"), "(5)");
    assert_eq!(number(0.0, "0;-0;\"zero\""), "zero");
    assert_eq!(number(150.0, "[>100]\"big\"0;0"), "big150");
    assert_eq!(number(50.0, "[>100]\"big\"0;0"), "50");
    assert_eq!(number(-5.0, "[>100]\"big\";[<0]\"neg\"0;0"), "neg5");
    assert_eq!(text("x", "0;0;0;\"<\"@\">\""), "<x>");
}

#[test]
fn date_and_time_tokens() {
    let serial = 44562.5; // 2022-01-01 12:00
    let system = DateSystem::Date1900;
    let format = |code: &str| {
        format_number_code(serial, code, &Locale::en_us(), system).expect("date format")
    };
    assert_eq!(format("yyyy-mm-dd"), "2022-01-01");
    assert_eq!(format("yy/m/d"), "22/1/1");
    assert_eq!(format("ddd, mmmm d, yyyy"), "Sat, January 1, 2022");
    assert_eq!(format("mmmmm"), "J");
    assert_eq!(format("h:mm:ss AM/PM"), "12:00:00 PM");
    assert_eq!(format("hh:mm"), "12:00");
    assert_eq!(format("h:mm A/P"), "12:00 P");
}

#[test]
fn date_serial_zero_and_leap_day() {
    let system = DateSystem::Date1900;
    assert_eq!(
        format_number_code(0.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 0"),
        "1900-01-00"
    );
    assert_eq!(
        format_number_code(60.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 60"),
        "1900-02-29"
    );
    assert_eq!(
        format_number_code(59.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 59"),
        "1900-02-28"
    );
    assert_eq!(
        format_number_code(61.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("serial 61"),
        "1900-03-01"
    );
}

#[test]
fn date_system_1904() {
    let system = DateSystem::Date1904;
    assert_eq!(
        format_number_code(0.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("1904 serial"),
        "1904-01-01"
    );
    assert_eq!(
        format_number_code(59.0, "yyyy-mm-dd", &Locale::en_us(), system).expect("1904 leap"),
        "1904-02-29"
    );
}

#[test]
fn elapsed_time_tokens() {
    let system = DateSystem::Date1900;
    let format = |code: &str| {
        format_number_code(1.5, code, &Locale::en_us(), system).expect("elapsed format")
    };
    assert_eq!(format("[h]:mm"), "36:00");
    assert_eq!(format("[m]"), "2160");
    assert_eq!(format("[s]"), "129600");
}

#[test]
fn localized_separators_and_currency_brackets() {
    let locale = Locale::new(',', Some('.'));
    assert_eq!(number_with(1234.5, "#,##0.00", &locale), "1.234,50");
    assert_eq!(number_with(12.5, "0.0", &locale), "12,5");
    assert_eq!(number_with(5.0, "[$€-407]0.00", &locale), "€5,00");
    assert_eq!(number_with(5.0, "[$$-409]0.00", &locale), "$5,00");
    assert_eq!(number_with(5.0, "[$-409]0.00", &locale), "5,00");
}

#[test]
fn malformed_codes_return_errors() {
    assert_eq!(
        format_number_code(1.0, "\"", &Locale::en_us(), DateSystem::Date1900),
        Err(FormatError::UnterminatedQuote)
    );
    assert_eq!(
        format_number_code(1.0, "[", &Locale::en_us(), DateSystem::Date1900),
        Err(FormatError::UnterminatedBracket)
    );
    assert_eq!(
        format_number_code(1.0, "", &Locale::en_us(), DateSystem::Date1900),
        Err(FormatError::EmptyCode)
    );
    assert_eq!(
        format_number_code(1.0, "0;0;0;0;0", &Locale::en_us(), DateSystem::Date1900),
        Err(FormatError::TooManySections)
    );
    assert_eq!(
        format_number_code(-1.0, "yyyy", &Locale::en_us(), DateSystem::Date1900),
        Err(FormatError::DateOutOfRange)
    );
    assert_eq!(
        format_number_code(f64::NAN, "0", &Locale::en_us(), DateSystem::Date1900),
        Err(FormatError::NonFinite)
    );
}

#[test]
fn is_date_format_detects_tokens() {
    assert!(is_date_format("yyyy-mm-dd"));
    assert!(is_date_format("h:mm AM/PM"));
    assert!(!is_date_format("0.00"));
    assert!(!is_date_format("# ?/?"));
    assert!(!is_date_format("\"day\"0"));
}

#[test]
fn value_formatting_handles_text_and_bools() {
    let locale = Locale::en_us();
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
        format_value_code(
            &Value::Bool(true),
            "\"<\"@\">\"",
            &locale,
            DateSystem::Date1900
        )
        .expect("bool"),
        "<TRUE>"
    );
    assert_eq!(
        format_value_code(&Value::Number(3.0), "0.0", &locale, DateSystem::Date1900)
            .expect("number"),
        "3.0"
    );
}

#[test]
fn scientific_notation_handles_subnormal_values() {
    assert_eq!(number(1e-320, "0.00E+00"), "1.00E-320");
    assert_eq!(number(f64::from_bits(1), "0.00E+00"), "4.94E-324");
    assert_eq!(number(9.999e-320, "0.00E+00"), "1.00E-319");
}

#[test]
fn continued_fraction_matches_brute_force_and_handles_six_digits() {
    fn brute_force(fraction: f64, limit: i64) -> (i64, i64) {
        let mut best = (0i64, 1i64);
        let mut best_error = f64::INFINITY;
        for denominator in 1..=limit {
            let numerator = (fraction * denominator as f64).round() as i64;
            let error = (fraction - numerator as f64 / denominator as f64).abs();
            if error < best_error - 1e-15 {
                best_error = error;
                best = (numerator, denominator);
            }
        }
        best
    }
    for max_digits in 1..=3 {
        let limit = 10i64.pow(max_digits as u32) - 1;
        for step in 0..=100 {
            let fraction = f64::from(step) / 100.0;
            let got = numeric::best_fraction(fraction, max_digits, None);
            let expected = brute_force(fraction, limit);
            let got_err = (fraction - got.0 as f64 / got.1 as f64).abs();
            let exp_err = (fraction - expected.0 as f64 / expected.1 as f64).abs();
            assert!(
                got.1 <= limit && (got_err - exp_err).abs() <= 1e-14,
                "fraction={fraction}, max_digits={max_digits}, got={got:?}, expected={expected:?}"
            );
        }
    }
    let pi_approx = numeric::best_fraction(std::f64::consts::PI - 3.0, 6, None);
    let pi_err = ((std::f64::consts::PI - 3.0) - pi_approx.0 as f64 / pi_approx.1 as f64).abs();
    assert!(pi_approx.1 <= 999_999);
    assert!(pi_err < 1e-11, "got {pi_approx:?} with err {pi_err}");
}
