//! Integration tests for strict standard Base64 encoding and decoding.

use std::io::{self, Write};

use teburu_wire::base64::{
    self, Base64Error, Base64ErrorKind, Base64Limits, Base64StreamError, decode, decode_bytes,
    decode_bytes_with_limits, decode_to_writer, decode_with_limits, encode, encode_to_writer,
};
use teburu_wire::limits;

fn expect_err(input: &str) -> Base64Error {
    match decode(input) {
        Ok(output) => panic!("expected Base64 error for {input:?}, got {output:?}"),
        Err(error) => error,
    }
}

#[test]
fn rfc4648_standard_vectors() {
    let vectors = [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ];
    for (plain, encoded) in vectors {
        assert_eq!(encode(plain.as_bytes()), encoded);
        assert_eq!(decode(encoded).expect("decode"), plain.as_bytes());
        assert_eq!(
            decode_bytes(encoded.as_bytes()).expect("decode bytes"),
            plain.as_bytes()
        );
    }
}

#[test]
fn binary_utf8_and_large_roundtrips() {
    let all_bytes: Vec<u8> = (0u8..=255).collect();
    let encoded = encode(&all_bytes);
    assert_eq!(
        encoded,
        "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+P0BBQkNERUZHSElKS0xNTk9QUVJTVFVWV1hZWltcXV5fYGFiY2RlZmdoaWprbG1ub3BxcnN0dXZ3eHl6e3x9fn+AgYKDhIWGh4iJiouMjY6PkJGSk5SVlpeYmZqbnJ2en6ChoqOkpaanqKmqq6ytrq+wsbKztLW2t7i5uru8vb6/wMHCw8TFxsfIycrLzM3Oz9DR0tPU1dbX2Nna29zd3t/g4eLj5OXm5+jp6uvs7e7v8PHy8/T19vf4+fr7/P3+/w=="
    );
    assert_eq!(decode(&encoded).expect("decode"), all_bytes);
    assert_eq!(
        decode_bytes(&encoded.into_bytes()).expect("decode bytes"),
        all_bytes
    );

    let text = "héllo wörld 😀 日本語";
    let encoded = encode(text.as_bytes());
    assert_eq!(decode(&encoded).expect("decode utf8"), text.as_bytes());
    assert_eq!(encode(&[]), "");
    assert!(decode("").expect("empty").is_empty());
    assert!(decode_bytes(&[]).expect("empty bytes").is_empty());

    let mut state = 0xDEAD_BEEF_CAFE_F00Du64;
    for length in 0..300 {
        let mut data = Vec::with_capacity(length);
        for _ in 0..length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            data.push(state as u8);
        }
        let encoded = encode(&data);
        assert_eq!(encoded.len() % 4, 0);
        assert_eq!(decode(&encoded).expect("decode random"), data);
    }
}

#[test]
fn rejects_invalid_lengths() {
    for input in ["A", "AA", "AAA", "AAAAA", "QQ="] {
        let error = decode_bytes(input.as_bytes()).expect_err("invalid length");
        assert!(
            matches!(error.kind(), Base64ErrorKind::InvalidLength),
            "input {input:?}: {error:?}"
        );
        assert_eq!(error.offset(), input.len() - input.len() % 4);
    }
    let error = expect_err("Zm9v\n");
    assert_eq!(error.kind(), Base64ErrorKind::InvalidLength);
    assert_eq!(error.offset(), 4);
}

