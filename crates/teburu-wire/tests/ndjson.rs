//! Integration tests for the canonical NDJSON reader/writer helpers.

use std::io::{self, BufReader, Cursor, Read, Write};

use teburu_wire::json::{JsonLimits, JsonValue, parse_str};
use teburu_wire::limits;
use teburu_wire::ndjson::{
    NdjsonError, NdjsonLimits, NdjsonReader, NdjsonWriter, decode_all, decode_slice, encode_line,
    encode_lines,
};

fn parse_json(input: &str) -> JsonValue {
    parse_str(input, &JsonLimits::DEFAULT).expect("valid JSON")
}

fn sample_values() -> Vec<JsonValue> {
    vec![
        parse_json(r#"{"b":1,"a":[true,null,"x"]}"#),
        parse_json(r#""line\nbreak\u0000é😀""#),
        parse_json("[]"),
        parse_json("{}"),
        parse_json("3.5e-7"),
        JsonValue::Null,
    ]
}

#[test]
fn encode_and_decode_roundtrip() {
    let values = sample_values();
    let encoded = encode_lines(&values);
    let expected = concat!(
        "{\"a\":[true,null,\"x\"],\"b\":1}\n",
        "\"line\\nbreak\\u0000é😀\"\n",
        "[]\n",
        "{}\n",
        "3.5e-7\n",
        "null\n",
    );
    assert_eq!(String::from_utf8(encoded.clone()).expect("utf8"), expected);
    assert_eq!(
        decode_slice(&encoded, &NdjsonLimits::DEFAULT).expect("decode"),
        values
    );

    let mut writer = NdjsonWriter::new(Vec::new());
    writer.write_values(values.iter()).expect("write");
    writer.flush().expect("flush");
    assert_eq!(writer.get_ref(), &encoded);
    assert_eq!(writer.get_ref().len(), encoded.len());
    let _ = writer.get_mut();
    assert_eq!(writer.into_inner(), encoded);

    let mut single = Vec::new();
    encode_line(&values[0], &mut single).expect("encode line");
    assert_eq!(single, b"{\"a\":[true,null,\"x\"],\"b\":1}\n");

    assert!(
        decode_slice(&[], &NdjsonLimits::DEFAULT)
            .expect("empty")
            .is_empty()
    );
    assert!(encode_lines(&[]).is_empty());
}

#[test]
fn handles_lf_crlf_missing_final_newline_and_tiny_buffers() {
    let lf = "{\"a\":1}\n2\n\"three\"\n";
    let crlf = "{\"a\":1}\r\n2\r\n\"three\"\r\n";
    let no_final_newline = "{\"a\":1}\n2\n\"three\"";
    let expected = vec![
        parse_json(r#"{"a":1}"#),
        parse_json("2"),
        parse_json("\"three\""),
    ];

    for input in [lf, crlf, no_final_newline] {
        assert_eq!(
            decode_slice(input.as_bytes(), &NdjsonLimits::DEFAULT).expect("decode"),
            expected
        );
        for capacity in [1usize, 2, 3, 5, 16] {
            let reader = BufReader::with_capacity(capacity, Cursor::new(input.as_bytes()));
            let decoded = NdjsonReader::new(reader)
                .collect::<Result<Vec<_>, _>>()
                .expect("stream decode");
            assert_eq!(decoded, expected, "capacity {capacity}");
        }
    }

    let crlf_only = "1\r\n\r\n"; // trailing blank line must be rejected
    let error = decode_slice(crlf_only.as_bytes(), &NdjsonLimits::DEFAULT)
        .expect_err("blank line rejected");
    assert_eq!(error.line(), 2);
    assert!(matches!(error, NdjsonError::BlankLine { line: 2 }));

    let values = vec![JsonValue::String("a\nb".to_owned())];
    let encoded = encode_lines(&values);
    assert_eq!(encoded, b"\"a\\nb\"\n");
    assert_eq!(
        decode_slice(&encoded, &NdjsonLimits::DEFAULT).expect("decode"),
        values
    );
}

#[test]
fn rejects_blank_lines_with_line_numbers() {
    for (input, expected_line) in [
        ("\n", 1usize),
        ("\r\n", 1),
        ("   \n", 1),
        ("\t\r\n", 1),
        ("1\n\n2\n", 2),
        ("1\r\n   \r\n2\r\n", 2),
        ("1\n2\n\t \n", 3),
    ] {
        let error = decode_slice(input.as_bytes(), &NdjsonLimits::DEFAULT)
            .expect_err("blank line must fail");
        assert!(
            matches!(error, NdjsonError::BlankLine { .. }),
            "input {input:?}"
        );
        assert_eq!(error.line(), expected_line, "input {input:?}");
        assert!(error.to_string().contains(&format!("line {expected_line}")));
    }
}

#[test]
fn rejects_invalid_json_with_line_numbers() {
    let input = "1\n{\"a\":}\n3\n";
    let error = decode_slice(input.as_bytes(), &NdjsonLimits::DEFAULT).expect_err("invalid");
    match &error {
        NdjsonError::InvalidJson { line, source } => {
            assert_eq!(*line, 2);
            assert_eq!(source.line(), Some(1));
            assert!(source.column().is_some());
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(error.line(), 2);
    assert!(error.to_string().contains("line 2"));
    let _: &dyn std::error::Error = &error;

    let invalid_utf8 = [b'1', b'\n', 0xFF, b'\n'];
    let error = decode_slice(&invalid_utf8, &NdjsonLimits::DEFAULT).expect_err("bad utf8");
    assert_eq!(error.line(), 2);
    match &error {
        NdjsonError::InvalidJson { source, .. } => {
            assert!(matches!(source, teburu_wire::JsonError::Serde(_)));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    // A later valid line is never reached after the first error.
    let mut reader = NdjsonReader::new(Cursor::new(b"bad\n1\n".as_slice()));
    assert!(matches!(
        reader.next(),
        Some(Err(NdjsonError::InvalidJson { line: 1, .. }))
    ));
    assert!(reader.next().is_none());
    assert!(reader.next().is_none());
}

#[test]
fn enforces_line_length_limits() {
    let limits = NdjsonLimits {
        max_line_bytes: 5,
        json: JsonLimits::DEFAULT,
    };
    assert_eq!(
        decode_slice(b"12345\n", &limits).expect("exact limit"),
        vec![parse_json("12345")]
    );
    assert_eq!(
        decode_slice(b"12345\r\n", &limits).expect("exact limit crlf"),
        vec![parse_json("12345")]
    );
    for (input, expected_line) in [
        ("123456\n", 1usize),
        ("123456\r\n", 1),
        ("123456", 1),
        ("1\n123456\n", 2),
        ("1\r\n123456\r\n2", 2),
    ] {
        let error = decode_slice(input.as_bytes(), &limits).expect_err("oversized line must fail");
        match error {
            NdjsonError::LineTooLong { line, limit } => {
                assert_eq!(line, expected_line, "input {input:?}");
                assert_eq!(limit, 5);
            }
            other => panic!("unexpected error for {input:?}: {other:?}"),
        }
    }

    let tiny_reader = BufReader::with_capacity(1, Cursor::new(b"1234567890".as_slice()));
    let error = NdjsonReader::with_limits(tiny_reader, limits)
        .next()
        .expect("one item")
        .expect_err("oversized");
    assert!(matches!(
        error,
        NdjsonError::LineTooLong { line: 1, limit: 5 }
    ));

    for capacity in [1usize, 2, 3, 4, 6] {
        let reader = BufReader::with_capacity(capacity, Cursor::new(b"12345\r\n".as_slice()));
        let value = NdjsonReader::with_limits(reader, limits)
            .next()
            .expect("one item")
            .expect("exact limit across chunk boundary");
        assert_eq!(value, parse_json("12345"));
    }
    assert_eq!(
        decode_slice(b"12345", &limits).expect("final line at exact limit"),
        vec![parse_json("12345")]
    );
    assert!(matches!(
        decode_slice(b"12345\r", &limits).expect_err("lone CR counts toward the line"),
        NdjsonError::LineTooLong { line: 1, limit: 5 }
    ));

    let max_line = NdjsonLimits {
        max_line_bytes: usize::MAX,
        json: JsonLimits {
            max_input_bytes: 3,
            ..JsonLimits::DEFAULT
        },
    };
    let error = decode_slice(b"[1,2]\n", &max_line).expect_err("json input limit applies");
    assert!(matches!(error, NdjsonError::InvalidJson { line: 1, .. }));
}

#[test]
fn streaming_reader_api_and_io_errors() {
    let mut reader = NdjsonReader::new(Cursor::new(b"1\n2\n".as_slice()));
    assert_eq!(reader.read_value().expect("read"), Some(parse_json("1")));
    assert_eq!(reader.read_value().expect("read"), Some(parse_json("2")));
    assert_eq!(reader.read_value().expect("eof"), None);
    assert_eq!(reader.read_value().expect("eof again"), None);
    assert_eq!(reader.get_ref().position(), 4);
    let _ = reader.get_mut();
    assert_eq!(reader.into_inner().position(), 4);

    struct FailingReader {
        data: Vec<u8>,
        pos: usize,
        fail_at: usize,
        interrupted_once: bool,
    }

    impl Read for FailingReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let available = io::BufRead::fill_buf(self)?;
            let count = available.len().min(buf.len());
            buf[..count].copy_from_slice(&available[..count]);
            io::BufRead::consume(self, count);
            Ok(count)
        }
    }

    impl io::BufRead for FailingReader {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if !self.interrupted_once {
                self.interrupted_once = true;
                return Err(io::Error::new(io::ErrorKind::Interrupted, "retry"));
            }
            if self.pos >= self.fail_at {
                return Err(io::Error::other("boom"));
            }
            let end = self.fail_at.min(self.data.len());
            Ok(self.data.get(self.pos..end).unwrap_or(&[]))
        }

        fn consume(&mut self, amount: usize) {
            self.pos = self.pos.saturating_add(amount).min(self.data.len());
        }
    }

    let mut failing = NdjsonReader::new(FailingReader {
        data: b"1\n2\n3\n".to_vec(),
        pos: 0,
        fail_at: 2,
        interrupted_once: false,
    });
    assert_eq!(
        failing.read_value().expect("first line"),
        Some(parse_json("1"))
    );
    let error = failing.read_value().expect_err("io failure");
    match &error {
        NdjsonError::Io { line, source } => {
            assert_eq!(*line, 2);
            assert_eq!(source.kind(), io::ErrorKind::Other);
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(error.line(), 2);
    assert!(error.to_string().contains("line 2"));
    let _: &dyn std::error::Error = &error;
    assert!(failing.read_value().expect("finished").is_none());

    let mut writer = NdjsonWriter::new(FailWriter { remaining: 2 });
    assert!(writer.write_value(&parse_json("12345")).is_err());
}

struct FailWriter {
    remaining: usize,
}

impl Write for FailWriter {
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

#[test]
fn limits_and_decode_all_helpers() {
    assert_eq!(limits::NDJSON, NdjsonLimits::DEFAULT);
    assert_eq!(NdjsonLimits::default(), NdjsonLimits::DEFAULT);
    assert_eq!(limits::NDJSON.max_line_bytes, 64 * 1024 * 1024);
    assert_eq!(limits::NDJSON.json, JsonLimits::DEFAULT);

    let values = sample_values();
    let encoded = encode_lines(&values);
    let decoded =
        decode_all(Cursor::new(encoded.as_slice()), &NdjsonLimits::DEFAULT).expect("decode_all");
    assert_eq!(decoded, values);

    // Leading/trailing JSON whitespace is accepted and canonicalized.
    let decoded = decode_slice(b" 1 \t\r\n", &NdjsonLimits::DEFAULT).expect("whitespace");
    assert_eq!(decoded, vec![parse_json("1")]);
}

#[test]
fn duplicate_keys_in_a_line_follow_serde_json_semantics() {
    let decoded = decode_slice(b"{\"a\":1,\"a\":2}\n", &NdjsonLimits::DEFAULT).expect("decode");
    assert_eq!(decoded, vec![parse_json("{\"a\":2}")]);
}

#[test]
fn fuzz_like_random_bytes_never_panic() {
    let mut state = 0x1234_5678_9ABC_DEF1u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    let seeds = ["{\"a\":1}\n[1,2,3]\n\"x\"\n", "1\r\n2\r\n", "null\n"];
    let alphabet = b"{}[],:\"\\/0123456789.eE+-truefalsnul \t\r\n\x00\xff\x80";
    for _ in 0..1500 {
        let seed = seeds[(next() as usize) % seeds.len()];
        let mut bytes = seed.as_bytes().to_vec();
        let mutations = 1 + (next() as usize % 3);
        for _ in 0..mutations {
            if bytes.is_empty() {
                bytes.push(alphabet[(next() as usize) % alphabet.len()]);
                continue;
            }
            match next() % 3 {
                0 => {
                    let index = (next() as usize) % bytes.len();
                    bytes[index] = alphabet[(next() as usize) % alphabet.len()];
                }
                1 => {
                    let index = (next() as usize) % (bytes.len() + 1);
                    bytes.insert(index, alphabet[(next() as usize) % alphabet.len()]);
                }
                _ => {
                    let index = (next() as usize) % bytes.len();
                    bytes.remove(index);
                }
            }
        }
        if let Ok(values) = decode_slice(&bytes, &NdjsonLimits::DEFAULT) {
            let encoded = encode_lines(&values);
            assert_eq!(
                decode_slice(&encoded, &NdjsonLimits::DEFAULT).expect("re-decode"),
                values
            );
        }
    }

    for _ in 0..1000 {
        let len = (next() as usize) % 40;
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(next() as u8);
        }
        let _ = decode_slice(&bytes, &NdjsonLimits::DEFAULT);
    }
}
