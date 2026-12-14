//! Canonical JSON value model, strict RFC 8259 parser, and deterministic writer.
//!
//! # Canonical encoding rules
//!
//! * Values are `null`, booleans, finite IEEE-754 binary64 numbers, UTF-8 strings,
//!   arrays, and string-keyed objects. `NaN`, infinities, and duplicate object keys are
//!   not representable.
//! * Objects are emitted with keys sorted by their UTF-8 byte order (the natural
//!   [`BTreeMap`] order), with no insignificant whitespace anywhere.
//! * Strings are emitted as raw UTF-8, except for the required escapes `\"`, `\\`,
//!   `\b`, `\f`, `\n`, `\r`, `\t`, and lowercase `\u00xx` escapes for the remaining
//!   control characters `U+0000..=U+001F`. `/` and non-ASCII characters are never
//!   escaped.
//! * Numbers are normalized to a finite binary64 value. `-0.0` is normalized to `0`
//!   (and compares and hashes equal to `0`). The writer emits the shortest decimal
//!   string that round-trips to the same binary64 value: fixed notation for decimal
//!   exponents in `-6..=20`, otherwise lowercase scientific notation with no `+` sign
//!   and no leading exponent zeros (for example `1e21`, `1e-7`, `1.5`, `-42`). On
//!   parsing, numbers with magnitude outside finite binary64 range or nonzero values
//!   that underflow to zero are rejected rather than silently truncated.
//!
//! The parser is strict: only RFC 8259 syntax and whitespace (`space`, `tab`, `LF`,
//! `CR`), no trailing commas, leading zeros, comments, or trailing data. All limits in
//! [`JsonLimits`] are enforced, and errors carry a byte offset plus one-based line and
//! column positions.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{self, Write};

/// Owned canonical JSON value.
///
/// Object keys are held in a [`BTreeMap`], so iteration and serialization order are
/// deterministic and independent of input key order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum JsonValue {
    /// JSON `null`.
    #[default]
    Null,
    /// JSON `true` or `false`.
    Bool(bool),
    /// A finite JSON number.
    Number(JsonNumber),
    /// A UTF-8 JSON string.
    String(String),
    /// A JSON array.
    Array(Vec<JsonValue>),
    /// A JSON object with unique string keys.
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    /// Parses a JSON document from UTF-8 text using [`JsonLimits::DEFAULT`].
    ///
    /// # Errors
    ///
    /// Returns a [`JsonError`] if `input` is not a valid JSON document within limits.
    pub fn parse(input: &str) -> Result<Self, JsonError> {
        parse(input, &JsonLimits::DEFAULT)
    }

    /// Parses a JSON document from UTF-8 text with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonError`] if `input` is not a valid JSON document within `limits`.
    pub fn parse_with_limits(input: &str, limits: &JsonLimits) -> Result<Self, JsonError> {
        parse(input, limits)
    }

    /// Parses a JSON document from raw bytes using [`JsonLimits::DEFAULT`].
    ///
    /// # Errors
    ///
    /// Returns a [`JsonError`] if the input is too large, not valid UTF-8, or not a valid
    /// JSON document within limits.
    pub fn parse_bytes(input: &[u8]) -> Result<Self, JsonError> {
        parse_bytes(input, &JsonLimits::DEFAULT)
    }

    /// Parses a JSON document from raw bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonError`] if the input is too large, not valid UTF-8, or not a valid
    /// JSON document within `limits`.
    pub fn parse_bytes_with_limits(input: &[u8], limits: &JsonLimits) -> Result<Self, JsonError> {
        parse_bytes(input, limits)
    }

    /// Constructs a number value from a finite `f64`.
    ///
    /// # Errors
    ///
    /// Returns [`JsonNumberError::NonFinite`] for `NaN` and infinities.
    pub fn number(value: f64) -> Result<Self, JsonNumberError> {
        Ok(Self::Number(JsonNumber::new(value)?))
    }

    /// Serializes this value using the canonical JSON rules documented in the module.
    #[must_use]
    pub fn to_canonical_string(&self) -> String {
        to_canonical_string(self)
    }

    /// Writes this value using the canonical JSON rules documented in the module.
    ///
    /// Output is buffered internally in small stack-sized chunks; the caller's writer is
    /// only flushed if the caller flushes it.
    ///
    /// # Errors
    ///
    /// Returns any error produced by `writer`.
    pub fn write_canonical<W: Write + ?Sized>(&self, writer: &mut W) -> io::Result<()> {
        write_canonical(self, writer)
    }

    /// Returns `true` if this value is [`JsonValue::Null`].
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Returns the boolean if this value is [`JsonValue::Bool`].
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the number if this value is [`JsonValue::Number`].
    #[must_use]
    pub const fn as_number(&self) -> Option<&JsonNumber> {
        match self {
            Self::Number(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the number as `f64` if this value is [`JsonValue::Number`].
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        self.as_number().map(|number| number.as_f64())
    }

    /// Returns the string slice if this value is [`JsonValue::String`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the elements if this value is [`JsonValue::Array`].
    #[must_use]
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(values) => Some(values.as_slice()),
            _ => None,
        }
    }

    /// Returns the map if this value is [`JsonValue::Object`].
    #[must_use]
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    /// Looks up an object member, returning `None` for non-objects or missing keys.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object()?.get(key)
    }
}

