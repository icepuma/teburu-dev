//! Canonical JSON/NDJSON bundle codecs and versioned wire schemas for Teburu.
//!
//! This crate is the from-scratch, zero-dependency wire-format foundation for Teburu's
//! portable `WorkbookBundle` encoding. JSON and NDJSON are the normative v1 encodings;
//! any future compact binary format must decode to the identical logical model. The
//! crate depends only on `std` and has no database, storage-adapter, filesystem, clock,
//! or randomness dependencies.
//!
//! # Modules
//!
//! * [`json`] — owned [`JsonValue`], finite [`JsonNumber`], strict RFC 8259 parser with
//!   line/column errors and configurable limits, and deterministic canonical writer.
//! * [`ndjson`] — one canonical JSON value per line with streaming [`NdjsonReader`] and
//!   [`NdjsonWriter`] helpers, CRLF/LF handling, blank/oversized-line rejection, and
//!   line-numbered errors.
//! * [`base64`] — strict RFC 4648 standard padded Base64 encoding/decoding for embedded
//!   blobs, with streaming encoding/decoding helpers and configurable decode limits.
//! * [`limits`] — default limit constants for each codec.
//!
//! # Canonical encoding rules (JSON/NDJSON v1)
//!
//! The encoder is deterministic and newline-free; equal logical values always produce
//! identical bytes regardless of input key order or number spelling.
//!
//! * **Portable value model:** `null`, booleans, finite IEEE-754 binary64 numbers, UTF-8
//!   strings, arrays, and string-keyed objects. Non-finite numbers (`NaN`, `±Infinity`)
//!   are rejected at construction and parse time; non-finite values use explicit tagged
//!   encodings at a higher schema layer. Duplicate JSON object keys are rejected.
//! * **Whitespace:** none. No spaces or newlines appear except those inside JSON strings
//!   (and canonical strings escape raw line breaks, so canonical JSON itself is
//!   newline-free).
//! * **Object keys:** sorted by UTF-8 byte order (the order of Rust's [`std::collections::BTreeMap`] over
//!   `String`), with keys and values joined by `:` and separated by `,`.
//! * **Strings:** emitted as raw UTF-8. Only `"` (as `\"`), `\` (as `\\`), and control
//!   characters `U+0000..=U+001F` are escaped; `\b`, `\f`, `\n`, `\r`, and `\t` use
//!   their short forms and all other control characters use lowercase `\u00xx`. `/` and
//!   non-ASCII characters are never escaped. The parser accepts all RFC 8259 escapes,
//!   including `\/` and UTF-16 surrogate pairs, and rejects unescaped control
//!   characters, invalid escapes, unpaired surrogates, and malformed UTF-8.
//! * **Numbers:** the shortest decimal string that round-trips to the same binary64
//!   value, with `-0.0` normalized to `0`. Fixed decimal notation is used when the
//!   decimal exponent is in `-6..=20`; otherwise lowercase scientific notation is used
//!   with no `+` sign and no leading exponent zeros (for example `1e21`, `1e-7`,
//!   `1.5`, `-42`). Integers never carry a trailing `.0`. Inputs that overflow binary64
//!   or underflow a nonzero value to zero are rejected rather than silently changed.
//! * **NDJSON:** each record is exactly one canonical JSON value followed by `\n`.
//!   Decoders also accept `\r\n` line endings, a missing final newline, and reject blank
//!   or whitespace-only lines as well as lines exceeding the configured byte limit.
//!   Errors report the one-based record line number.
//! * **Base64:** RFC 4648 standard alphabet with mandatory `=` padding, no whitespace
//!   or line breaks, and strict rejection of invalid characters, misplaced or missing
//!   padding, and non-zero trailing bits.
//!
//! # Parsing and limits
//!
//! The JSON parser is strict RFC 8259 (no comments, trailing commas, leading zeros, or
//! trailing data) and reports a byte offset plus one-based line and column. Every parser
//! has configurable resource limits exposed through [`JsonLimits`], [`NdjsonLimits`],
//! and [`Base64Limits`]; the [`limits`] module exports the defaults. JSON nesting depth
//! is additionally clamped to [`JsonLimits::MAX_DEPTH_CEILING`] for stack safety.
//!
//! Default limits: JSON nesting depth 128 (hard ceiling 512), input 256 MiB, decoded
//! string/key 64 MiB, array/object size 16,777,216 items, number token 1024 bytes;
//! NDJSON line 64 MiB with the JSON limits per line; Base64 512 MiB encoded input and
//! 384 MiB decoded output. Callers can raise or lower these per operation with the
//! corresponding `with_limits` constructors or `JsonLimits`/`NdjsonLimits` fields.
//! Untrusted input is expected to fail with typed errors rather than panic; the
//! implementation is `forbid(unsafe_code)` and avoids panicking unwrap/expect calls and
//! placeholder stubs.
//!
//! # Example
//!
//! ```
//! use teburu_wire::json::{JsonLimits, parse, to_canonical_string};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let value = parse(r#"{"b": 1.0, "a": [true, null, "x"]}"#, &JsonLimits::DEFAULT)?;
//! assert_eq!(value.to_canonical_string(), r#"{"a":[true,null,"x"],"b":1}"#);
//! assert_eq!(to_canonical_string(&value), value.to_canonical_string());
//! assert!(parse("[1,]", &JsonLimits::DEFAULT).is_err());
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod base64;
pub mod json;
pub mod limits;
pub mod ndjson;

pub use base64::{Base64Error, Base64ErrorKind, Base64Limits, Base64StreamError};
pub use json::{JsonError, JsonErrorKind, JsonLimits, JsonNumber, JsonNumberError, JsonValue};
pub use ndjson::{NdjsonError, NdjsonLimits, NdjsonReader, NdjsonWriter};
