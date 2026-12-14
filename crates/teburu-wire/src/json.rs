//! JSON value model, parsing helpers, and deterministic canonical serialization
//! backed by [`serde_json`].
//!
//! # serde_json semantics
//!
//! The parser and serializer are [`serde_json`]'s strict RFC 8259 implementation:
//!
//! * **Duplicate object keys:** serde_json accepts duplicate keys and the **last value
//!   wins**. This differs from the earlier hand-rolled parser in this crate, which
//!   rejected duplicates. Schemas and DTO validation (for example the wild-corpus
//!   manifest loader's duplicate-ID/duplicate-path checks) must enforce uniqueness
//!   where the wire contract requires it.
//! * **Numbers:** integers are kept as `i64`/`u64` when possible and finite binary64
//!   floats otherwise. Numbers that overflow binary64 during parsing are rejected by
//!   serde_json. `-0.0` and `-0` parse as negative-zero floats.
//! * **Strings:** serde_json accepts all RFC 8259 escapes, including surrogate pairs,
//!   and emits UTF-8 with serde_json's standard minimal escaping. Raw control
//!   characters, invalid escapes, unpaired surrogates, and malformed UTF-8 are
//!   rejected.
//!
//! # Canonical encoding
//!
//! [`canonicalize_value`] and [`to_canonical_string`] produce compact JSON (no
//! insignificant whitespace) with deterministic object key order. `serde_json::Map`
//! is backed by a [`std::collections::BTreeMap`] by default, so keys are sorted in
//! UTF-8 byte order; this crate intentionally does not enable serde_json's
//! `preserve_order` feature.
//!
//! Canonicalization normalizes numeric zero values (including `-0.0`) to the integer
//! `0`, recursively through arrays and objects. Non-finite floating-point values
//! (`NaN`, `±Infinity`) are not representable and are rejected during canonical
//! serialization rather than being silently converted to `null`.
//!
//! # Limits
//!
//! Parsing checks [`JsonLimits::max_input_bytes`] before invoking serde_json and
//! checks the parsed value's container nesting depth against [`JsonLimits::max_depth`].
//! serde_json's own recursion limit (128) also applies while parsing, so deeply
//! nested hostile input fails closed before the post-parse depth check.

use std::fmt;
use std::io::{self, Write};

use serde::de::DeserializeOwned;
use serde::ser::{
    self, Impossible, Serialize, SerializeMap, SerializeSeq, SerializeStruct,
    SerializeStructVariant, SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
};

pub use serde_json::Map as JsonMap;
pub use serde_json::Number as JsonNumber;
pub use serde_json::Value as JsonValue;

/// Configurable resource limits for JSON parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonLimits {
    /// Maximum accepted input size in bytes.
    pub max_input_bytes: usize,
    /// Maximum container nesting depth. A top-level scalar has depth 0; a top-level
    /// array or object has depth 1. serde_json's built-in recursion limit (128) also
    /// applies during parsing.
    pub max_depth: usize,
}

impl JsonLimits {
    /// Default limits: 256 MiB input and nesting depth 128.
    pub const DEFAULT: Self = Self {
        max_input_bytes: 256 * 1024 * 1024,
        max_depth: 128,
    };
}

impl Default for JsonLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// An error returned while parsing or serializing JSON.
#[derive(Debug)]
pub enum JsonError {
    /// The input exceeds [`JsonLimits::max_input_bytes`].
    InputTooLarge {
        /// The configured limit that was exceeded.
        limit: usize,
        /// The actual input size in bytes.
        actual: usize,
    },
    /// Container nesting exceeds [`JsonLimits::max_depth`].
    DepthLimitExceeded {
        /// The configured limit that was exceeded.
        limit: usize,
        /// The first depth observed above the limit.
        depth: usize,
    },
    /// A non-finite floating-point value (`NaN` or an infinity) was serialized.
    NonFiniteNumber,
    /// A serialization constraint failed (for example, a non-string-like map key).
    Serialization(String),
    /// An error reported by serde_json.
    Serde(serde_json::Error),
}