impl From<bool> for JsonValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for JsonValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for JsonValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<JsonNumber> for JsonValue {
    fn from(value: JsonNumber) -> Self {
        Self::Number(value)
    }
}

impl From<i32> for JsonValue {
    fn from(value: i32) -> Self {
        Self::Number(JsonNumber::from(value))
    }
}

impl From<u32> for JsonValue {
    fn from(value: u32) -> Self {
        Self::Number(JsonNumber::from(value))
    }
}

impl From<Vec<JsonValue>> for JsonValue {
    fn from(value: Vec<JsonValue>) -> Self {
        Self::Array(value)
    }
}

impl From<BTreeMap<String, JsonValue>> for JsonValue {
    fn from(value: BTreeMap<String, JsonValue>) -> Self {
        Self::Object(value)
    }
}

/// A finite IEEE-754 binary64 JSON number.
///
/// Construction rejects `NaN` and infinities and normalizes `-0.0` to `0.0`. Equality,
/// ordering, and hashing are based on the normalized IEEE-754 bit pattern, so they are
/// consistent with equality of canonical serializations.
#[derive(Clone, Copy, Debug)]
pub struct JsonNumber(f64);

impl JsonNumber {
    /// The canonical zero value.
    pub const ZERO: Self = Self(0.0);

    /// Creates a finite JSON number, normalizing `-0.0` to positive zero.
    ///
    /// # Errors
    ///
    /// Returns [`JsonNumberError::NonFinite`] for `NaN` and infinities.
    pub fn new(value: f64) -> Result<Self, JsonNumberError> {
        if !value.is_finite() {
            return Err(JsonNumberError::NonFinite);
        }
        let normalized = if value == 0.0 { 0.0 } else { value };
        Ok(Self(normalized))
    }

    /// Returns the represented `f64` value.
    #[must_use]
    pub const fn as_f64(self) -> f64 {
        self.0
    }

    /// Returns the canonical JSON representation as a new `String`.
    #[must_use]
    pub fn to_canonical_string(self) -> String {
        self.to_string()
    }
}

impl fmt::Display for JsonNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match format_canonical_number(self.0) {
            Some(buffer) => match std::str::from_utf8(buffer.as_bytes()) {
                Ok(text) => f.write_str(text),
                Err(_) => write!(f, "{:e}", self.0),
            },
            None => write!(f, "{:e}", self.0),
        }
    }
}

impl PartialEq for JsonNumber {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for JsonNumber {}

impl Hash for JsonNumber {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl PartialOrd for JsonNumber {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for JsonNumber {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl From<JsonNumber> for f64 {
    fn from(value: JsonNumber) -> Self {
        value.0
    }
}

impl TryFrom<f64> for JsonNumber {
    type Error = JsonNumberError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<i32> for JsonNumber {
    fn from(value: i32) -> Self {
        Self(f64::from(value))
    }
}

impl From<u32> for JsonNumber {
    fn from(value: u32) -> Self {
        Self(f64::from(value))
    }
}

/// Error returned when constructing a [`JsonNumber`] from a non-finite value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonNumberError {
    /// `NaN` or an infinity cannot be represented as a JSON number.
    NonFinite,
}

impl fmt::Display for JsonNumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFinite => {
                f.write_str("JSON numbers must be finite (NaN and infinity are not allowed)")
            }
        }
    }
}

impl std::error::Error for JsonNumberError {}

/// Configurable resource limits for JSON parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonLimits {
    /// Maximum container nesting depth. A top-level scalar has depth 0; a top-level
    /// array or object has depth 1. Values larger than
    /// [`JsonLimits::MAX_DEPTH_CEILING`] are clamped to the ceiling for stack safety.
    pub max_depth: usize,
    /// Maximum input size in bytes.
    pub max_input_bytes: usize,
    /// Maximum decoded UTF-8 byte length of a single string value or object key.
    pub max_string_bytes: usize,
    /// Maximum number of elements in an array.
    pub max_array_items: usize,
    /// Maximum number of unique members in an object.
    pub max_object_members: usize,
    /// Maximum length in bytes of a single number token.
    pub max_number_bytes: usize,
}

impl JsonLimits {
    /// Hard upper bound on `max_depth` enforced by the recursive-descent parser.
    pub const MAX_DEPTH_CEILING: usize = 512;

