//! Direct streaming canonical JSON serializer avoiding intermediate
//! [`serde_json::Value`] trees while preserving exact canonical key order,
//! finite-number rejection, and zero normalization semantics.

use std::io::Write;

use serde::ser::{
    self, Impossible, Serialize, SerializeMap, SerializeSeq, SerializeStruct,
    SerializeStructVariant, SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
    Serializer as _,
};

use super::{JsonError, JsonNumber};

pub(super) fn write_canonical_inner<T: Serialize + ?Sized, W: Write + ?Sized, const EXACT: bool>(
    value: &T,
    writer: &mut W,
) -> Result<(), JsonError> {
    let mut scratch = CanonicalScratch::default();
    value.serialize(CanonicalSerializer::<W, EXACT> {
        writer,
        scratch: &mut scratch,
    })
}

fn write_raw<W: Write + ?Sized>(writer: &mut W, bytes: &[u8]) -> Result<(), JsonError> {
    writer
        .write_all(bytes)
        .map_err(|error| JsonError::Serde(serde_json::Error::io(error)))
}

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

fn write_json_str<W: Write + ?Sized>(writer: &mut W, value: &str) -> Result<(), JsonError> {
    let bytes = value.as_bytes();
    write_raw(writer, b"\"")?;
    let mut start = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        let escaped: &[u8] = match byte {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            0x08 => b"\\b",
            0x0c => b"\\f",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0x00..=0x1f => {
                if start < index {
                    write_raw(writer, &bytes[start..index])?;
                }
                let seq = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX_LOWER[(byte >> 4) as usize],
                    HEX_LOWER[(byte & 0x0f) as usize],
                ];
                write_raw(writer, &seq)?;
                start = index + 1;
                continue;
            }
            _ => continue,
        };
        if start < index {
            write_raw(writer, &bytes[start..index])?;
        }
        write_raw(writer, escaped)?;
        start = index + 1;
    }
    if start < bytes.len() {
        write_raw(writer, &bytes[start..])?;
    }
    write_raw(writer, b"\"")
}

fn write_u64<W: Write + ?Sized>(writer: &mut W, mut value: u64) -> Result<(), JsonError> {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    write_raw(writer, &buf[pos..])
}

fn write_i64<W: Write + ?Sized>(writer: &mut W, value: i64) -> Result<(), JsonError> {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    let negative = value < 0;
    let mut mag = value.unsigned_abs();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (mag % 10) as u8;
        mag /= 10;
        if mag == 0 {
            break;
        }
    }
    if negative {
        pos -= 1;
        buf[pos] = b'-';
    }
    write_raw(writer, &buf[pos..])
}

fn write_f64<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool>(
    writer: &mut W,
    value: f64,
) -> Result<(), JsonError> {
    if !value.is_finite() {
        return Err(JsonError::NonFiniteNumber);
    }
    if value == 0.0 {
        return write_raw(writer, if EXACT_FLOAT_ZERO { b"0.0" } else { b"0" });
    }
    let mut serializer = serde_json::Serializer::new(&mut *writer);
    serializer.serialize_f64(value).map_err(JsonError::Serde)
}

#[derive(Default)]
struct CanonicalScratch {
    buf_pool: Vec<Vec<u8>>,
    struct_pool: Vec<Vec<(&'static str, usize, usize)>>,
    map_pool: Vec<Vec<(String, usize, usize)>>,
}

impl CanonicalScratch {
    fn take_buf(&mut self) -> Vec<u8> {
        self.buf_pool.pop().map_or_else(Vec::new, |mut buf| {
            buf.clear();
            buf
        })
    }

    fn put_buf(&mut self, buf: Vec<u8>) {
        self.buf_pool.push(buf);
    }

    fn take_struct_entries(&mut self, len: usize) -> Vec<(&'static str, usize, usize)> {
        self.struct_pool.pop().map_or_else(
            || Vec::with_capacity(len),
            |mut entries| {
                entries.clear();
                entries
            },
        )
    }