#[test]
fn rejects_invalid_characters_and_padding() {
    assert_eq!(decode("QQ==").expect("valid padding"), b"A");
    assert_eq!(decode("QQ==").expect("valid padding"), b"A");
    assert_eq!(decode("QUI=").expect("valid padding"), b"AB");
    assert_eq!(decode("QUJD").expect("no padding"), b"ABC");

    let cases = [
        ("!!!!", Base64ErrorKind::InvalidCharacter, 0),
        ("AAA!", Base64ErrorKind::InvalidCharacter, 3),
        ("AA?=", Base64ErrorKind::InvalidCharacter, 2),
        ("AA=A", Base64ErrorKind::InvalidPadding, 2),
        ("A=AA", Base64ErrorKind::InvalidPadding, 1),
        ("=AAA", Base64ErrorKind::InvalidPadding, 0),
        ("====", Base64ErrorKind::InvalidPadding, 0),
        ("A===", Base64ErrorKind::InvalidPadding, 1),
        ("QQ==AAAA", Base64ErrorKind::InvalidPadding, 2),
        ("AAAA====", Base64ErrorKind::InvalidPadding, 4),
        ("Zm9v\n\n\n\n", Base64ErrorKind::InvalidCharacter, 4),
        ("Zm9v Ym9", Base64ErrorKind::InvalidCharacter, 4),
    ];
    for (input, expected_kind, expected_offset) in cases {
        let error = decode_bytes(input.as_bytes()).expect_err("invalid input");
        assert_eq!(error.kind(), expected_kind, "input {input:?}");
        assert_eq!(error.offset(), expected_offset, "input {input:?}");
        assert!(error.to_string().contains("byte offset"));
        let _: &dyn std::error::Error = &error;
    }

    let non_ascii = "éééé";
    let error = decode_bytes(non_ascii.as_bytes()).expect_err("non ascii");
    assert_eq!(error.kind(), Base64ErrorKind::InvalidCharacter);
    assert_eq!(error.offset(), 0);
}

#[test]
fn rejects_nonzero_trailing_bits() {
    let cases = [
        ("QR==", Base64ErrorKind::TrailingBits, 1),
        ("QUJ=", Base64ErrorKind::TrailingBits, 2),
        ("Zh==", Base64ErrorKind::TrailingBits, 1), // 'h' = 33, low 4 bits nonzero
        ("Zm9=", Base64ErrorKind::TrailingBits, 2), // '9' = 61, low 2 bits nonzero
    ];
    for (input, expected_kind, expected_offset) in cases {
        let error = expect_err(input);
        assert_eq!(error.kind(), expected_kind, "input {input}");
        assert_eq!(error.offset(), expected_offset, "input {input}");
    }
    assert_eq!(decode("Zg==").expect("valid"), b"f");
    assert_eq!(decode("Zm8=").expect("valid"), b"fo");
    assert_eq!(decode("Zm9v").expect("valid"), b"foo");
}

#[test]
fn decode_limits_are_enforced() {
    let encoded_limit = Base64Limits {
        max_encoded_bytes: 4,
        max_decoded_bytes: 3,
    };
    assert_eq!(
        decode_with_limits("Zm9v", &encoded_limit).expect("within limits"),
        b"foo"
    );
    let error = decode_with_limits("Zm9vYg==", &encoded_limit).expect_err("too large");
    assert_eq!(error.kind(), Base64ErrorKind::InputTooLarge { limit: 4 });
    assert_eq!(error.offset(), 4);

    let output_limit = Base64Limits {
        max_encoded_bytes: 100,
        max_decoded_bytes: 2,
    };
    let error = decode_with_limits("Zm9v", &output_limit).expect_err("output too large");
    assert_eq!(error.kind(), Base64ErrorKind::OutputTooLarge { limit: 2 });
    assert_eq!(error.offset(), 0);
    assert_eq!(
        decode_with_limits("Zm8=", &output_limit).expect("fits"),
        b"fo"
    );

    let zero_output = Base64Limits {
        max_encoded_bytes: 4,
        max_decoded_bytes: 0,
    };
    assert!(
        decode_with_limits("", &zero_output)
            .expect("empty")
            .is_empty()
    );
    assert!(matches!(
        decode_with_limits("Zg==", &zero_output)
            .expect_err("one byte")
            .kind(),
        Base64ErrorKind::OutputTooLarge { limit: 0 }
    ));

    let error = decode_bytes_with_limits(b"!!!!", &Base64Limits::DEFAULT).expect_err("bad char");
    assert_eq!(error.kind(), Base64ErrorKind::InvalidCharacter);
    assert_eq!(limits::BASE64, Base64Limits::DEFAULT);
    assert_eq!(Base64Limits::default(), Base64Limits::DEFAULT);
    assert_eq!(limits::BASE64.max_decoded_bytes, 384 * 1024 * 1024);
}