    /// Default limits.
    pub const DEFAULT: Self = Self {
        max_depth: 128,
        max_input_bytes: 256 * 1024 * 1024,
        max_string_bytes: 64 * 1024 * 1024,
        max_array_items: 16 * 1024 * 1024,
        max_object_members: 16 * 1024 * 1024,
        max_number_bytes: 1024,
    };
}

impl Default for JsonLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Category of a JSON parse error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonErrorKind {
    /// The input exceeds [`JsonLimits::max_input_bytes`].
    InputTooLarge {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// Container nesting exceeds the effective depth limit.
    DepthLimitExceeded {
        /// The effective depth limit (including the hard ceiling).
        limit: usize,
    },
    /// A decoded string or object key exceeds [`JsonLimits::max_string_bytes`].
    StringTooLong {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// An array exceeds [`JsonLimits::max_array_items`].
    ArrayTooLong {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// An object exceeds [`JsonLimits::max_object_members`].
    ObjectTooManyMembers {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// A number token exceeds [`JsonLimits::max_number_bytes`].
    NumberTooLong {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// The input ended in the middle of a token or container.
    UnexpectedEnd,
    /// A character that cannot start or continue a value was found.
    UnexpectedCharacter(char),
    /// A backslash escape other than `\"`, `\\`, `\/`, `\b`, `\f`, `\n`, `\r`, `\t`,
    /// or `\uXXXX` was found.
    InvalidEscape,
    /// A `\uXXXX` escape contained non-hexadecimal characters or was malformed.
    InvalidUnicodeEscape,
    /// A UTF-16 surrogate escape was unpaired or out of order.
    UnpairedSurrogate,
    /// A raw control character `U+0000..=U+001F` appeared inside a string.
    UnescapedControlCharacter,
    /// A number did not match the JSON number grammar.
    InvalidNumber,
    /// A number overflowed binary64 or underflowed a nonzero value to zero.
    NumberOutOfRange,
    /// Two object members had the same key.
    DuplicateObjectKey,
    /// Non-whitespace bytes followed the top-level JSON value.
    TrailingData,
    /// The input bytes were not valid UTF-8.
    InvalidUtf8,
}

impl fmt::Display for JsonErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { limit } => {
                write!(f, "input exceeds maximum size of {limit} bytes")
            }
            Self::DepthLimitExceeded { limit } => {
                write!(f, "nesting depth exceeds maximum of {limit}")
            }
            Self::StringTooLong { limit } => {
                write!(f, "string exceeds maximum length of {limit} bytes")
            }
            Self::ArrayTooLong { limit } => {
                write!(f, "array exceeds maximum of {limit} items")
            }
            Self::ObjectTooManyMembers { limit } => {
                write!(f, "object exceeds maximum of {limit} members")
            }
            Self::NumberTooLong { limit } => {
                write!(f, "number token exceeds maximum length of {limit} bytes")
            }
            Self::UnexpectedEnd => f.write_str("unexpected end of input"),
            Self::UnexpectedCharacter(ch) => write!(f, "unexpected character {ch:?}"),
            Self::InvalidEscape => f.write_str("invalid string escape"),
            Self::InvalidUnicodeEscape => f.write_str("invalid \\u Unicode escape"),
            Self::UnpairedSurrogate => f.write_str("unpaired UTF-16 surrogate in \\u escape"),
            Self::UnescapedControlCharacter => f.write_str("unescaped control character in string"),
            Self::InvalidNumber => f.write_str("invalid JSON number"),
            Self::NumberOutOfRange => {
                f.write_str("number is outside the finite IEEE-754 binary64 range")
            }
            Self::DuplicateObjectKey => f.write_str("duplicate object key"),
            Self::TrailingData => f.write_str("trailing data after JSON value"),
            Self::InvalidUtf8 => f.write_str("input is not valid UTF-8"),
        }
    }
}

/// A JSON parse error with byte offset and one-based line/column location.
///
/// `column` counts Unicode scalar positions (UTF-8 leading bytes) from the last line
/// feed; `line` counts `\n` bytes. The location points at the byte where the error was
/// detected (or at the relevant token start for semantic errors such as duplicate keys).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonError {
    kind: JsonErrorKind,
    offset: usize,
    line: usize,
    column: usize,
}

impl JsonError {
    /// Returns the category of the error.
    #[must_use]
    pub const fn kind(&self) -> JsonErrorKind {
        self.kind
    }

    /// Returns the zero-based byte offset at which the error was detected.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }

    /// Returns the one-based line number of the error.
    #[must_use]
    pub const fn line(&self) -> usize {
        self.line
    }

    /// Returns the one-based column number of the error.
    #[must_use]
    pub const fn column(&self) -> usize {
        self.column
    }
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at line {}, column {} (byte offset {})",
            self.kind, self.line, self.column, self.offset
        )
    }
}