    fn put_struct_entries(&mut self, entries: Vec<(&'static str, usize, usize)>) {
        self.struct_pool.push(entries);
    }

    fn take_map_entries(&mut self, len: Option<usize>) -> Vec<(String, usize, usize)> {
        self.map_pool.pop().map_or_else(
            || Vec::with_capacity(len.unwrap_or(0)),
            |mut entries| {
                entries.clear();
                entries
            },
        )
    }

    fn put_map_entries(&mut self, entries: Vec<(String, usize, usize)>) {
        self.map_pool.push(entries);
    }
}

fn write_sorted_entries<W: Write + ?Sized, K: AsRef<str> + Ord>(
    writer: &mut W,
    buf: &[u8],
    entries: &mut [(K, usize, usize)],
) -> Result<(), JsonError> {
    write_raw(writer, b"{")?;
    let sorted = entries.windows(2).all(|pair| pair[0].0 < pair[1].0);
    if !sorted {
        entries.sort_by(|left, right| left.0.cmp(&right.0));
    }
    let mut first = true;
    for index in 0..entries.len() {
        let (key, start, end) = &entries[index];
        // Stable sort preserves emission order on duplicate keys; keep last value.
        if entries
            .get(index + 1)
            .is_some_and(|next| next.0.as_ref() == key.as_ref())
        {
            continue;
        }
        if !first {
            write_raw(writer, b",")?;
        }
        first = false;
        write_json_str(writer, key.as_ref())?;
        write_raw(writer, b":")?;
        write_raw(writer, &buf[*start..*end])?;
    }
    write_raw(writer, b"}")
}

struct CanonicalSerializer<'a, W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> {
    writer: &'a mut W,
    scratch: &'a mut CanonicalScratch,
}

impl<'a, W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> ser::Serializer
    for CanonicalSerializer<'a, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;
    type SerializeSeq = SeqWriter<'a, W, EXACT_FLOAT_ZERO>;
    type SerializeTuple = SeqWriter<'a, W, EXACT_FLOAT_ZERO>;
    type SerializeTupleStruct = SeqWriter<'a, W, EXACT_FLOAT_ZERO>;
    type SerializeTupleVariant = TupleVariantWriter<'a, W, EXACT_FLOAT_ZERO>;
    type SerializeMap = MapWriter<'a, W, EXACT_FLOAT_ZERO>;
    type SerializeStruct = StructWriter<'a, W, EXACT_FLOAT_ZERO>;
    type SerializeStructVariant = StructWriter<'a, W, EXACT_FLOAT_ZERO>;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, if value { b"true" } else { b"false" })
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        write_i64(self.writer, i64::from(value))
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        write_i64(self.writer, i64::from(value))
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        write_i64(self.writer, i64::from(value))
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        write_i64(self.writer, value)
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        if JsonNumber::from_i128(value).is_none() {
            return Err(JsonError::Serialization(
                "i128 is outside the JSON number range".into(),
            ));
        }
        let mut serializer = serde_json::Serializer::new(&mut *self.writer);
        serializer.serialize_i128(value).map_err(JsonError::Serde)
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        write_u64(self.writer, u64::from(value))
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        write_u64(self.writer, u64::from(value))
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        write_u64(self.writer, u64::from(value))
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        write_u64(self.writer, value)
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        if JsonNumber::from_u128(value).is_none() {
            return Err(JsonError::Serialization(
                "u128 is outside the JSON number range".into(),
            ));
        }
        let mut serializer = serde_json::Serializer::new(&mut *self.writer);
        serializer.serialize_u128(value).map_err(JsonError::Serde)
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        write_f64::<W, EXACT_FLOAT_ZERO>(self.writer, f64::from(value))
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        write_f64::<W, EXACT_FLOAT_ZERO>(self.writer, value)
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        let mut buf = [0u8; 4];
        write_json_str(self.writer, value.encode_utf8(&mut buf))
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        write_json_str(self.writer, value)
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Self::Ok, Self::Error> {
        let mut seq = self.serialize_seq(Some(value.len()))?;
        for byte in value {
            SerializeSeq::serialize_element(&mut seq, byte)?;
        }
        SerializeSeq::end(seq)
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"null")
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"null")
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"null")
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        write_json_str(self.writer, variant)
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
        write_raw(self.writer, b"{")?;
        write_json_str(self.writer, variant)?;
        write_raw(self.writer, b":")?;
        value.serialize(CanonicalSerializer::<W, EXACT_FLOAT_ZERO> {
            writer: self.writer,
            scratch: self.scratch,
        })?;
        write_raw(self.writer, b"}")
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        write_raw(self.writer, b"[")?;
        Ok(SeqWriter {
            writer: self.writer,
            scratch: self.scratch,
            first: true,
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
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        write_raw(self.writer, b"{")?;
        write_json_str(self.writer, variant)?;
        write_raw(self.writer, b":[")?;
        Ok(TupleVariantWriter {
            writer: self.writer,
            scratch: self.scratch,
            first: true,
        })
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        let entries = self.scratch.take_map_entries(len);
        let buf = self.scratch.take_buf();
        Ok(MapWriter {
            writer: self.writer,
            scratch: self.scratch,
            entries,
            buf,
            next_key: None,
        })
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        let entries = self.scratch.take_struct_entries(len);
        let buf = self.scratch.take_buf();
        Ok(StructWriter {
            writer: self.writer,
            scratch: self.scratch,
            wrapper_variant: None,
            entries,
            buf,
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        let entries = self.scratch.take_struct_entries(len);
        let buf = self.scratch.take_buf();
        Ok(StructWriter {
            writer: self.writer,
            scratch: self.scratch,
            wrapper_variant: Some(variant),
            entries,
            buf,
        })
    }
}

struct SeqWriter<'a, W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> {
    writer: &'a mut W,
    scratch: &'a mut CanonicalScratch,
    first: bool,
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SeqWriter<'_, W, EXACT_FLOAT_ZERO> {
    fn write_item<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), JsonError> {
        if !self.first {
            write_raw(self.writer, b",")?;
        }
        self.first = false;
        value.serialize(CanonicalSerializer::<W, EXACT_FLOAT_ZERO> {
            writer: self.writer,
            scratch: self.scratch,
        })
    }
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeSeq
    for SeqWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.write_item(value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"]")
    }
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeTuple
    for SeqWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.write_item(value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"]")
    }
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeTupleStruct
    for SeqWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.write_item(value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"]")
    }
}