impl JsonError {
    /// Returns the one-based line number for serde_json parse errors.
    #[must_use]
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Serde(source) => Some(source.line()),
            Self::InputTooLarge { .. }
            | Self::DepthLimitExceeded { .. }
            | Self::NonFiniteNumber
            | Self::Serialization(_) => None,
        }
    }

    /// Returns the one-based column number for serde_json parse errors.
    #[must_use]
    pub fn column(&self) -> Option<usize> {
        match self {
            Self::Serde(source) => Some(source.column()),
            Self::InputTooLarge { .. }
            | Self::DepthLimitExceeded { .. }
            | Self::NonFiniteNumber
            | Self::Serialization(_) => None,
        }
    }
}

impl fmt::Display for JsonError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { limit, actual } => {
                write!(
                    formatter,
                    "input exceeds maximum size of {limit} bytes (got {actual} bytes)"
                )
            }
            Self::DepthLimitExceeded { limit, depth } => {
                write!(
                    formatter,
                    "nesting depth {depth} exceeds maximum of {limit}"
                )
            }
            Self::NonFiniteNumber => formatter
                .write_str("JSON numbers must be finite (NaN and infinity are not allowed)"),
            Self::Serialization(message) => {
                write!(formatter, "cannot serialize JSON value: {message}")
            }
            Self::Serde(source) => source.fmt(formatter),
        }
    }
}

impl std::error::Error for JsonError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Serde(source) => Some(source),
            Self::InputTooLarge { .. }
            | Self::DepthLimitExceeded { .. }
            | Self::NonFiniteNumber
            | Self::Serialization(_) => None,
        }
    }
}

impl From<serde_json::Error> for JsonError {
    fn from(source: serde_json::Error) -> Self {
        Self::Serde(source)
    }
}

impl ser::Error for JsonError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Serialization(message.to_string())
    }
}

impl From<JsonError> for io::Error {
    fn from(error: JsonError) -> Self {
        match error {
            JsonError::Serde(source) => io::Error::from(source),
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        }
    }
}

fn check_input_size(input_len: usize, limits: &JsonLimits) -> Result<(), JsonError> {
    if input_len > limits.max_input_bytes {
        return Err(JsonError::InputTooLarge {
            limit: limits.max_input_bytes,
            actual: input_len,
        });
    }
    Ok(())
}

fn check_depth(value: &JsonValue, limit: usize) -> Result<(), JsonError> {
    let mut stack = vec![(value, 0usize)];
    while let Some((current, depth)) = stack.pop() {
        match current {
            JsonValue::Array(items) => {
                let next_depth = depth.saturating_add(1);
                if next_depth > limit {
                    return Err(JsonError::DepthLimitExceeded {
                        limit,
                        depth: next_depth,
                    });
                }
                for item in items {
                    stack.push((item, next_depth));
                }
            }
            JsonValue::Object(map) => {
                let next_depth = depth.saturating_add(1);
                if next_depth > limit {
                    return Err(JsonError::DepthLimitExceeded {
                        limit,
                        depth: next_depth,
                    });
                }
                for item in map.values() {
                    stack.push((item, next_depth));
                }
            }
            JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_) | JsonValue::String(_) => {}
        }
    }
    Ok(())
}

/// Parses a JSON document from UTF-8 text with explicit limits.
///
/// Duplicate object keys follow serde_json semantics: the last value wins.
///
/// # Errors
///
/// Returns a [`JsonError`] if `input` exceeds the limits or is not valid JSON.
pub fn parse_str(input: &str, limits: &JsonLimits) -> Result<JsonValue, JsonError> {
    check_input_size(input.len(), limits)?;
    let value = serde_json::from_str::<JsonValue>(input).map_err(JsonError::Serde)?;
    check_depth(&value, limits.max_depth)?;
    Ok(value)
}

/// Parses a JSON document from raw bytes with explicit limits.
///
/// Duplicate object keys follow serde_json semantics: the last value wins.
///
/// # Errors
///
/// Returns a [`JsonError`] if `input` is too large, not valid UTF-8, or not valid JSON
/// within `limits`.
pub fn parse_bytes(input: &[u8], limits: &JsonLimits) -> Result<JsonValue, JsonError> {
    check_input_size(input.len(), limits)?;
    let value = serde_json::from_slice::<JsonValue>(input).map_err(JsonError::Serde)?;
    check_depth(&value, limits.max_depth)?;
    Ok(value)
}