impl std::error::Error for JsonError {}

/// Parses a JSON document from UTF-8 text with explicit limits.
///
/// # Errors
///
/// Returns a [`JsonError`] if `input` is not valid JSON within `limits`.
pub fn parse(input: &str, limits: &JsonLimits) -> Result<JsonValue, JsonError> {
    let bytes = input.as_bytes();
    if bytes.len() > limits.max_input_bytes {
        return Err(error_at_bytes(
            bytes,
            limits.max_input_bytes,
            JsonErrorKind::InputTooLarge {
                limit: limits.max_input_bytes,
            },
        ));
    }
    Parser::new(input, limits).parse_document()
}

/// Parses a JSON document from raw bytes with explicit limits.
///
/// # Errors
///
/// Returns a [`JsonError`] if the input is too large, not valid UTF-8, or not valid JSON
/// within `limits`.
pub fn parse_bytes(input: &[u8], limits: &JsonLimits) -> Result<JsonValue, JsonError> {
    if input.len() > limits.max_input_bytes {
        return Err(error_at_bytes(
            input,
            limits.max_input_bytes,
            JsonErrorKind::InputTooLarge {
                limit: limits.max_input_bytes,
            },
        ));
    }
    let text = match std::str::from_utf8(input) {
        Ok(text) => text,
        Err(error) => {
            return Err(error_at_bytes(
                input,
                error.valid_up_to(),
                JsonErrorKind::InvalidUtf8,
            ));
        }
    };
    Parser::new(text, limits).parse_document()
}

/// Serializes `value` to a canonical JSON `String`.
#[must_use]
pub fn to_canonical_string(value: &JsonValue) -> String {
    let mut output = String::new();
    let mut sink = StringSink(&mut output);
    match serialize(value, &mut sink) {
        Ok(()) => output,
        Err(never) => match never {},
    }
}

/// Writes `value` as canonical JSON to `writer`.
///
/// # Errors
///
/// Returns any error produced by `writer`.
pub fn write_canonical<W: Write + ?Sized>(value: &JsonValue, writer: &mut W) -> io::Result<()> {
    let mut sink = IoSink::new(writer);
    serialize(value, &mut sink)?;
    sink.flush_buffer()
}