struct TupleVariantWriter<'a, W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> {
    writer: &'a mut W,
    scratch: &'a mut CanonicalScratch,
    first: bool,
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeTupleVariant
    for TupleVariantWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        if !self.first {
            write_raw(self.writer, b",")?;
        }
        self.first = false;
        value.serialize(CanonicalSerializer::<W, EXACT_FLOAT_ZERO> {
            writer: self.writer,
            scratch: self.scratch,
        })
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        write_raw(self.writer, b"]}")
    }
}

struct MapWriter<'a, W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> {
    writer: &'a mut W,
    scratch: &'a mut CanonicalScratch,
    entries: Vec<(String, usize, usize)>,
    buf: Vec<u8>,
    next_key: Option<String>,
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeMap
    for MapWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Self::Error> {
        self.next_key = Some(key.serialize(KeySerializer)?);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let key = self.next_key.take().ok_or_else(|| {
            JsonError::Serialization("serialize_value called before serialize_key".into())
        })?;
        let start = self.buf.len();
        value.serialize(CanonicalSerializer::<Vec<u8>, EXACT_FLOAT_ZERO> {
            writer: &mut self.buf,
            scratch: self.scratch,
        })?;
        let end = self.buf.len();
        self.entries.push((key, start, end));
        Ok(())
    }

    fn serialize_entry<K: Serialize + ?Sized, V: Serialize + ?Sized>(
        &mut self,
        key: &K,
        value: &V,
    ) -> Result<(), Self::Error> {
        let key = key.serialize(KeySerializer)?;
        let start = self.buf.len();
        value.serialize(CanonicalSerializer::<Vec<u8>, EXACT_FLOAT_ZERO> {
            writer: &mut self.buf,
            scratch: self.scratch,
        })?;
        let end = self.buf.len();
        self.entries.push((key, start, end));
        Ok(())
    }

    fn end(mut self) -> Result<Self::Ok, Self::Error> {
        let result = write_sorted_entries(self.writer, &self.buf, &mut self.entries);
        self.scratch.put_buf(self.buf);
        self.scratch.put_map_entries(self.entries);
        result
    }
}

struct StructWriter<'a, W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> {
    writer: &'a mut W,
    scratch: &'a mut CanonicalScratch,
    wrapper_variant: Option<&'static str>,
    entries: Vec<(&'static str, usize, usize)>,
    buf: Vec<u8>,
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeStruct
    for StructWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let start = self.buf.len();
        value.serialize(CanonicalSerializer::<Vec<u8>, EXACT_FLOAT_ZERO> {
            writer: &mut self.buf,
            scratch: self.scratch,
        })?;
        let end = self.buf.len();
        self.entries.push((key, start, end));
        Ok(())
    }

    fn end(mut self) -> Result<Self::Ok, Self::Error> {
        let result = (|| {
            if let Some(variant) = self.wrapper_variant {
                write_raw(self.writer, b"{")?;
                write_json_str(self.writer, variant)?;
                write_raw(self.writer, b":")?;
            }
            write_sorted_entries(self.writer, &self.buf, &mut self.entries)?;
            if self.wrapper_variant.is_some() {
                write_raw(self.writer, b"}")?;
            }
            Ok(())
        })();
        self.scratch.put_buf(self.buf);
        self.scratch.put_struct_entries(self.entries);
        result
    }
}

impl<W: Write + ?Sized, const EXACT_FLOAT_ZERO: bool> SerializeStructVariant
    for StructWriter<'_, W, EXACT_FLOAT_ZERO>
{
    type Ok = ();
    type Error = JsonError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        SerializeStruct::serialize_field(self, key, value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        SerializeStruct::end(self)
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
        Ok(JsonNumber::from_f64(value).map_or_else(|| "0".to_owned(), |number| number.to_string()))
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