#[test]
fn streaming_encode_matches_and_handles_chunk_boundaries() {
    let mut state = 0x0123_4567_89AB_CDEFu64;
    for length in [
        0usize, 1, 2, 3, 4, 5, 6, 1020, 1021, 1022, 1023, 1024, 1025, 2048, 5000,
    ] {
        let mut data = Vec::with_capacity(length);
        for _ in 0..length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            data.push(state as u8);
        }
        let mut output = Vec::new();
        encode_to_writer(&data, &mut output).expect("encode stream");
        assert_eq!(output, encode(&data).into_bytes(), "length {length}");
    }

    let mut output = Vec::new();
    encode_to_writer(b"", &mut output).expect("empty");
    assert!(output.is_empty());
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
fn streaming_decode_to_writer_and_errors() {
    let data: Vec<u8> = (0..=255u8).cycle().take(2000).collect();
    let encoded = encode(&data);
    let mut output = Vec::new();
    let written =
        decode_to_writer(&encoded, &mut output, &Base64Limits::DEFAULT).expect("decode to writer");
    assert_eq!(written, data.len());
    assert_eq!(output, data);

    let mut untouched = Vec::new();
    let error = decode_to_writer("Zm9v!!!!", &mut untouched, &Base64Limits::DEFAULT)
        .expect_err("invalid input");
    match &error {
        Base64StreamError::Base64(source) => {
            assert_eq!(source.kind(), Base64ErrorKind::InvalidCharacter)
        }
        Base64StreamError::Io(_) => panic!("expected Base64 error"),
    }
    assert!(
        untouched.is_empty(),
        "validation must happen before writing"
    );
    assert!(error.to_string().contains("invalid Base64 character"));
    assert!(std::error::Error::source(&error).is_some());

    let too_long = decode_to_writer(
        "Zm9vYg==",
        &mut untouched,
        &Base64Limits {
            max_encoded_bytes: 4,
            max_decoded_bytes: 3,
        },
    )
    .expect_err("input limit");
    assert!(matches!(too_long, Base64StreamError::Base64(_)));

    let mut failing = FailWriter { remaining: 0 };
    let error =
        decode_to_writer("Zm9v", &mut failing, &Base64Limits::DEFAULT).expect_err("writer failure");
    assert!(matches!(error, Base64StreamError::Io(_)));
    assert!(error.to_string().contains("failed to write"));
    assert!(std::error::Error::source(&error).is_some());

    let mut failing = FailWriter { remaining: 0 };
    assert!(encode_to_writer(b"hello", &mut failing).is_err());

    let from_base64: Base64StreamError = expect_err("!!!!").into();
    assert!(matches!(from_base64, Base64StreamError::Base64(_)));
    let from_io: Base64StreamError = io::Error::other("x").into();
    assert!(matches!(from_io, Base64StreamError::Io(_)));
    let _ = base64::encode(&[]);
}

#[test]
fn fuzz_like_mutations_never_panic_and_strictly_canonical() {
    let mut state = 0xCAFE_BABE_1357_9BDFu64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let seeds = [
        "Zm9vYmFy",
        "QQ==",
        "QUI=",
        "AAECAwQFBgcICQoLDA0ODw==",
        "Zg==",
    ];
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=!\n \x00\xff";
    for _ in 0..2000 {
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
        match decode_bytes(&bytes) {
            Ok(decoded) => {
                assert_eq!(encode(&decoded).as_bytes(), bytes.as_slice());
                let input = std::str::from_utf8(&bytes).expect("decoded input is ASCII");
                assert_eq!(
                    decode_to_writer(input, &mut Vec::new(), &Base64Limits::DEFAULT)
                        .expect("stream decode"),
                    decoded.len()
                );
            }
            Err(error) => {
                if let Base64ErrorKind::InvalidCharacter = error.kind() {
                    assert!(bytes.len().is_multiple_of(4));
                }
            }
        }
    }
}