fn error_at_bytes(input: &[u8], offset: usize, kind: JsonErrorKind) -> JsonError {
    let clamped = offset.min(input.len());
    let prefix = input.get(..clamped).unwrap_or(&[]);
    let line = prefix.iter().filter(|&&byte| byte == b'\n').count() + 1;
    let line_start = match prefix.iter().rposition(|&byte| byte == b'\n') {
        Some(index) => index + 1,
        None => 0,
    };
    let columns = input
        .get(line_start..clamped)
        .unwrap_or(&[])
        .iter()
        .filter(|&&byte| (byte & 0xC0) != 0x80)
        .count();
    JsonError {
        kind,
        offset: clamped,
        line,
        column: columns + 1,
    }
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    limits: JsonLimits,
    max_depth: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str, limits: &JsonLimits) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
            limits: *limits,
            max_depth: limits.max_depth.min(JsonLimits::MAX_DEPTH_CEILING),
        }
    }

    fn error(&self, kind: JsonErrorKind) -> JsonError {
        error_at_bytes(self.bytes, self.pos, kind)
    }

    fn error_at(&self, offset: usize, kind: JsonErrorKind) -> JsonError {
        error_at_bytes(self.bytes, offset, kind)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn char_at(&self, offset: usize) -> char {
        self.input
            .get(offset..)
            .and_then(|text| text.chars().next())
            .unwrap_or('\u{FFFD}')
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.peek() {
            self.pos += 1;
        }
    }

    fn parse_document(&mut self) -> Result<JsonValue, JsonError> {
        let value = self.parse_value(0)?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(self.error(JsonErrorKind::TrailingData));
        }
        Ok(value)
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, JsonError> {
        self.skip_ws();
        let Some(byte) = self.peek() else {
            return Err(self.error(JsonErrorKind::UnexpectedEnd));
        };
        match byte {
            b'n' => {
                self.parse_literal(b"null")?;
                Ok(JsonValue::Null)
            }
            b't' => {
                self.parse_literal(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            b'f' => {
                self.parse_literal(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            b'"' => {
                let text = self.parse_string()?;
                Ok(JsonValue::String(text))
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            b'[' | b'{' => {
                if depth >= self.max_depth {
                    return Err(self.error(JsonErrorKind::DepthLimitExceeded {
                        limit: self.max_depth,
                    }));
                }
                if byte == b'[' {
                    self.parse_array(depth + 1)
                } else {
                    self.parse_object(depth + 1)
                }
            }
            _ => Err(self.error(JsonErrorKind::UnexpectedCharacter(self.char_at(self.pos)))),
        }
    }

    fn parse_literal(&mut self, literal: &[u8]) -> Result<(), JsonError> {
        let start = self.pos;
        if let Some(end) = start.checked_add(literal.len())
            && self.bytes.get(start..end) == Some(literal)
        {
            self.pos = end;
            return Ok(());
        }
        let mut offset = start;
        for &expected in literal {
            match self.bytes.get(offset) {
                Some(&actual) if actual == expected => offset += 1,
                Some(_) => {
                    return Err(self.error_at(
                        offset,
                        JsonErrorKind::UnexpectedCharacter(self.char_at(offset)),
                    ));
                }
                None => {
                    return Err(self.error_at(self.bytes.len(), JsonErrorKind::UnexpectedEnd));
                }
            }
        }
        Err(self.error_at(
            start,
            JsonErrorKind::UnexpectedCharacter(self.char_at(start)),
        ))
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(self.error(JsonErrorKind::UnexpectedCharacter(self.char_at(self.pos))));
        }
        self.pos += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&byte) = self.bytes.get(self.pos) else {
                return Err(self.error(JsonErrorKind::UnexpectedEnd));
            };
            match byte {
                b'"' => {
                    self.pos += 1;
                    return match String::from_utf8(out) {
                        Ok(text) => Ok(text),
                        Err(_) => Err(self.error_at(start, JsonErrorKind::InvalidUtf8)),
                    };
                }
                b'\\' => {
                    let escape_start = self.pos;
                    self.pos += 1;
                    let Some(&escaped) = self.bytes.get(self.pos) else {
                        return Err(self.error(JsonErrorKind::UnexpectedEnd));
                    };
                    self.pos += 1;
                    let simple = match escaped {
                        b'"' => Some(b'"'),
                        b'\\' => Some(b'\\'),
                        b'/' => Some(b'/'),
                        b'b' => Some(0x08),
                        b'f' => Some(0x0C),
                        b'n' => Some(b'\n'),
                        b'r' => Some(b'\r'),
                        b't' => Some(b'\t'),
                        b'u' => None,
                        _ => {
                            return Err(self.error_at(escape_start, JsonErrorKind::InvalidEscape));
                        }
                    };
                    if let Some(simple) = simple {
                        self.push_string_bytes(&mut out, &[simple], escape_start)?;
                    } else {
                        let first = self.parse_hex4()?;
                        let scalar = if (0xD800..=0xDBFF).contains(&first) {
                            if self.bytes.get(self.pos) != Some(&b'\\')
                                || self.bytes.get(self.pos + 1) != Some(&b'u')
                            {
                                return Err(
                                    self.error_at(escape_start, JsonErrorKind::UnpairedSurrogate)
                                );
                            }
                            self.pos += 2;
                            let low_start = self.pos;
                            let second = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&second) {
                                return Err(
                                    self.error_at(low_start, JsonErrorKind::UnpairedSurrogate)
                                );
                            }
                            let high_bits = u32::from(first - 0xD800);
                            let low_bits = u32::from(second - 0xDC00);
                            0x10000 + (high_bits << 10) + low_bits
                        } else if (0xDC00..=0xDFFF).contains(&first) {
                            return Err(
                                self.error_at(escape_start, JsonErrorKind::UnpairedSurrogate)
                            );
                        } else {
                            u32::from(first)
                        };
                        let Some(ch) = char::from_u32(scalar) else {
                            return Err(
                                self.error_at(escape_start, JsonErrorKind::InvalidUnicodeEscape)
                            );
                        };
                        let mut encoded = [0u8; 4];
                        let text = ch.encode_utf8(&mut encoded);
                        self.push_string_bytes(&mut out, text.as_bytes(), escape_start)?;
                    }
                }
                0x00..=0x1F => {
                    return Err(self.error(JsonErrorKind::UnescapedControlCharacter));
                }
                _ => {
                    let chunk_start = self.pos;
                    let mut end = chunk_start + 1;
                    while let Some(&next) = self.bytes.get(end) {
                        if next == b'"' || next == b'\\' || next < 0x20 {
                            break;
                        }
                        end += 1;
                    }
                    let Some(chunk) = self.bytes.get(chunk_start..end) else {
                        return Err(self.error_at(chunk_start, JsonErrorKind::InvalidUtf8));
                    };
                    self.push_string_bytes(&mut out, chunk, chunk_start)?;
                    self.pos = end;
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, JsonError> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let Some(&byte) = self.bytes.get(self.pos) else {
                return Err(self.error_at(self.bytes.len(), JsonErrorKind::UnexpectedEnd));
            };
            let digit = match byte {
                b'0'..=b'9' => u16::from(byte - b'0'),
                b'a'..=b'f' => u16::from(byte - b'a' + 10),
                b'A'..=b'F' => u16::from(byte - b'A' + 10),
                _ => {
                    return Err(self.error_at(self.pos, JsonErrorKind::InvalidUnicodeEscape));
                }
            };
            value = (value << 4) | digit;
            self.pos += 1;
        }
        Ok(value)
    }

    fn push_string_bytes(
        &self,
        out: &mut Vec<u8>,
        bytes: &[u8],
        error_offset: usize,
    ) -> Result<(), JsonError> {
        let new_len = out.len().saturating_add(bytes.len());
        if new_len > self.limits.max_string_bytes {
            return Err(self.error_at(
                error_offset,
                JsonErrorKind::StringTooLong {
                    limit: self.limits.max_string_bytes,
                },
            ));
        }
        out.extend_from_slice(bytes);
        Ok(())
    }

    fn parse_number(&mut self) -> Result<JsonValue, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.error(JsonErrorKind::InvalidNumber));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            Some(_) => return Err(self.error(JsonErrorKind::InvalidNumber)),
            None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let digits_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == digits_start {
                return Err(self.error(JsonErrorKind::InvalidNumber));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let digits_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == digits_start {
                return Err(self.error(JsonErrorKind::InvalidNumber));
            }
        }
        let token = match self.input.get(start..self.pos) {
            Some(token) => token,
            None => return Err(self.error_at(start, JsonErrorKind::InvalidNumber)),
        };
        if token.len() > self.limits.max_number_bytes {
            return Err(self.error_at(
                start,
                JsonErrorKind::NumberTooLong {
                    limit: self.limits.max_number_bytes,
                },
            ));
        }
        let parsed: f64 = match token.parse::<f64>() {
            Ok(value) => value,
            Err(_) => return Err(self.error_at(start, JsonErrorKind::InvalidNumber)),
        };
        if !parsed.is_finite() {
            return Err(self.error_at(start, JsonErrorKind::NumberOutOfRange));
        }
        if parsed == 0.0 {
            let mantissa_end = token.find(['e', 'E']).unwrap_or(token.len());
            let nonzero = token
                .as_bytes()
                .iter()
                .take(mantissa_end)
                .any(|&byte| matches!(byte, b'1'..=b'9'));
            if nonzero {
                return Err(self.error_at(start, JsonErrorKind::NumberOutOfRange));
            }
        }
        match JsonNumber::new(parsed) {
            Ok(number) => Ok(JsonValue::Number(number)),
            Err(_) => Err(self.error_at(start, JsonErrorKind::NumberOutOfRange)),
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, JsonError> {
        self.pos += 1;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            if items.len() >= self.limits.max_array_items {
                return Err(self.error(JsonErrorKind::ArrayTooLong {
                    limit: self.limits.max_array_items,
                }));
            }
            let value = self.parse_value(depth)?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                Some(_) => {
                    return Err(
                        self.error(JsonErrorKind::UnexpectedCharacter(self.char_at(self.pos)))
                    );
                }
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, JsonError> {
        self.pos += 1;
        self.skip_ws();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            let key_start = self.pos;
            match self.peek() {
                Some(b'"') => {}
                Some(_) => {
                    return Err(
                        self.error(JsonErrorKind::UnexpectedCharacter(self.char_at(self.pos)))
                    );
                }
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
            }
            let key = self.parse_string()?;
            if map.contains_key(&key) {
                return Err(self.error_at(key_start, JsonErrorKind::DuplicateObjectKey));
            }
            if map.len() >= self.limits.max_object_members {
                return Err(self.error_at(
                    key_start,
                    JsonErrorKind::ObjectTooManyMembers {
                        limit: self.limits.max_object_members,
                    },
                ));
            }
            self.skip_ws();
            match self.peek() {
                Some(b':') => self.pos += 1,
                Some(_) => {
                    return Err(
                        self.error(JsonErrorKind::UnexpectedCharacter(self.char_at(self.pos)))
                    );
                }
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
            }
            let value = self.parse_value(depth)?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                Some(_) => {
                    return Err(
                        self.error(JsonErrorKind::UnexpectedCharacter(self.char_at(self.pos)))
                    );
                }
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
            }
        }
    }
}

trait Sink {
    type Error;

    fn write_str(&mut self, text: &str) -> Result<(), Self::Error>;

    fn write_ascii(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;
}

struct StringSink<'a>(&'a mut String);

impl Sink for StringSink<'_> {
    type Error = Infallible;

    fn write_str(&mut self, text: &str) -> Result<(), Self::Error> {
        self.0.push_str(text);
        Ok(())
    }

    fn write_ascii(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        match std::str::from_utf8(bytes) {
            Ok(text) => self.0.push_str(text),
            Err(_) => {
                for &byte in bytes {
                    self.0.push(char::from(byte));
                }
            }
        }
        Ok(())
    }
}

struct IoSink<'a, W: Write + ?Sized> {
    writer: &'a mut W,
    buffer: [u8; 1024],
    len: usize,
}