/// Decodes a typed value from UTF-8 JSON text with explicit limits.
///
/// The input is first parsed as a [`JsonValue`] to enforce input-size and depth
/// limits, then deserialized into `T`.
///
/// # Errors
///
/// Returns a [`JsonError`] if the input exceeds the limits, is not valid JSON, or does
/// not match the target type.
pub fn from_str<T: DeserializeOwned>(input: &str, limits: &JsonLimits) -> Result<T, JsonError> {
    let value = parse_str(input, limits)?;
    serde_json::from_value(value).map_err(JsonError::Serde)
}

/// Decodes a typed value from raw JSON bytes with explicit limits.
///
/// The input is first parsed as a [`JsonValue`] to enforce input-size and depth
/// limits, then deserialized into `T`.
///
/// # Errors
///
/// Returns a [`JsonError`] if the input exceeds the limits, is not valid UTF-8/JSON,
/// or does not match the target type.
pub fn from_slice<T: DeserializeOwned>(input: &[u8], limits: &JsonLimits) -> Result<T, JsonError> {
    let value = parse_bytes(input, limits)?;
    serde_json::from_value(value).map_err(JsonError::Serde)
}

/// Returns a canonicalized copy of `value`.
///
/// Object keys are ordered by serde_json's default `BTreeMap`-backed map, and numeric
/// zero values (including `-0.0`) are normalized to the integer `0` recursively.
#[must_use]
pub fn canonicalize_value(value: &JsonValue) -> JsonValue {
    match value {
        JsonValue::Null => JsonValue::Null,
        JsonValue::Bool(flag) => JsonValue::Bool(*flag),
        JsonValue::Number(number) => JsonValue::Number(canonical_number(number)),
        JsonValue::String(text) => JsonValue::String(text.clone()),
        JsonValue::Array(items) => JsonValue::Array(items.iter().map(canonicalize_value).collect()),
        JsonValue::Object(map) => {
            let mut canonical = JsonMap::new();
            for (key, item) in map {
                canonical.insert(key.clone(), canonicalize_value(item));
            }
            JsonValue::Object(canonical)
        }
    }
}

fn canonical_number(number: &JsonNumber) -> JsonNumber {
    if number.as_f64() == Some(0.0) {
        JsonNumber::from(0u64)
    } else {
        number.clone()
    }
}

/// Serializes `value` to a canonical JSON `String`.
///
/// The value is normalized into a [`JsonValue`] first so object keys are sorted and
/// numeric zero values are canonicalized. Non-finite floats are rejected.
///
/// # Errors
///
/// Returns a [`JsonError`] if `value` cannot be represented as JSON (for example,
/// contains `NaN` or an infinity).
pub fn to_canonical_string<T: Serialize + ?Sized>(value: &T) -> Result<String, JsonError> {
    let normalized = value.serialize(ValueSerializer::<false>)?;
    serde_json::to_string(&normalized).map_err(JsonError::Serde)
}

/// Serializes `value` to canonical JSON while preserving the distinction between
/// integer and floating-point zero (`0` vs `0.0`).
///
/// This uses the same compact, sorted-key, finite-number rules as
/// [`to_canonical_string`], except that floating-point zero values are emitted as
/// `0.0` rather than collapsed into the integer `0`. This is used by wire schemas
/// such as the Teburu bundle whose typed values distinguish integer and float
/// variants. Negative floating zero (`-0.0`) is normalized to `0.0` so equal
/// logical values produce identical bytes.
///
/// # Errors
///
/// Returns a [`JsonError`] if `value` cannot be represented as JSON (for example,
/// contains `NaN` or an infinity).
pub fn to_canonical_string_exact<T: Serialize + ?Sized>(value: &T) -> Result<String, JsonError> {
    let normalized = value.serialize(ValueSerializer::<true>)?;
    serde_json::to_string(&normalized).map_err(JsonError::Serde)
}

/// Writes canonical JSON while preserving the integer/float zero distinction.
///
/// See [`to_canonical_string_exact`] for the exact encoding rules.
///
/// # Errors
///
/// Returns a [`JsonError`] if `value` cannot be represented as JSON or `writer`
/// fails.
pub fn write_canonical_exact<T: Serialize + ?Sized, W: Write + ?Sized>(
    value: &T,
    writer: &mut W,
) -> Result<(), JsonError> {
    let normalized = value.serialize(ValueSerializer::<true>)?;
    serde_json::to_writer(writer, &normalized).map_err(JsonError::Serde)
}

