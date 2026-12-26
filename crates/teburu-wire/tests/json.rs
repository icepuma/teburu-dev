//! Integration tests for the serde_json-backed JSON helpers and canonical writer.

use std::collections::{BTreeMap, HashMap};
use std::io;

use teburu_wire::json::{
    JsonError, JsonLimits, JsonMap, JsonNumber, JsonValue, canonicalize_value, from_slice,
    from_str, parse_bytes, parse_str, to_canonical_string, write_canonical,
};
use teburu_wire::limits;

fn parse_default(input: &str) -> JsonValue {
    match parse_str(input, &JsonLimits::DEFAULT) {
        Ok(value) => value,
        Err(error) => panic!("expected valid JSON for {input:?}, got {error}"),
    }
}

fn parse_error(input: &str, limits: &JsonLimits) -> JsonError {
    match parse_str(input, limits) {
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
    assert_eq!(parse_default("{}"), JsonValue::Object(JsonMap::new()));
    assert_eq!(parse_default("   \t\r\n 1 \n\t "), parse_default("1"));

    assert!(parse_default("null").is_null());
    assert_eq!(parse_default("true").as_bool(), Some(true));
    assert_eq!(parse_default("false").as_bool(), Some(false));
    assert_eq!(parse_default("1").as_bool(), None);
    assert_eq!(parse_default("1.5").as_f64(), Some(1.5));
    assert_eq!(parse_default("7").as_i64(), Some(7));
    assert_eq!(parse_default(r#""x""#).as_str(), Some("x"));
    assert_eq!(parse_default("[1,2]").as_array().map(Vec::len), Some(2));
    let object = parse_default(r#"{"a":1}"#);
    assert_eq!(object.as_object().map(JsonMap::len), Some(1));
    assert_eq!(object.get("a").and_then(JsonValue::as_f64), Some(1.0));
    assert_eq!(object.get("a").and_then(JsonValue::as_i64), Some(1));
    assert!(object.get("missing").is_none());
    assert!(parse_default("null").as_object().is_none());
    assert_eq!(JsonValue::default(), JsonValue::Null);
}

#[test]
fn canonical_golden_objects_and_arrays() {
    let input = r#"{"b":1,"a":[true,null,"x",{"z":0,"y":-2.5}],"empty":{},"arr":[]}"#;
    let expected = r#"{"a":[true,null,"x",{"y":-2.5,"z":0}],"arr":[],"b":1,"empty":{}}"#;
    let value = parse_default(input);
    assert_eq!(to_canonical_string(&value).expect("canonical"), expected);
    assert_eq!(
        serde_json_like_string(&canonicalize_value(&value)),
        expected
    );

    let reordered = r#" { "arr" : [ ] , "empty" : { } , "a" : [ true , null , "x" , { "y" : -2.5 , "z" : 0 } ] , "b" : 1.0 } "#;
    assert_eq!(
        to_canonical_string(&parse_default(reordered)).expect("canonical"),
        r#"{"a":[true,null,"x",{"y":-2.5,"z":0}],"arr":[],"b":1.0,"empty":{}}"#
    );
    assert_eq!(
        to_canonical_string(&parse_default(expected)).expect("canonical"),
        expected
    );

    let map = parse_default(r#"{"é":1,"z":2,"a":3,"":4,"Z":5}"#);
    assert_eq!(
        to_canonical_string(&map).expect("canonical"),
        "{\"\":4,\"Z\":5,\"a\":3,\"z\":2,\"é\":1}"
    );
}

fn serde_json_like_string(value: &JsonValue) -> String {
    let mut output = Vec::new();
    write_canonical(value, &mut output).expect("write canonical value");
    String::from_utf8(output).expect("canonical output is UTF-8")
}

#[test]
fn canonical_generic_serialization_sorts_map_keys() {
    let mut map = HashMap::new();
    map.insert("b", 2);
    map.insert("a", 1);
    map.insert("c", 3);
    assert_eq!(
        to_canonical_string(&map).expect("canonical map"),
        r#"{"a":1,"b":2,"c":3}"#
    );

    assert_eq!(
        to_canonical_string(&(1, "x", true)).expect("tuple"),
        r#"[1,"x",true]"#
    );
    assert_eq!(
        to_canonical_string(&Option::<u32>::None).expect("none"),
        "null"
    );
    assert_eq!(to_canonical_string(&Some(3u32)).expect("some"), "3");
    assert_eq!(to_canonical_string(&Vec::<u8>::new()).expect("empty"), "[]");
}

#[test]
fn duplicate_keys_follow_serde_json_last_value_wins() {
    let value = parse_default(r#"{"a":1,"a":2,"b":3}"#);
    assert_eq!(value.get("a").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(
        to_canonical_string(&value).expect("canonical"),
        r#"{"a":2,"b":3}"#
    );

    let nested = parse_default(r#"{"outer":{"x":1,"x":null}}"#);
    assert_eq!(
        to_canonical_string(&nested).expect("canonical"),
        r#"{"outer":{"x":null}}"#
    );
}

#[test]
fn canonical_string_escaping_golden() {
    let input = r#""\"\\\/\b\f\n\r\t\u0000\u0001\u001f\u007f\u00e9\ud83d\ude00""#;
    let value = parse_default(input);
    let expected = "\"\\\"\\\\/\\b\\f\\n\\r\\t\\u0000\\u0001\\u001f\u{7f}é😀\"";
    assert_eq!(to_canonical_string(&value).expect("canonical"), expected);
    assert_eq!(parse_default(expected), value);
    assert!(!expected.contains('\n'));

    let mut controls = String::new();
    for code in 0u32..=0x1F {
        let ch = char::from_u32(code).expect("control code point");
        controls.push(ch);
    }
    controls.push_str("\"\\/é😀\u{7f}");
    let value = JsonValue::String(controls.clone());
    let canonical = to_canonical_string(&value).expect("canonical");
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

    for input in [
        r#""\ud83d""#,
        r#""\ud83dA""#,
        r#""\ude00""#,
        r#""\ud83d\ud83d""#,
        r#""\ud83d\u0041""#,
    ] {
        assert!(parse_str(input, &JsonLimits::DEFAULT).is_err(), "{input}");
    }
}

#[test]
fn number_formatting_and_finite_roundtrip() {
    let cases = [
        ("0", "0"),
        ("-0", "0"),
        ("-0.0", "0"),
        ("0.0", "0"),
        ("0e999", "0"),
        ("1e-400", "0"),
        ("1", "1"),
        ("1.0", "1.0"),
        ("-1.0", "-1.0"),
        ("1.5", "1.5"),
        ("-1.5", "-1.5"),
        ("1e2", "100.0"),
        ("1.2300", "1.23"),
        ("0.1", "0.1"),
        ("0.000001", "1e-6"),
        ("1e-7", "1e-7"),
        ("1e21", "1e+21"),
        ("100.5", "100.5"),
        ("1234567890123456", "1234567890123456"),
        ("1.2345678901234567", "1.2345678901234567"),
        ("1.7976931348623157e308", "1.7976931348623157e+308"),
        ("5e-324", "5e-324"),
        ("-5e-324", "-5e-324"),
    ];
    for (input, expected) in cases {
        let value = parse_default(input);
        let canonical = to_canonical_string(&value).expect("canonical");
        assert_eq!(canonical, expected, "input {input}");
        let reparsed = parse_default(&canonical);
        assert_eq!(
            to_canonical_string(&reparsed).expect("recanonical"),
            expected,
            "input {input}"
        );
    }

    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0usize;
    while checked < 20_000 {
        let raw = f64::from_bits(rng.next_u64());
        if !raw.is_finite() {
            continue;
        }
        checked += 1;
        let number = JsonNumber::from_f64(raw).expect("finite");
        let value = JsonValue::Number(number);
        let canonical = to_canonical_string(&value).expect("canonical f64");
        let parsed = parse_default(&canonical)
            .as_f64()
            .expect("canonical number parses as f64");
        let expected = if raw == 0.0 { 0.0 } else { raw };
        assert_eq!(parsed.to_bits(), expected.to_bits(), "raw {raw:?}");
        assert_eq!(
            to_canonical_string(&parse_default(&canonical)).expect("recanonical"),
            canonical
        );
    }

    assert!(JsonNumber::from_f64(f64::NAN).is_none());
    assert!(JsonNumber::from_f64(f64::INFINITY).is_none());
    assert!(JsonNumber::from_f64(f64::NEG_INFINITY).is_none());
    assert!(matches!(
        to_canonical_string(&f64::NAN),
        Err(JsonError::NonFiniteNumber)
    ));
    assert!(matches!(
        to_canonical_string(&f64::INFINITY),
        Err(JsonError::NonFiniteNumber)
    ));
    assert!(matches!(
        to_canonical_string(&f64::NEG_INFINITY),
        Err(JsonError::NonFiniteNumber)
    ));
    assert!(matches!(
        to_canonical_string(&(1u8, f64::NAN)),
        Err(JsonError::NonFiniteNumber)
    ));
}

#[test]
fn canonicalize_value_normalizes_zero_recursively() {
    let value = parse_default(r#"{"b":[-0.0,0.0,{"x":-0}],"a":1}"#);
    let canonical = canonicalize_value(&value);
    assert_eq!(
        to_canonical_string(&canonical).expect("canonical"),
        r#"{"a":1,"b":[0,0,{"x":0}]}"#
    );
    assert_eq!(canonical, parse_default(r#"{"a":1,"b":[0,0,{"x":0}]}"#));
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
        "1e400",
        "-1e400",
    ] {
        let error = parse_default_error(input);
        assert!(error.line().is_some(), "input {input}: {error}");
        assert!(error.column().is_some(), "input {input}: {error}");
        assert!(parse_bytes(input.as_bytes(), &JsonLimits::DEFAULT).is_err());
    }
    assert!(matches!(parse_default_error("1e400"), JsonError::Serde(_)));
}

#[test]
fn trailing_data_and_syntax_errors() {
    for input in [
        "{} x",
        "{}[]",
        "1 2",
        "true false",
        "null null",
        "[1,]",
        r#"{"a":1,}"#,
        r#"{"a":}"#,
        r#"{"a" 1}"#,
        "\"a\nb\"",
        r#""\x""#,
        r#""\u12G4""#,
        r#""abc"#,
        "[1, 2",
        "tru",
        "trux",
        "// comment\n1",
        "[1, /* c */ 2]",
    ] {
        let error = parse_default_error(input);
        assert!(error.to_string().len() > 3, "input {input:?}");
        let _: &dyn std::error::Error = &error;
    }

    let multiline = parse_default_error("[\n 1,\n ?]");
    assert_eq!(multiline.line(), Some(3));
    assert!(multiline.column().is_some());
    assert!(multiline.to_string().contains("line 3"));

    let invalid_utf8 = parse_bytes(b"\"\xff\"", &JsonLimits::DEFAULT).expect_err("invalid utf8");
    assert!(matches!(invalid_utf8, JsonError::Serde(_)));
    assert!(invalid_utf8.line().is_some());
}

#[test]
fn limits_are_enforced() {
    let tiny_input = JsonLimits {
        max_input_bytes: 2,
        ..JsonLimits::DEFAULT
    };
    assert!(matches!(
        parse_str("[1]", &tiny_input),
        Err(JsonError::InputTooLarge {
            limit: 2,
            actual: 3
        })
    ));
    assert!(
        parse_str(
            "[1]",
            &JsonLimits {
                max_input_bytes: 3,
                ..JsonLimits::DEFAULT
            }
        )
        .is_ok()
    );
    assert!(matches!(
        parse_bytes(b"[1]", &tiny_input),
        Err(JsonError::InputTooLarge {
            limit: 2,
            actual: 3
        })
    ));

    let depth_two = JsonLimits {
        max_depth: 2,
        ..JsonLimits::DEFAULT
    };
    assert!(matches!(
        parse_str("[[[0]]]", &depth_two),
        Err(JsonError::DepthLimitExceeded { limit: 2, depth: 3 })
    ));
    assert!(parse_str("[[0]]", &depth_two).is_ok());
    assert!(parse_str(r#"{"a":{"b":1}}"#, &depth_two).is_ok());
    assert!(matches!(
        parse_str(r#"{"a":{"b":{"c":1}}}"#, &depth_two),
        Err(JsonError::DepthLimitExceeded { limit: 2, depth: 3 })
    ));

    let depth_zero = JsonLimits {
        max_depth: 0,
        ..JsonLimits::DEFAULT
    };
    assert!(parse_str("1", &depth_zero).is_ok());
    assert!(matches!(
        parse_str("[]", &depth_zero),
        Err(JsonError::DepthLimitExceeded { limit: 0, depth: 1 })
    ));
    assert!(matches!(
        parse_str("{}", &depth_zero),
        Err(JsonError::DepthLimitExceeded { limit: 0, depth: 1 })
    ));

    let depth_one = JsonLimits {
        max_depth: 1,
        ..JsonLimits::DEFAULT
    };
    assert!(parse_str("[1,2]", &depth_one).is_ok());
    assert!(parse_str("[1,2,{}]", &depth_one).is_err());
    assert!(parse_str(r#"[{"a":1}]"#, &depth_one).is_err());

    // serde_json's own recursion limit also fails closed for deeply nested input.
    let deep = format!("{}0{}", "[".repeat(200), "]".repeat(200));
    assert!(parse_str(&deep, &JsonLimits::DEFAULT).is_err());

    assert!(matches!(
        parse_str(
            r#""abc""#,
            &JsonLimits {
                max_input_bytes: 4,
                ..JsonLimits::DEFAULT
            }
        ),
        Err(JsonError::InputTooLarge {
            limit: 4,
            actual: 5
        })
    ));
    assert!(matches!(
        parse_bytes(
            b"[1]",
            &JsonLimits {
                max_input_bytes: 2,
                ..JsonLimits::DEFAULT
            }
        ),
        Err(JsonError::InputTooLarge { .. })
    ));
}

#[test]
fn typed_decode_helpers_and_limits() {
    let mut expected = BTreeMap::new();
    expected.insert("b".to_owned(), 2i64);
    expected.insert("a".to_owned(), 1i64);
    let decoded: BTreeMap<String, i64> =
        from_str(r#"{"a":1,"b":2}"#, &JsonLimits::DEFAULT).expect("typed decode");
    assert_eq!(decoded, expected);

    let numbers: Vec<u32> = from_slice(b"[1,2,3]", &JsonLimits::DEFAULT).expect("typed slice");
    assert_eq!(numbers, vec![1, 2, 3]);

    let mismatch =
        from_str::<u32>(r#""not a number""#, &JsonLimits::DEFAULT).expect_err("type mismatch");
    assert!(matches!(mismatch, JsonError::Serde(_)));

    let too_large = JsonLimits {
        max_input_bytes: 3,
        ..JsonLimits::DEFAULT
    };
    assert!(matches!(
        from_str::<Vec<u32>>("[1,2]", &too_large),
        Err(JsonError::InputTooLarge { .. })
    ));
    assert!(matches!(
        from_slice::<Vec<u32>>(b"[1,2]", &too_large),
        Err(JsonError::InputTooLarge { .. })
    ));
    let too_deep = JsonLimits {
        max_depth: 1,
        ..JsonLimits::DEFAULT
    };
    assert!(matches!(
        from_str::<Vec<Vec<u32>>>("[[1]]", &too_deep),
        Err(JsonError::DepthLimitExceeded { .. })
    ));
}

#[test]
fn writer_matches_string_and_handles_errors() {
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
    let mut map = JsonMap::new();
    map.insert("long".to_owned(), JsonValue::String("a".repeat(5000)));
    map.insert(
        "escapes".to_owned(),
        JsonValue::String("\u{0}\u{1}\"\\\n\r\t".repeat(300)),
    );
    map.insert(
        "numbers".to_owned(),
        JsonValue::Array(vec![
            JsonValue::Number(JsonNumber::from_f64(0.1).expect("finite")),
            JsonValue::Number(JsonNumber::from_f64(1e21).expect("finite")),
            JsonValue::Number(JsonNumber::from_f64(5e-324).expect("finite")),
        ]),
    );
    let value = JsonValue::Object(map);
    let canonical = to_canonical_string(&value).expect("canonical string");
    let mut written = Vec::new();
    write_canonical(&value, &mut written).expect("write to vec");
    assert_eq!(written, canonical.as_bytes());
    assert_eq!(
        parse_bytes(&written, &JsonLimits::DEFAULT).expect("reparse"),
        parse_default(&canonical)
    );

    let mut failing = FailingWriter { remaining: 10 };
    assert!(write_canonical(&value, &mut failing).is_err());
}

#[test]
fn conversions_and_limits_constants() {
    assert_eq!(JsonValue::from(true), JsonValue::Bool(true));
    assert_eq!(JsonValue::from("x"), JsonValue::String("x".to_owned()));
    assert_eq!(
        JsonValue::from(String::from("x")),
        JsonValue::String("x".to_owned())
    );
    assert_eq!(JsonValue::from(7i32), parse_default("7"));
    assert_eq!(JsonValue::from(7u32), parse_default("7"));
    assert_eq!(
        JsonValue::from(vec![JsonValue::Null]),
        parse_default("[null]")
    );
    let mut map = JsonMap::new();
    map.insert("k".to_owned(), JsonValue::Null);
    assert_eq!(JsonValue::from(map.clone()), JsonValue::Object(map));
    assert_eq!(
        JsonValue::from(JsonNumber::from_f64(1.5).expect("finite")),
        parse_default("1.5")
    );
    assert_eq!(limits::JSON, JsonLimits::DEFAULT);
    assert_eq!(JsonLimits::default(), JsonLimits::DEFAULT);
    assert_eq!(
        parse_str("1", &limits::JSON).expect("parse"),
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
            if let Some(number) = JsonNumber::from_f64(raw) {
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
            let mut map = JsonMap::new();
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
        let canonical = to_canonical_string(&value).expect("canonical");
        assert!(!canonical.as_bytes().contains(&b'\n'));
        assert!(!canonical.as_bytes().contains(&b'\r'));
        let parsed = parse_str(&canonical, &JsonLimits::DEFAULT).expect("canonical value parses");
        assert_eq!(parsed, canonicalize_value(&value));
        assert_eq!(
            to_canonical_string(&parsed).expect("recanonical"),
            canonical
        );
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
            let canonical = to_canonical_string(&value).expect("canonical");
            let reparsed = parse_str(&canonical, &JsonLimits::DEFAULT)
                .expect("canonical serialization must parse");
            assert_eq!(reparsed, canonicalize_value(&value));
        }
    }

    for _ in 0..2000 {
        let len = rng.below(48);
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(rng.next_u64() as u8);
        }
        if let Ok(value) = parse_bytes(&bytes, &JsonLimits::DEFAULT) {
            let canonical = to_canonical_string(&value).expect("canonical");
            assert_eq!(
                parse_str(&canonical, &JsonLimits::DEFAULT).expect("reparse canonical"),
                canonicalize_value(&value)
            );
        }
    }
}

#[test]
fn canonical_string_and_integer_parity_with_serde_json() {
    // Every ASCII byte 0x00..=0x7F plus multi-byte UTF-8 must match serde_json escaping.
    let mut all_ascii = String::new();
    for code in 0u8..=0x7f {
        all_ascii.push(char::from(code));
    }
    all_ascii.push_str("é—😀\u{2028}\u{2029}");
    assert_eq!(
        to_canonical_string(&all_ascii).expect("canonical str"),
        serde_json::to_string(&all_ascii).expect("serde str")
    );
    assert_eq!(
        teburu_wire::json::to_canonical_string_exact(&all_ascii).expect("canonical exact str"),
        serde_json::to_string(&all_ascii).expect("serde str")
    );

    // Boundary integers and signed zeros.
    for n in [i64::MIN, -1, 0, 1, i64::MAX] {
        assert_eq!(
            to_canonical_string(&n).expect("i64"),
            serde_json::to_string(&n).expect("serde i64")
        );
    }
    for n in [0u64, 1, u64::MAX] {
        assert_eq!(
            to_canonical_string(&n).expect("u64"),
            serde_json::to_string(&n).expect("serde u64")
        );
    }
    assert_eq!(to_canonical_string(&-0.0f64).expect("-0.0"), "0");
    assert_eq!(
        teburu_wire::json::to_canonical_string_exact(&-0.0f64).expect("exact -0.0"),
        "0.0"
    );
}