impl<'a, W: Write + ?Sized> IoSink<'a, W> {
    fn new(writer: &'a mut W) -> Self {
        Self {
            writer,
            buffer: [0; 1024],
            len: 0,
        }
    }

    fn flush_buffer(&mut self) -> io::Result<()> {
        if self.len > 0 {
            self.writer.write_all(&self.buffer[..self.len])?;
            self.len = 0;
        }
        Ok(())
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if bytes.len() >= self.buffer.len() {
            self.flush_buffer()?;
            return self.writer.write_all(bytes);
        }
        if self.len.saturating_add(bytes.len()) > self.buffer.len() {
            self.flush_buffer()?;
        }
        let end = self.len + bytes.len();
        if let Some(destination) = self.buffer.get_mut(self.len..end) {
            destination.copy_from_slice(bytes);
            self.len = end;
        }
        Ok(())
    }
}

impl<W: Write + ?Sized> Sink for IoSink<'_, W> {
    type Error = io::Error;

    fn write_str(&mut self, text: &str) -> Result<(), Self::Error> {
        self.write_bytes(text.as_bytes())
    }

    fn write_ascii(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.write_bytes(bytes)
    }
}

fn serialize<S: Sink>(value: &JsonValue, sink: &mut S) -> Result<(), S::Error> {
    match value {
        JsonValue::Null => sink.write_ascii(b"null"),
        JsonValue::Bool(true) => sink.write_ascii(b"true"),
        JsonValue::Bool(false) => sink.write_ascii(b"false"),
        JsonValue::Number(number) => write_number(number.as_f64(), sink),
        JsonValue::String(text) => write_json_string(text, sink),
        JsonValue::Array(items) => {
            sink.write_ascii(b"[")?;
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    sink.write_ascii(b",")?;
                }
                serialize(item, sink)?;
            }
            sink.write_ascii(b"]")
        }
        JsonValue::Object(map) => {
            sink.write_ascii(b"{")?;
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    sink.write_ascii(b",")?;
                }
                write_json_string(key, sink)?;
                sink.write_ascii(b":")?;
                serialize(item, sink)?;
            }
            sink.write_ascii(b"}")
        }
    }
}