/// Writes the canonical JSON encoding of `value` to `writer`.
///
/// The output is compact (no insignificant whitespace), has sorted object keys, and
/// normalizes numeric zero values to `0`. Non-finite floats are rejected.
///
/// # Errors
///
/// Returns a [`JsonError`] if `value` cannot be represented as JSON or `writer` fails.
pub fn write_canonical<T: Serialize + ?Sized, W: Write + ?Sized>(
    value: &T,
    writer: &mut W,
) -> Result<(), JsonError> {
    let normalized = value.serialize(ValueSerializer::<false>)?;
    serde_json::to_writer(writer, &normalized).map_err(JsonError::Serde)
}

/// Normalizes a `Serialize` value into a [`JsonValue`].
///
/// This is a thin serde-to-`serde_json::Value` adapter matching
/// `serde_json::to_value`'s object-key and number representation, with two wire
/// policy checks applied before text serialization: non-finite floats are rejected
/// (serde_json maps them to `null`) and numeric zero values are normalized to the
/// integer `0` (or to floating `0.0` when `EXACT_FLOAT_ZERO` is set). JSON text
/// output itself is still produced by `serde_json`.
struct ValueSerializer<const EXACT_FLOAT_ZERO: bool>;

impl<const EXACT_FLOAT_ZERO: bool> ser::Serializer for ValueSerializer<EXACT_FLOAT_ZERO> {
    type Ok = JsonValue;
    type Error = JsonError;
    type SerializeSeq = SeqSerializer<EXACT_FLOAT_ZERO>;
    type SerializeTuple = SeqSerializer<EXACT_FLOAT_ZERO>;
    type SerializeTupleStruct = SeqSerializer<EXACT_FLOAT_ZERO>;
    type SerializeTupleVariant = TupleVariantSerializer<EXACT_FLOAT_ZERO>;
    type SerializeMap = MapSerializer<EXACT_FLOAT_ZERO>;
    type SerializeStruct = MapSerializer<EXACT_FLOAT_ZERO>;
    type SerializeStructVariant = StructVariantSerializer<EXACT_FLOAT_ZERO>;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Bool(value))
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        self.serialize_i64(i64::from(value))
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        self.serialize_i64(i64::from(value))
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        self.serialize_i64(i64::from(value))
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Number(JsonNumber::from(value)))
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        JsonNumber::from_i128(value)
            .map(JsonValue::Number)
            .ok_or_else(|| JsonError::Serialization("i128 is outside the JSON number range".into()))
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        self.serialize_u64(u64::from(value))
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        self.serialize_u64(u64::from(value))
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        self.serialize_u64(u64::from(value))
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Number(JsonNumber::from(value)))
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        JsonNumber::from_u128(value)
            .map(JsonValue::Number)
            .ok_or_else(|| JsonError::Serialization("u128 is outside the JSON number range".into()))
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        self.serialize_f64(f64::from(value))
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        if !value.is_finite() {
            return Err(JsonError::NonFiniteNumber);
        }
        if value == 0.0 {
            if EXACT_FLOAT_ZERO {
                return JsonNumber::from_f64(0.0)
                    .map(JsonValue::Number)
                    .ok_or(JsonError::NonFiniteNumber);
            }
            return Ok(JsonValue::Number(JsonNumber::from(0u64)));
        }
        JsonNumber::from_f64(value)
            .map(JsonValue::Number)
            .ok_or(JsonError::NonFiniteNumber)
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::String(value.to_string()))
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::String(value.to_owned()))
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Array(
            value
                .iter()
                .map(|byte| JsonValue::Number(JsonNumber::from(u64::from(*byte))))
                .collect(),
        ))
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Null)
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Null)
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Null)
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::String(variant.to_owned()))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        let mut map = JsonMap::new();
        map.insert(variant.to_owned(), value.serialize(self)?);
        Ok(JsonValue::Object(map))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Ok(SeqSerializer {
            items: Vec::with_capacity(len.unwrap_or(0)),
        })
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.serialize_seq(Some(len))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.serialize_seq(Some(len))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Ok(TupleVariantSerializer {
            variant: variant.to_owned(),
            items: Vec::with_capacity(len),
        })
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Ok(MapSerializer {
            map: JsonMap::new(),
            next_key: None,
        })
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(MapSerializer {
            map: JsonMap::new(),
            next_key: None,
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Ok(StructVariantSerializer {
            variant: variant.to_owned(),
            map: JsonMap::new(),
        })
    }
}

