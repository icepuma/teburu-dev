//! Integration tests for the canonical JSON parser, value model, and writer.

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;

use teburu_wire::json::{
    self, JsonError, JsonErrorKind, JsonLimits, JsonNumber, JsonNumberError, JsonValue, parse,
    parse_bytes, to_canonical_string, write_canonical,
};
use teburu_wire::limits;

fn parse_default(input: &str) -> JsonValue {
    match parse(input, &JsonLimits::DEFAULT) {
        Ok(value) => value,
        Err(error) => panic!("expected valid JSON for {input:?}, got {error}"),
    }
}

fn parse_error(input: &str, limits: &JsonLimits) -> JsonError {
    match parse(input, limits) {
        Ok(value) => panic!("expected parse error for {input:?}, got {value:?}"),
        Err(error) => error,
    }
}

fn parse_default_error(input: &str) -> JsonError {
    parse_error(input, &JsonLimits::DEFAULT)
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() % upper as u64) as usize
        }
    }
}

#[test]
fn parses_scalars_and_empty_containers() {
    assert_eq!(parse_default("null"), JsonValue::Null);
    assert_eq!(parse_default("true"), JsonValue::Bool(true));
    assert_eq!(parse_default("false"), JsonValue::Bool(false));
    assert_eq!(
        parse_default(r#""hello""#),
        JsonValue::String("hello".to_owned())
    );
    assert_eq!(parse_default("[]"), JsonValue::Array(Vec::new()));
    assert_eq!(parse_default("{}"), JsonValue::Object(BTreeMap::new()));
    assert_eq!(parse_default("   \t\r\n 1 \n\t "), parse_default("1"));

    assert!(parse_default("null").is_null());
    assert_eq!(parse_default("true").as_bool(), Some(true));
    assert_eq!(parse_default("false").as_bool(), Some(false));
    assert_eq!(parse_default("1").as_bool(), None);
    assert_eq!(
        parse_default("1.5").as_f64().map(f64::to_bits),
        Some(1.5_f64.to_bits())
    );
    assert_eq!(parse_default(r#""x""#).as_str(), Some("x"));
    assert_eq!(
        parse_default("[1,2]").as_array().map(<[JsonValue]>::len),
        Some(2)
    );
    let object = parse_default(r#"{"a":1}"#);
    assert_eq!(object.as_object().map(BTreeMap::len), Some(1));
    assert_eq!(
        object
            .get("a")
            .and_then(JsonValue::as_f64)
            .map(f64::to_bits),
        Some(1.0_f64.to_bits())
    );
    assert!(object.get("missing").is_none());
    assert!(parse_default("null").as_object().is_none());
    assert_eq!(JsonValue::default(), JsonValue::Null);
}

#[test]
fn canonical_golden_objects_and_arrays() {
    let input = r#"{"b":1,"a":[true,null,"x",{"z":0,"y":-2.5}],"empty":{},"arr":[]}"#;
    let expected = r#"{"a":[true,null,"x",{"y":-2.5,"z":0}],"arr":[],"b":1,"empty":{}}"#;
    let value = parse_default(input);
    assert_eq!(value.to_canonical_string(), expected);
    assert_eq!(to_canonical_string(&value), expected);

    let reordered = r#" { "arr" : [ ] , "empty" : { } , "a" : [ true , null , "x" , { "y" : -2.5 , "z" : 0 } ] , "b" : 1.0 } "#;
    assert_eq!(parse_default(reordered).to_canonical_string(), expected);
    assert_eq!(parse_default(expected).to_canonical_string(), expected);

    let map = parse_default(r#"{"é":1,"z":2,"a":3,"":4,"Z":5}"#);
    assert_eq!(
        map.to_canonical_string(),
        "{\"\":4,\"Z\":5,\"a\":3,\"z\":2,\"é\":1}"
    );
}

#[test]
fn canonical_string_escaping_golden() {
    let input = r#""\"\\\/\b\f\n\r\t\u0000\u0001\u001f\u007f\u00e9\ud83d\ude00""#;
    let value = parse_default(input);
    let expected = "\"\\\"\\\\/\\b\\f\\n\\r\\t\\u0000\\u0001\\u001f\u{7f}é😀\"";
    assert_eq!(value.to_canonical_string(), expected);
    assert_eq!(parse_default(expected), value);
    assert!(!value.to_canonical_string().contains('\n'));

    let mut controls = String::new();
    for code in 0u32..=0x1F {
        let ch = char::from_u32(code).expect("control code point");
        controls.push(ch);
    }
    controls.push_str("\"\\/é😀\u{7f}");
    let value = JsonValue::String(controls.clone());
    let canonical = value.to_canonical_string();
    assert_eq!(
        canonical,
        "\"\\u0000\\u0001\\u0002\\u0003\\u0004\\u0005\\u0006\\u0007\\b\\t\\n\\u000b\\f\\r\\u000e\\u000f\\u0010\\u0011\\u0012\\u0013\\u0014\\u0015\\u0016\\u0017\\u0018\\u0019\\u001a\\u001b\\u001c\\u001d\\u001e\\u001f\\\"\\\\/é😀\u{7f}\""
    );
    assert_eq!(parse_default(&canonical), value);
    for byte in canonical.bytes() {
        assert_ne!(byte, b'\n');
        assert_ne!(byte, b'\r');
    }
}

#[test]
fn unicode_escapes_and_surrogates() {
    assert_eq!(
        parse_default(r#""\u0041""#),
        JsonValue::String("A".to_owned())
    );
    assert_eq!(
        parse_default(r#""\u00e9""#),
        JsonValue::String("é".to_owned())
    );
    assert_eq!(
        parse_default(r#""\uD83D\uDE00""#),
        JsonValue::String("😀".to_owned())
    );
    assert_eq!(
        parse_default(r#""\ud83d\ude00""#),
        JsonValue::String("😀".to_owned())
    );
    assert_eq!(parse_default(r#""\/""#), JsonValue::String("/".to_owned()));
    assert_eq!(
        parse_default(r#""\u0000""#),
        JsonValue::String("\0".to_owned())
    );

    let high_without_low = parse_default_error(r#""\ud83d""#);
    assert_eq!(high_without_low.kind(), JsonErrorKind::UnpairedSurrogate);
    let high_with_plain = parse_default_error(r#""\ud83dA""#);
    assert_eq!(high_with_plain.kind(), JsonErrorKind::UnpairedSurrogate);
    let low_alone = parse_default_error(r#""\ude00""#);
    assert_eq!(low_alone.kind(), JsonErrorKind::UnpairedSurrogate);
    let high_then_high = parse_default_error(r#""\ud83d\ud83d""#);
    assert_eq!(high_then_high.kind(), JsonErrorKind::UnpairedSurrogate);
    let high_then_ascii_escape = parse_default_error(r#""\ud83d\u0041""#);
    assert_eq!(
        high_then_ascii_escape.kind(),
        JsonErrorKind::UnpairedSurrogate
    );
}

#[test]
fn number_formatting_golden() {
    let cases = [
        ("0", "0"),
        ("-0", "0"),
        ("-0.0", "0"),
        ("0e999", "0"),
        ("1", "1"),
        ("1.0", "1"),
        ("-1.0", "-1"),
        ("1.5", "1.5"),
        ("-1.5", "-1.5"),
        ("1e0", "1"),
        ("1E+2", "100"),
        ("1e2", "100"),
        ("1.2300", "1.23"),
        ("0.1", "0.1"),
        ("0.000001", "0.000001"),
        ("1e-6", "0.000001"),
        ("1e-5", "0.00001"),
        ("1e-7", "1e-7"),
        ("-1e-7", "-1e-7"),
        ("1e20", "100000000000000000000"),
        ("1e21", "1e21"),
        ("100.5", "100.5"),
        ("1234567890123456", "1234567890123456"),
        ("1.2345678901234567", "1.2345678901234567"),
        ("1.7976931348623157e308", "1.7976931348623157e308"),
        ("5e-324", "5e-324"),
        ("-5e-324", "-5e-324"),
        ("2.2250738585072014e-308", "2.2250738585072014e-308"),
    ];
    for (input, expected) in cases {
        let value = parse_default(input);
        assert_eq!(value.to_canonical_string(), expected, "input {input}");
        let reparsed = parse_default(expected);
        assert_eq!(reparsed, value, "input {input}");
    }
}

#[test]
fn json_number_construction_equality_and_ordering() {
    let zero = JsonNumber::ZERO;
    let negative_zero = JsonNumber::new(-0.0).expect("finite");
    assert_eq!(zero, negative_zero);
    assert_eq!(zero.as_f64().to_bits(), 0.0_f64.to_bits());
    assert_eq!(negative_zero.as_f64().to_bits(), 0.0_f64.to_bits());

    let mut first = DefaultHasher::new();
    zero.hash(&mut first);
    let mut second = DefaultHasher::new();
    negative_zero.hash(&mut second);
    assert_eq!(first.finish(), second.finish());

    let one = JsonNumber::new(1.0).expect("finite");
    let two = JsonNumber::new(2.0).expect("finite");
    assert!(one < two);
    assert!(one != two);
    assert_eq!(JsonNumber::from(42i32).as_f64(), 42.0);
    assert_eq!(JsonNumber::from(42u32).as_f64(), 42.0);
    assert_eq!(f64::from(one), 1.0);
    assert_eq!(JsonNumber::try_from(3.5).expect("finite").as_f64(), 3.5);
    assert_eq!(negative_zero.to_string(), "0");
    assert_eq!(one.to_canonical_string(), "1");

    assert_eq!(
        JsonNumber::new(f64::NAN).err(),
        Some(JsonNumberError::NonFinite)
    );
    assert_eq!(
        JsonNumber::new(f64::INFINITY).err(),
        Some(JsonNumberError::NonFinite)
    );
    assert_eq!(
        JsonNumber::new(f64::NEG_INFINITY).err(),
        Some(JsonNumberError::NonFinite)
    );
    assert_eq!(
        JsonValue::number(f64::NAN).err(),
        Some(JsonNumberError::NonFinite)
    );
    assert!(JsonNumberError::NonFinite.to_string().contains("finite"));
}

#[test]
fn float_roundtrip_bits_property() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0usize;
    while checked < 20_000 {
        let raw = f64::from_bits(rng.next_u64());
        if !raw.is_finite() {
            continue;
        }
        checked += 1;
        let number = JsonNumber::new(raw).expect("finite");
        let normalized = number.as_f64();
        let canonical = number.to_string();
        let token = canonical.as_str();
        assert!(!token.contains('E'));
        assert!(!token.contains('+'));
        assert!(!token.contains(".0") || token.matches('.').count() == 1);
        let parsed_token: f64 = token.parse().expect("canonical number parses");
        assert_eq!(
            parsed_token.to_bits(),
            normalized.to_bits(),
            "token {token} for {raw:?}"
        );
        let value = parse_default(token);
        let reparsed = value.as_number().expect("number");
        assert_eq!(reparsed.as_f64().to_bits(), normalized.to_bits());
        assert_eq!(value.to_canonical_string(), canonical);
        // Idempotent canonical form.
        let recanonical = parse_default(&canonical).to_canonical_string();
        assert_eq!(recanonical, canonical);
    }
}

#[test]
fn number_rejections() {
    for input in [
        "+1",
        "01",
        "-01",
        "00",
        "1.",
        ".5",
        "1e",
        "1e+",
        "1e-",
        "-",
        "-.5",
        "--1",
        "0x10",
        "1_000",
        "NaN",
        "Infinity",
        "-Infinity",
    ] {
        assert_eq!(
            parse_error(input, &JsonLimits::DEFAULT),
            parse_default_error(input),
            "input {input}"
        );
        assert!(parse(input, &JsonLimits::DEFAULT).is_err(), "input {input}");
    }

    let cases = [
        ("01", JsonErrorKind::InvalidNumber),
        ("-01", JsonErrorKind::InvalidNumber),
        ("1.", JsonErrorKind::InvalidNumber),
        ("1e", JsonErrorKind::InvalidNumber),
        ("1e+", JsonErrorKind::InvalidNumber),
        ("000", JsonErrorKind::InvalidNumber),
        ("-", JsonErrorKind::UnexpectedEnd),
        ("1e400", JsonErrorKind::NumberOutOfRange),
        ("-1e400", JsonErrorKind::NumberOutOfRange),
        ("1e-400", JsonErrorKind::NumberOutOfRange),
    ];
    for (input, expected) in cases {
        assert_eq!(parse_default_error(input).kind(), expected, "input {input}");
    }
}

#[test]
fn duplicate_keys_and_trailing_data_errors() {
    let duplicate = parse_default_error(r#"{"a":1,"a":2}"#);
    assert_eq!(duplicate.kind(), JsonErrorKind::DuplicateObjectKey);

    let nested_duplicate = parse_default_error("{\n  \"a\": 1,\n  \"a\": 2\n}");
    assert_eq!(nested_duplicate.kind(), JsonErrorKind::DuplicateObjectKey);
    assert_eq!(nested_duplicate.line(), 3);
    assert_eq!(nested_duplicate.column(), 3);
    assert_eq!(nested_duplicate.offset(), 14);

    let trailing = parse_default_error("{} x");
    assert_eq!(trailing.kind(), JsonErrorKind::TrailingData);
    assert_eq!(trailing.offset(), 3);
    assert_eq!(trailing.line(), 1);
    assert_eq!(trailing.column(), 4);

    for input in ["{}[]", "1 2", "true false", "null null"] {
        assert_eq!(
            parse_default_error(input).kind(),
            JsonErrorKind::TrailingData
        );
    }
    assert_eq!(
        parse_default("  {}\r\n\t "),
        JsonValue::Object(BTreeMap::new())
    );
}

#[test]
fn parser_error_locations_and_kinds() {
    let empty = parse_default_error("");
    assert_eq!(empty.kind(), JsonErrorKind::UnexpectedEnd);
    assert_eq!((empty.offset(), empty.line(), empty.column()), (0, 1, 1));

    let whitespace = parse_default_error(" \n\t");
    assert_eq!(whitespace.kind(), JsonErrorKind::UnexpectedEnd);
    assert_eq!(
        (whitespace.offset(), whitespace.line(), whitespace.column()),
        (3, 2, 2)
    );

    let array_trailing_comma = parse_default_error("[1,]");
    assert_eq!(
        array_trailing_comma.kind(),
        JsonErrorKind::UnexpectedCharacter(']')
    );
    assert_eq!(
        (
            array_trailing_comma.offset(),
            array_trailing_comma.line(),
            array_trailing_comma.column()
        ),
        (3, 1, 4)
    );

    let object_trailing_comma = parse_default_error(r#"{"a":1,}"#);
    assert_eq!(
        object_trailing_comma.kind(),
        JsonErrorKind::UnexpectedCharacter('}')
    );
    assert_eq!(object_trailing_comma.offset(), 7);

    let missing_value = parse_default_error(r#"{"a":}"#);
    assert_eq!(
        missing_value.kind(),
        JsonErrorKind::UnexpectedCharacter('}')
    );

    let missing_colon = parse_default_error(r#"{"a" 1}"#);
    assert_eq!(
        missing_colon.kind(),
        JsonErrorKind::UnexpectedCharacter('1')
    );

    let raw_control = parse_default_error("\"a\nb\"");
    assert_eq!(raw_control.kind(), JsonErrorKind::UnescapedControlCharacter);
    assert_eq!(
        (
            raw_control.offset(),
            raw_control.line(),
            raw_control.column()
        ),
        (2, 1, 3)
    );

    let invalid_escape = parse_default_error(r#""\x""#);
    assert_eq!(invalid_escape.kind(), JsonErrorKind::InvalidEscape);
    assert_eq!(invalid_escape.offset(), 1);

    let invalid_unicode = parse_default_error(r#""\u12G4""#);
    assert_eq!(invalid_unicode.kind(), JsonErrorKind::InvalidUnicodeEscape);
    assert_eq!(invalid_unicode.offset(), 5);

    let truncated_unicode = parse_default_error(r#""\u12"#);
    assert_eq!(truncated_unicode.kind(), JsonErrorKind::UnexpectedEnd);
    let short_unicode = parse_default_error(r#""\u12""#);
    assert_eq!(short_unicode.kind(), JsonErrorKind::InvalidUnicodeEscape);

    let unterminated_string = parse_default_error(r#""abc"#);
    assert_eq!(unterminated_string.kind(), JsonErrorKind::UnexpectedEnd);

    let unterminated_array = parse_default_error("[1, 2");
    assert_eq!(unterminated_array.kind(), JsonErrorKind::UnexpectedEnd);

    let bad_literal_end = parse_default_error("tru");
    assert_eq!(bad_literal_end.kind(), JsonErrorKind::UnexpectedEnd);
    let bad_literal_char = parse_default_error("trux");
    assert_eq!(
        bad_literal_char.kind(),
        JsonErrorKind::UnexpectedCharacter('x')
    );
    assert_eq!(bad_literal_char.offset(), 3);

    let multiline = parse_default_error("[\n 1,\n ?]");
    assert_eq!(multiline.kind(), JsonErrorKind::UnexpectedCharacter('?'));
    assert_eq!((multiline.line(), multiline.column()), (3, 2));
    assert!(multiline.to_string().contains("line 3"));
    let _: &dyn std::error::Error = &multiline;

    let invalid_utf8 = parse_bytes(b"\"\xff\"", &JsonLimits::DEFAULT);
    let invalid_utf8 = match invalid_utf8 {
        Ok(value) => panic!("expected invalid UTF-8 error, got {value:?}"),
        Err(error) => error,
    };
    assert_eq!(invalid_utf8.kind(), JsonErrorKind::InvalidUtf8);
    assert_eq!(invalid_utf8.offset(), 1);
}

#[test]
fn limits_are_enforced() {
    let tiny_input = JsonLimits {
        max_input_bytes: 2,
        ..JsonLimits::DEFAULT
    };
    assert_eq!(
        parse_error("[1]", &tiny_input).kind(),
        JsonErrorKind::InputTooLarge { limit: 2 }
    );
    assert!(
        parse(
            "[1]",
            &JsonLimits {
                max_input_bytes: 3,
                ..JsonLimits::DEFAULT
            }
        )
        .is_ok()
    );
    assert_eq!(
        parse_bytes(b"[1]", &tiny_input).err().map(|e| e.kind()),
        Some(JsonErrorKind::InputTooLarge { limit: 2 })
    );

    let depth_two = JsonLimits {
        max_depth: 2,
        ..JsonLimits::DEFAULT
    };
    assert!(parse("[[[0]]]", &depth_two).is_err());
    assert_eq!(
        parse_error("[[[0]]]", &depth_two).kind(),
        JsonErrorKind::DepthLimitExceeded { limit: 2 }
    );
    assert!(parse("[[0]]", &depth_two).is_ok());
    assert!(parse(r#"{"a":{"b":1}}"#, &depth_two).is_ok());
    assert!(parse(r#"{"a":{"b":{"c":1}}}"#, &depth_two).is_err());

    let depth_zero = JsonLimits {
        max_depth: 0,
        ..JsonLimits::DEFAULT
    };
    assert!(parse("1", &depth_zero).is_ok());
    assert_eq!(
        parse_error("[]", &depth_zero).kind(),
        JsonErrorKind::DepthLimitExceeded { limit: 0 }
    );
    assert_eq!(
        parse_error("{}", &depth_zero).kind(),
        JsonErrorKind::DepthLimitExceeded { limit: 0 }
    );

    let depth_one = JsonLimits {
        max_depth: 1,
        ..JsonLimits::DEFAULT
    };
    assert!(parse("[1,2]", &depth_one).is_ok());
    assert!(parse("[1,2,{}]", &depth_one).is_err());
    assert!(parse(r#"[{"a":1}]"#, &depth_one).is_err());

    let unlimited_depth = JsonLimits {
        max_depth: usize::MAX,
        ..JsonLimits::DEFAULT
    };
    let depth_ceiling = JsonLimits::MAX_DEPTH_CEILING;
    let at_ceiling = format!(
        "{}0{}",
        "[".repeat(depth_ceiling),
        "]".repeat(depth_ceiling)
    );
    assert!(parse(&at_ceiling, &unlimited_depth).is_ok());
    let over_ceiling = format!(
        "{}0{}",
        "[".repeat(depth_ceiling + 1),
        "]".repeat(depth_ceiling + 1)
    );
    assert_eq!(
        parse_error(&over_ceiling, &unlimited_depth).kind(),
        JsonErrorKind::DepthLimitExceeded {
            limit: depth_ceiling
        }
    );

    let string_limit = JsonLimits {
        max_string_bytes: 3,
        ..JsonLimits::DEFAULT
    };
    assert_eq!(
        parse_error(r#""abcd""#, &string_limit).kind(),
        JsonErrorKind::StringTooLong { limit: 3 }
    );
    assert!(parse(r#""abc""#, &string_limit).is_ok());
    assert!(parse(r#""\u0041\u0042\u0043""#, &string_limit).is_ok());
    assert_eq!(
        parse_error(
            r#""é""#,
            &JsonLimits {
                max_string_bytes: 1,
                ..JsonLimits::DEFAULT
            }
        )
        .kind(),
        JsonErrorKind::StringTooLong { limit: 1 }
    );
    assert!(
        parse(
            r#""é""#,
            &JsonLimits {
                max_string_bytes: 2,
                ..JsonLimits::DEFAULT
            }
        )
        .is_ok()
    );
    assert_eq!(
        parse_error(r#"{"abcd":1}"#, &string_limit).kind(),
        JsonErrorKind::StringTooLong { limit: 3 }
    );

    let array_limit = JsonLimits {
        max_array_items: 1,
        ..JsonLimits::DEFAULT
    };
    assert_eq!(
        parse_error("[1,2]", &array_limit).kind(),
        JsonErrorKind::ArrayTooLong { limit: 1 }
    );
    assert!(parse("[1]", &array_limit).is_ok());
    assert!(parse("[]", &array_limit).is_ok());
    let zero_arrays = JsonLimits {
        max_array_items: 0,
        ..JsonLimits::DEFAULT
    };
    assert!(parse("[]", &zero_arrays).is_ok());
    assert_eq!(
        parse_error("[1]", &zero_arrays).kind(),
        JsonErrorKind::ArrayTooLong { limit: 0 }
    );

    let object_limit = JsonLimits {
        max_object_members: 1,
        ..JsonLimits::DEFAULT
    };
    assert_eq!(
        parse_error(r#"{"a":1,"b":2}"#, &object_limit).kind(),
        JsonErrorKind::ObjectTooManyMembers { limit: 1 }
    );
    assert!(parse(r#"{"a":1}"#, &object_limit).is_ok());
    assert!(parse("{}", &object_limit).is_ok());
    let zero_objects = JsonLimits {
        max_object_members: 0,
        ..JsonLimits::DEFAULT
    };
    assert!(parse("{}", &zero_objects).is_ok());
    assert_eq!(
        parse_error(r#"{"a":1}"#, &zero_objects).kind(),
        JsonErrorKind::ObjectTooManyMembers { limit: 0 }
    );

    let number_limit = JsonLimits {
        max_number_bytes: 4,
        ..JsonLimits::DEFAULT
    };
    assert_eq!(
        parse_error("12345", &number_limit).kind(),
        JsonErrorKind::NumberTooLong { limit: 4 }
    );
    assert!(parse("1234", &number_limit).is_ok());
    assert_eq!(
        parse_error("1.234", &number_limit).kind(),
        JsonErrorKind::NumberTooLong { limit: 4 }
    );
}

#[test]
fn writer_matches_string_and_buffers_large_output() {
    let mut map = BTreeMap::new();
    map.insert("long".to_owned(), JsonValue::String("a".repeat(5000)));
    map.insert(
        "escapes".to_owned(),
        JsonValue::String("\u{0}\u{1}\"\\\n\r\t".repeat(300)),
    );
    map.insert(
        "numbers".to_owned(),
        JsonValue::Array(vec![
            JsonValue::Number(JsonNumber::new(0.1).expect("finite")),
            JsonValue::Number(JsonNumber::new(1e21).expect("finite")),
            JsonValue::Number(JsonNumber::new(5e-324).expect("finite")),
        ]),
    );
    let value = JsonValue::Object(map);
    let mut written = Vec::new();
    write_canonical(&value, &mut written).expect("write to vec");
    assert_eq!(written, value.to_canonical_string().into_bytes());
    assert_eq!(
        parse_bytes(&written, &JsonLimits::DEFAULT).expect("reparse"),
        value
    );

    struct FailingWriter {
        remaining: usize,
    }
    impl io::Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.remaining == 0 {
                return Err(io::Error::other("full"));
            }
            let count = buf.len().min(self.remaining);
            self.remaining -= count;
            Ok(count)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut failing = FailingWriter { remaining: 10 };
    assert!(value.write_canonical(&mut failing).is_err());
}

#[test]
fn conversions_and_limits_constants() {
    assert_eq!(JsonValue::from(true), JsonValue::Bool(true));
    assert_eq!(JsonValue::from("x"), JsonValue::String("x".to_owned()));
    assert_eq!(
        JsonValue::from("x".to_owned()),
        JsonValue::String("x".to_owned())
    );
    assert_eq!(JsonValue::from(7i32), parse_default("7"));
    assert_eq!(JsonValue::from(7u32), parse_default("7"));
    assert_eq!(
        JsonValue::from(vec![JsonValue::Null]),
        parse_default("[null]")
    );
    let mut map = BTreeMap::new();
    map.insert("k".to_owned(), JsonValue::Null);
    assert_eq!(JsonValue::from(map.clone()), JsonValue::Object(map));
    assert_eq!(
        JsonValue::from(JsonNumber::new(1.5).expect("finite")),
        parse_default("1.5")
    );
    assert_eq!(JsonValue::number(2.0).expect("finite"), parse_default("2"));
    assert_eq!(limits::JSON, JsonLimits::DEFAULT);
    assert_eq!(JsonLimits::default(), JsonLimits::DEFAULT);
    assert_eq!(
        json::parse("1", &limits::JSON).expect("parse"),
        parse_default("1")
    );
}

fn random_string(rng: &mut Rng) -> String {
    let pool = [
        'a', 'b', 'Z', '0', ' ', '"', '\\', '/', '\n', '\r', '\t', '\u{0}', '\u{1f}', '\u{7f}',
        'é', '日', '😀',
    ];
    let len = rng.below(8);
    let mut output = String::new();
    for _ in 0..len {
        let index = rng.below(pool.len());
        if let Some(ch) = pool.get(index) {
            output.push(*ch);
        }
    }
    output
}

fn random_value(rng: &mut Rng, depth: usize) -> JsonValue {
    let choice = rng.below(if depth >= 4 { 4 } else { 6 });
    match choice {
        0 => JsonValue::Null,
        1 => JsonValue::Bool(rng.below(2) == 0),
        2 => loop {
            let raw = f64::from_bits(rng.next_u64());
            if let Ok(number) = JsonNumber::new(raw) {
                return JsonValue::Number(number);
            }
        },
        3 => JsonValue::String(random_string(rng)),
        4 => {
            let len = rng.below(4);
            let mut items = Vec::new();
            for _ in 0..len {
                items.push(random_value(rng, depth + 1));
            }
            JsonValue::Array(items)
        }
        _ => {
            let len = rng.below(4);
            let mut map = BTreeMap::new();
            for index in 0..len {
                let key = format!("{index}_{}", random_string(rng));
                map.insert(key, random_value(rng, depth + 1));
            }
            JsonValue::Object(map)
        }
    }
}

#[test]
fn random_values_roundtrip_canonically() {
    let mut rng = Rng::new(0xD1B5_4A32_D192_ED03);
    for _ in 0..500 {
        let value = random_value(&mut rng, 0);
        let canonical = value.to_canonical_string();
        assert!(!canonical.as_bytes().contains(&b'\n'));
        assert!(!canonical.as_bytes().contains(&b'\r'));
        let parsed = parse(&canonical, &JsonLimits::DEFAULT).expect("canonical value parses");
        assert_eq!(parsed, value);
        assert_eq!(parsed.to_canonical_string(), canonical);
    }
}

#[test]
fn fuzz_like_mutations_never_panic() {
    let seeds = [
        r#"{"a":[1,2,3],"b":{"c":"x\ny","d":true},"e":null}"#,
        r#"[0,-0.0,1e-7,1e21,5e-324,"\ud83d\ude00","é"]"#,
        r#"{"":[]}"#,
        r#""\"\\\/\b\f\n\r\t\u0041""#,
    ];
    let alphabet = b"{}[],:\"\\/0123456789.eE+-truefalsnul \t\r\n\x00\xff\x80abcdefu";
    let mut rng = Rng::new(0xA5A5_5A5A_1234_5678);
    for _ in 0..3000 {
        let seed = seeds[rng.below(seeds.len())];
        let mut bytes = seed.as_bytes().to_vec();
        let mutations = 1 + rng.below(4);
        for _ in 0..mutations {
            match rng.below(4) {
                0 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    let byte = alphabet[rng.below(alphabet.len())];
                    bytes[index] = byte;
                }
                1 => {
                    let index = rng.below(bytes.len() + 1);
                    let byte = alphabet[rng.below(alphabet.len())];
                    bytes.insert(index, byte);
                }
                2 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    bytes.remove(index);
                }
                _ => {
                    let index = rng.below(bytes.len() + 1);
                    let byte = rng.next_u64() as u8;
                    bytes.insert(index, byte);
                }
            }
        }
        if let Ok(value) = parse_bytes(&bytes, &JsonLimits::DEFAULT) {
            let canonical = value.to_canonical_string();
            let reparsed = parse(&canonical, &JsonLimits::DEFAULT)
                .expect("canonical serialization must parse");
            assert_eq!(reparsed, value);
        }
    }

    for _ in 0..2000 {
        let len = rng.below(48);
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(rng.next_u64() as u8);
        }
        if let Ok(value) = parse_bytes(&bytes, &JsonLimits::DEFAULT) {
            let canonical = value.to_canonical_string();
            assert_eq!(
                parse(&canonical, &JsonLimits::DEFAULT).expect("reparse canonical"),
                value
            );
        }
    }
}