fn write_number<S: Sink>(value: f64, sink: &mut S) -> Result<(), S::Error> {
    match format_canonical_number(value) {
        Some(buffer) => sink.write_ascii(buffer.as_bytes()),
        None => {
            // Unreachable for finite f64 values; still emit a valid JSON number instead
            // of panicking if the assumption is ever violated.
            let fallback = format!("{value:e}");
            sink.write_ascii(fallback.as_bytes())
        }
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn write_json_string<S: Sink>(text: &str, sink: &mut S) -> Result<(), S::Error> {
    sink.write_ascii(b"\"")?;
    let bytes = text.as_bytes();
    let mut chunk_start = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'"' | b'\\' | 0x00..=0x1F => {
                if let Some(chunk) = text.get(chunk_start..index)
                    && !chunk.is_empty()
                {
                    sink.write_str(chunk)?;
                }
                match byte {
                    b'"' => sink.write_ascii(b"\\\"")?,
                    b'\\' => sink.write_ascii(b"\\\\")?,
                    0x08 => sink.write_ascii(b"\\b")?,
                    0x0C => sink.write_ascii(b"\\f")?,
                    b'\n' => sink.write_ascii(b"\\n")?,
                    b'\r' => sink.write_ascii(b"\\r")?,
                    b'\t' => sink.write_ascii(b"\\t")?,
                    other => {
                        let high = HEX
                            .get(usize::from((other >> 4) & 0x0F))
                            .copied()
                            .unwrap_or(b'0');
                        let low = HEX.get(usize::from(other & 0x0F)).copied().unwrap_or(b'0');
                        sink.write_ascii(&[b'\\', b'u', b'0', b'0', high, low])?;
                    }
                }
                chunk_start = index + 1;
            }
            _ => {}
        }
    }
    if let Some(chunk) = text.get(chunk_start..)
        && !chunk.is_empty()
    {
        sink.write_str(chunk)?;
    }
    sink.write_ascii(b"\"")
}

const NUMBER_BUF_LEN: usize = 64;

struct StackBuf {
    bytes: [u8; NUMBER_BUF_LEN],
    len: usize,
}

impl StackBuf {
    const fn new() -> Self {
        Self {
            bytes: [0; NUMBER_BUF_LEN],
            len: 0,
        }
    }