struct SeqSerializer<const EXACT_FLOAT_ZERO: bool> {
    items: Vec<JsonValue>,
}

impl<const EXACT_FLOAT_ZERO: bool> SeqSerializer<EXACT_FLOAT_ZERO> {
    fn push<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), JsonError> {
        self.items
            .push(value.serialize(ValueSerializer::<EXACT_FLOAT_ZERO>)?);
        Ok(())
    }
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeSeq for SeqSerializer<EXACT_FLOAT_ZERO> {
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.push(value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Array(self.items))
    }
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeTuple for SeqSerializer<EXACT_FLOAT_ZERO> {
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.push(value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Array(self.items))
    }
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeTupleStruct for SeqSerializer<EXACT_FLOAT_ZERO> {
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.push(value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Array(self.items))
    }
}

struct TupleVariantSerializer<const EXACT_FLOAT_ZERO: bool> {
    variant: String,
    items: Vec<JsonValue>,
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeTupleVariant
    for TupleVariantSerializer<EXACT_FLOAT_ZERO>
{
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.items
            .push(value.serialize(ValueSerializer::<EXACT_FLOAT_ZERO>)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        let mut map = JsonMap::new();
        map.insert(self.variant, JsonValue::Array(self.items));
        Ok(JsonValue::Object(map))
    }
}

struct MapSerializer<const EXACT_FLOAT_ZERO: bool> {
    map: JsonMap<String, JsonValue>,
    next_key: Option<String>,
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeMap for MapSerializer<EXACT_FLOAT_ZERO> {
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Self::Error> {
        self.next_key = Some(key.serialize(KeySerializer)?);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let key = self.next_key.take().ok_or_else(|| {
            JsonError::Serialization("serialize_value called before serialize_key".into())
        })?;
        self.map
            .insert(key, value.serialize(ValueSerializer::<EXACT_FLOAT_ZERO>)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Object(self.map))
    }
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeStruct for MapSerializer<EXACT_FLOAT_ZERO> {
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.map.insert(
            key.to_owned(),
            value.serialize(ValueSerializer::<EXACT_FLOAT_ZERO>)?,
        );
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(JsonValue::Object(self.map))
    }
}

struct StructVariantSerializer<const EXACT_FLOAT_ZERO: bool> {
    variant: String,
    map: JsonMap<String, JsonValue>,
}

impl<const EXACT_FLOAT_ZERO: bool> SerializeStructVariant
    for StructVariantSerializer<EXACT_FLOAT_ZERO>
{
    type Ok = JsonValue;
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.map.insert(
            key.to_owned(),
            value.serialize(ValueSerializer::<EXACT_FLOAT_ZERO>)?,
        );
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        let mut outer = JsonMap::new();
        outer.insert(self.variant, JsonValue::Object(self.map));
        Ok(JsonValue::Object(outer))
    }
}

struct KeySerializer;

fn unsupported_key() -> JsonError {
    JsonError::Serialization("JSON object keys must serialize as strings".to_owned())
}

impl ser::Serializer for KeySerializer {
    type Ok = String;
    type Error = JsonError;
    type SerializeSeq = Impossible<String, JsonError>;
    type SerializeTuple = Impossible<String, JsonError>;
    type SerializeTupleStruct = Impossible<String, JsonError>;
    type SerializeTupleVariant = Impossible<String, JsonError>;
    type SerializeMap = Impossible<String, JsonError>;
    type SerializeStruct = Impossible<String, JsonError>;
    type SerializeStructVariant = Impossible<String, JsonError>;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        self.serialize_f64(f64::from(value))
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        if !value.is_finite() {
            return Err(JsonError::NonFiniteNumber);
        }
        if value == 0.0 {
            return Ok("0".to_owned());
        }
        Ok(JsonNumber::from_f64(value)
            .map(|number| number.to_string())
            .unwrap_or_else(|| "0".to_owned()))
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_owned())
    }

    fn serialize_bytes(self, _value: &[u8]) -> Result<Self::Ok, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        Ok(variant.to_owned())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Err(unsupported_key())
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Err(unsupported_key())
    }
}