    fn push(&mut self, byte: u8) -> bool {
        if self.len >= self.bytes.len() {
            return false;
        }
        if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
            true
        } else {
            false
        }
    }

    fn extend(&mut self, bytes: &[u8]) -> bool {
        let Some(end) = self.len.checked_add(bytes.len()) else {
            return false;
        };
        if end > self.bytes.len() {
            return false;
        }
        if let Some(destination) = self.bytes.get_mut(self.len..end) {
            destination.copy_from_slice(bytes);
            self.len = end;
            true
        } else {
            false
        }
    }

    fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or(&[])
    }
}

impl fmt::Write for StackBuf {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.extend(text.as_bytes()) {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}

fn format_canonical_number(value: f64) -> Option<StackBuf> {
    let value = if value == 0.0 { 0.0 } else { value };
    let mut scientific = StackBuf::new();
    fmt::Write::write_fmt(&mut scientific, format_args!("{value:e}")).ok()?;
    let scientific_bytes = scientific.as_bytes();
    let mut index = 0usize;
    let negative = if scientific_bytes.first() == Some(&b'-') {
        index = 1;
        true
    } else {
        false
    };
    let exponent_pos = index.checked_add(
        scientific_bytes
            .get(index..)?
            .iter()
            .position(|&byte| byte == b'e')?,
    )?;
    let mantissa = scientific_bytes.get(index..exponent_pos)?;
    let mut digits = StackBuf::new();
    for &byte in mantissa {
        match byte {
            b'0'..=b'9' => {
                if !digits.push(byte) {
                    return None;
                }
            }
            b'.' => {}
            _ => return None,
        }
    }
    while digits.len > 1 && digits.bytes.get(digits.len - 1) == Some(&b'0') {
        digits.len -= 1;
    }
    let exponent_bytes = scientific_bytes.get(exponent_pos + 1..)?;
    let mut exponent_negative = false;
    let mut exponent_index = 0usize;
    match exponent_bytes.first() {
        Some(b'-') => {
            exponent_negative = true;
            exponent_index = 1;
        }
        Some(b'+') => exponent_index = 1,
        _ => {}
    }
    let mut exponent: i32 = 0;
    let mut saw_exponent_digit = false;
    for &byte in exponent_bytes.get(exponent_index..)? {
        match byte {
            b'0'..=b'9' => {
                saw_exponent_digit = true;
                exponent = exponent
                    .checked_mul(10)?
                    .checked_add(i32::from(byte - b'0'))?;
            }
            _ => return None,
        }
    }
    if !saw_exponent_digit {
        return None;
    }
    if exponent_negative {
        exponent = exponent.checked_neg()?;
    }
    let digit_slice = digits.as_bytes();
    let mut output = StackBuf::new();
    if digit_slice.len() == 1 && digit_slice.first() == Some(&b'0') {
        if !output.push(b'0') {
            return None;
        }
        return Some(output);
    }
    if negative && !output.push(b'-') {
        return None;
    }
    if (-6..21).contains(&exponent) {
        if exponent >= 0 {
            let integer_len = (exponent as usize) + 1;
            if digit_slice.len() > integer_len {
                if !output.extend(digit_slice.get(..integer_len)?) {
                    return None;
                }
                if !output.push(b'.') {
                    return None;
                }
                if !output.extend(digit_slice.get(integer_len..)?) {
                    return None;
                }
            } else {
                if !output.extend(digit_slice) {
                    return None;
                }
                let zeros = integer_len.checked_sub(digit_slice.len())?;
                for _ in 0..zeros {
                    if !output.push(b'0') {
                        return None;
                    }
                }
            }
        } else {
            if !output.extend(b"0.") {
                return None;
            }
            let zeros = (-exponent - 1) as usize;
            for _ in 0..zeros {
                if !output.push(b'0') {
                    return None;
                }
            }
            if !output.extend(digit_slice) {
                return None;
            }
        }
    } else {
        let first = *digit_slice.first()?;
        if !output.push(first) {
            return None;
        }
        if digit_slice.len() > 1 {
            if !output.push(b'.') {
                return None;
            }
            if !output.extend(digit_slice.get(1..)?) {
                return None;
            }
        }
        if !output.push(b'e') {
            return None;
        }
        if exponent < 0 {
            if !output.push(b'-') {
                return None;
            }
            write_unsigned(&mut output, exponent.checked_abs()? as u32)?;
        } else {
            write_unsigned(&mut output, exponent as u32)?;
        }
    }
    Some(output)
}

fn write_unsigned(output: &mut StackBuf, mut value: u32) -> Option<()> {
    if value == 0 {
        if !output.push(b'0') {
            return None;
        }
        return Some(());
    }
    let mut digits = [0u8; 10];
    let mut len = 0usize;
    while value > 0 {
        let digit = (value % 10) as u8;
        let slot = digits.get_mut(len)?;
        *slot = b'0' + digit;
        len += 1;
        value /= 10;
    }
    while len > 0 {
        len -= 1;
        let byte = *digits.get(len)?;
        if !output.push(byte) {
            return None;
        }
    }
    Some(())
}
