//! Hardened streaming XML scanning helpers for OPC metadata parts, worksheets,
//! and lossless patching.
//!
//! The parser is configured to reject DTDs and mismatched tags and never
//! resolves external entities. Nesting depth is bounded by
//! [`teburu_core::Limits::max_xml_depth`]. UTF-8 (with or without BOM) and
//! UTF-16 LE/BE input are decoded without lossy replacement; unsupported
//! declared encodings fail closed with a typed error.

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use teburu_core::Limits;

use crate::error::{OoxmlError, OoxmlResult};

/// Physical XML encoding detected for an input part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XmlEncoding {
    /// UTF-8 without BOM.
    Utf8,
    /// UTF-8 with a leading BOM.
    Utf8Bom,
    /// UTF-16 little-endian (with or without BOM).
    Utf16Le,
    /// UTF-16 big-endian (with or without BOM).
    Utf16Be,
}

impl XmlEncoding {
    /// Returns whether this encoding is UTF-16.
    pub(crate) const fn is_utf16(self) -> bool {
        matches!(self, Self::Utf16Le | Self::Utf16Be)
    }

    /// Returns the number of raw BOM bytes preceding the decoded text.
    pub(crate) const fn bom_len(self) -> usize {
        match self {
            Self::Utf8 => 0,
            Self::Utf8Bom => 3,
            Self::Utf16Le | Self::Utf16Be => 2,
        }
    }

    /// Encodes a UTF-8 replacement string in this physical encoding.
    pub(crate) fn encode_str(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 | Self::Utf8Bom => text.as_bytes().to_vec(),
            Self::Utf16Le => encode_utf16(text, true),
            Self::Utf16Be => encode_utf16(text, false),
        }
    }

    /// Decodes a decoded-UTF-8 fragment that was extracted from raw input in
    /// this encoding (excluding any BOM).
    pub(crate) fn decode_fragment(self, part: &str, bytes: &[u8]) -> OoxmlResult<String> {
        match self {
            Self::Utf8 | Self::Utf8Bom => {
                std::str::from_utf8(bytes)
                    .map(str::to_owned)
                    .map_err(|error| OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: error.valid_up_to() as u64,
                        detail: format!("invalid UTF-8: {error}"),
                    })
            }
            Self::Utf16Le => decode_utf16(part, bytes, 0, true),
            Self::Utf16Be => decode_utf16(part, bytes, 0, false),
        }
    }
}

fn encode_utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        let encoded = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&encoded);
    }
    bytes
}

fn decode_utf16(
    part: &str,
    bytes: &[u8],
    bom_len: usize,
    little_endian: bool,
) -> OoxmlResult<String> {
    if !(bytes.len().saturating_sub(bom_len)).is_multiple_of(2) {
        return Err(OoxmlError::Xml {
            part: part.to_owned(),
            offset: bytes.len() as u64,
            detail: "UTF-16 XML has an odd byte length".to_owned(),
        });
    }
    let mut text = String::with_capacity(bytes.len() / 2);
    let mut index = bom_len;
    let read_unit = |at: usize| -> u16 {
        let pair = [bytes[at], bytes[at + 1]];
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    };
    while index < bytes.len() {
        let first = read_unit(index);
        let unit_start = index;
        index += 2;
        let scalar = if (0xD800..=0xDBFF).contains(&first) {
            if index >= bytes.len() {
                return Err(OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: unit_start as u64,
                    detail: "unpaired high surrogate in UTF-16 XML".to_owned(),
                });
            }
            let second = read_unit(index);
            if !(0xDC00..=0xDFFF).contains(&second) {
                return Err(OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: unit_start as u64,
                    detail: "invalid surrogate pair in UTF-16 XML".to_owned(),
                });
            }
            index += 2;
            0x1_0000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00)
        } else if (0xDC00..=0xDFFF).contains(&first) {
            return Err(OoxmlError::Xml {
                part: part.to_owned(),
                offset: unit_start as u64,
                detail: "unpaired low surrogate in UTF-16 XML".to_owned(),
            });
        } else {
            u32::from(first)
        };
        let Some(character) = char::from_u32(scalar) else {
            return Err(OoxmlError::Xml {
                part: part.to_owned(),
                offset: unit_start as u64,
                detail: "invalid UTF-16 scalar value".to_owned(),
            });
        };
        text.push(character);
    }
    Ok(text)
}

enum DecodedText<'a> {
    Borrowed(&'a str),
    Owned(String),
}

impl DecodedText<'_> {
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Owned(text) => text.as_str(),
        }
    }
}

struct DecodedXml<'a> {
    encoding: XmlEncoding,
    text: DecodedText<'a>,
}

impl<'a> DecodedXml<'a> {
    fn decode(part: &str, xml: &'a [u8]) -> OoxmlResult<Self> {
        // Reject UTF-32 BOMs explicitly; OOXML parts are UTF-8/UTF-16 in the
        // supported set.
        if xml.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || xml.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
        {
            return Err(OoxmlError::UnsupportedXmlEncoding {
                part: part.to_owned(),
                detail: "UTF-32 XML is not supported".to_owned(),
            });
        }
        if xml.starts_with(&[0xEF, 0xBB, 0xBF]) {
            let text = std::str::from_utf8(&xml[3..]).map_err(|error| OoxmlError::Xml {
                part: part.to_owned(),
                offset: 3 + error.valid_up_to() as u64,
                detail: format!("invalid UTF-8 after BOM: {error}"),
            })?;
            return Ok(Self {
                encoding: XmlEncoding::Utf8Bom,
                text: DecodedText::Borrowed(text),
            });
        }
        if xml.starts_with(&[0xFF, 0xFE]) {
            return Ok(Self {
                encoding: XmlEncoding::Utf16Le,
                text: DecodedText::Owned(decode_utf16(part, xml, 2, true)?),
            });
        }
        if xml.starts_with(&[0xFE, 0xFF]) {
            return Ok(Self {
                encoding: XmlEncoding::Utf16Be,
                text: DecodedText::Owned(decode_utf16(part, xml, 2, false)?),
            });
        }
        // BOM-less UTF-16 XML starts with "<" as a 16-bit code unit.
        if xml.starts_with(&[0x3C, 0x00]) {
            return Ok(Self {
                encoding: XmlEncoding::Utf16Le,
                text: DecodedText::Owned(decode_utf16(part, xml, 0, true)?),
            });
        }
        if xml.starts_with(&[0x00, 0x3C]) {
            return Ok(Self {
                encoding: XmlEncoding::Utf16Be,
                text: DecodedText::Owned(decode_utf16(part, xml, 0, false)?),
            });
        }
        let text = std::str::from_utf8(xml).map_err(|error| OoxmlError::Xml {
            part: part.to_owned(),
            offset: error.valid_up_to() as u64,
            detail: format!("invalid UTF-8: {error}"),
        })?;
        Ok(Self {
            encoding: XmlEncoding::Utf8,
            text: DecodedText::Borrowed(text),
        })
    }

    fn as_str(&self) -> &str {
        self.text.as_str()
    }
}

struct RawOffsetMapper<'a> {
    encoding: XmlEncoding,
    text: &'a str,
    decoded_pos: usize,
    raw_pos: usize,
}

impl<'a> RawOffsetMapper<'a> {
    fn new(encoding: XmlEncoding, text: &'a str) -> Self {
        Self {
            encoding,
            text,
            decoded_pos: 0,
            raw_pos: encoding.bom_len(),
        }
    }

    fn map_to(&mut self, target: usize) -> OoxmlResult<usize> {
        if target < self.decoded_pos || target > self.text.len() {
            return Err(OoxmlError::Xml {
                part: String::new(),
                offset: target as u64,
                detail: "XML parser position moved outside the decoded input".to_owned(),
            });
        }
        if !self.encoding.is_utf16() {
            self.decoded_pos = target;
            self.raw_pos = self.encoding.bom_len() + target;
            return Ok(self.raw_pos);
        }
        while self.decoded_pos < target {
            let Some(character) = self.text[self.decoded_pos..].chars().next() else {
                break;
            };
            let next = self.decoded_pos + character.len_utf8();
            if next > target {
                return Err(OoxmlError::Xml {
                    part: String::new(),
                    offset: target as u64,
                    detail: "XML parser position split a UTF-8 character".to_owned(),
                });
            }
            self.raw_pos += utf16_raw_len(character);
            self.decoded_pos = next;
        }
        Ok(self.raw_pos)
    }
}

fn utf16_raw_len(character: char) -> usize {
    if u32::from(character) > 0xFFFF { 4 } else { 2 }
}

/// Raw byte offsets and physical encoding of a single XML event.
#[derive(Debug, Clone, Copy)]
pub(crate) struct XmlEventSpan {
    /// Physical encoding of the original input.
    pub(crate) encoding: XmlEncoding,
    /// Start of the event in the original raw bytes.
    pub(crate) raw_start: usize,
    /// End of the event in the original raw bytes.
    pub(crate) raw_end: usize,
}

fn raw_offset_for_decoded(encoding: XmlEncoding, text: &str, target: usize) -> usize {
    if !encoding.is_utf16() {
        return encoding.bom_len() + target.min(text.len());
    }
    let target = target.min(text.len());
    let mut raw = encoding.bom_len();
    let mut position = 0usize;
    while position < target {
        let Some(character) = text[position..].chars().next() else {
            break;
        };
        let next = position + character.len_utf8();
        if next > target {
            break;
        }
        raw += utf16_raw_len(character);
        position = next;
    }
    raw
}

fn validate_decl_encoding(
    part: &str,
    encoding: XmlEncoding,
    declared: &str,
    raw_offset: usize,
) -> OoxmlResult<()> {
    let normalized = declared.trim().to_ascii_lowercase();
    let supported = if encoding.is_utf16() {
        matches!(
            normalized.as_str(),
            "utf-16" | "utf16" | "utf-16le" | "utf16le" | "utf-16be" | "utf16be" | "ucs-2"
        )
    } else {
        matches!(normalized.as_str(), "utf-8" | "utf8" | "us-ascii" | "ascii")
    };
    if supported {
        return Ok(());
    }
    Err(OoxmlError::UnsupportedXmlEncoding {
        part: part.to_owned(),
        detail: format!(
            "declared XML encoding {declared:?} is not compatible with detected {} input",
            if encoding.is_utf16() {
                "UTF-16"
            } else {
                "UTF-8"
            }
        ),
    })
    .map_err(|mut error| {
        if let OoxmlError::UnsupportedXmlEncoding { detail, .. } = &mut error {
            detail.push_str(&format!(" at byte {raw_offset}"));
        }
        error
    })
}

/// Streams XML events with raw byte spans and hardened configuration.
///
/// The callback receives the event, its element depth, and a span describing
/// the exact raw byte range of the event in the original input. DTDs are
/// rejected, depth is bounded, mismatched tags are rejected, and a single
/// complete root element is required.
pub(crate) fn visit_xml_events<F>(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    mut on_event: F,
) -> OoxmlResult<()>
where
    F: FnMut(&Event<'_>, u32, XmlEventSpan) -> OoxmlResult<()>,
{
    let decoded = DecodedXml::decode(part, xml)?;
    let encoding = decoded.encoding;
    let text = decoded.as_str();
    let mut reader = Reader::from_str(text);
    {
        let config = reader.config_mut();
        config.check_end_names = true;
        config.check_comments = true;
        config.allow_dangling_amp = false;
        config.allow_unmatched_ends = false;
        config.expand_empty_elements = false;
        config.trim_text(false);
    }

    let mut mapper = RawOffsetMapper::new(encoding, text);
    let mut depth: u32 = 0;
    let mut saw_root = false;
    let mut finished_root = false;
    let mut saw_declaration = false;

    loop {
        let decoded_start = reader.buffer_position() as usize;
        let raw_start = mapper.map_to(decoded_start).map_err(|error| match error {
            OoxmlError::Xml { detail, .. } => OoxmlError::Xml {
                part: part.to_owned(),
                offset: raw_offset_for_decoded(encoding, text, decoded_start) as u64,
                detail,
            },
            other => other,
        })?;

        let event = match reader.read_event() {
            Ok(event) => event,
            Err(error) => {
                let error_pos = reader.error_position() as usize;
                return Err(OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: raw_offset_for_decoded(encoding, text, error_pos) as u64,
                    detail: error.to_string(),
                });
            }
        };
        let decoded_end = reader.buffer_position() as usize;
        let raw_end = mapper.map_to(decoded_end).unwrap_or(raw_start);
        let span = XmlEventSpan {
            encoding,
            raw_start,
            raw_end,
        };

        if let Event::Decl(declaration) = &event
            && !saw_declaration
        {
            saw_declaration = true;
            match declaration.encoding() {
                Some(Ok(value)) => {
                    validate_decl_encoding(part, encoding, value.as_ref(), raw_start)?;
                }
                Some(Err(error)) => {
                    return Err(OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: raw_start as u64,
                        detail: format!("invalid XML declaration encoding: {error}"),
                    });
                }
                None => {}
            }
        }

        match &event {
            Event::DocType(_) => {
                return Err(OoxmlError::DtdForbidden {
                    part: part.to_owned(),
                });
            }
            Event::Start(_) => {
                if finished_root || (depth == 0 && saw_root) {
                    return Err(OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: raw_start as u64,
                        detail: "multiple root elements".to_owned(),
                    });
                }
                if depth == 0 {
                    saw_root = true;
                }
                depth = depth.saturating_add(1);
                if depth > limits.max_xml_depth {
                    return Err(OoxmlError::XmlDepthExceeded {
                        part: part.to_owned(),
                        limit: limits.max_xml_depth,
                    });
                }
                on_event(&event, depth, span)?;
            }
            Event::Empty(_) => {
                if depth == 0 {
                    if saw_root {
                        return Err(OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: raw_start as u64,
                            detail: "multiple root elements".to_owned(),
                        });
                    }
                    saw_root = true;
                    finished_root = true;
                }
                let node_depth = depth.saturating_add(1);
                if node_depth > limits.max_xml_depth {
                    return Err(OoxmlError::XmlDepthExceeded {
                        part: part.to_owned(),
                        limit: limits.max_xml_depth,
                    });
                }
                on_event(&event, node_depth, span)?;
            }
            Event::End(_) => {
                if depth == 0 {
                    return Err(OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: raw_start as u64,
                        detail: "unmatched end tag".to_owned(),
                    });
                }
                on_event(&event, depth, span)?;
                depth -= 1;
                if depth == 0 {
                    finished_root = true;
                }
            }
            Event::Eof => break,
            Event::Decl(_)
            | Event::Comment(_)
            | Event::PI(_)
            | Event::Text(_)
            | Event::CData(_)
            | Event::GeneralRef(_) => {
                on_event(&event, depth, span)?;
            }
        }
    }

    if !saw_root || depth != 0 {
        return Err(OoxmlError::Xml {
            part: part.to_owned(),
            offset: raw_offset_for_decoded(encoding, text, text.len()) as u64,
            detail: "document has no complete root element".to_owned(),
        });
    }
    Ok(())
}

/// Streams XML events with hardened configuration: DTDs rejected, depth
/// bounded by [`Limits::max_xml_depth`], mismatched tags rejected, and a
/// single complete root element required.
///
/// `depth` passed to `on_event` is the element nesting depth: for `Start` and
/// `Empty` it is the depth of the opened element, for `End` it is the depth of
/// the element being closed (before it is popped), and for text/CDATA/entity
/// events it is the depth of the enclosing element. `position` is the raw byte
/// offset at the start of the event in the original input.
pub(crate) fn read_xml_events<F>(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    mut on_event: F,
) -> OoxmlResult<()>
where
    F: FnMut(&Event<'_>, u32, u64) -> OoxmlResult<()>,
{
    visit_xml_events(part, xml, limits, |event, depth, span| {
        on_event(event, depth, span.raw_start as u64)
    })
}

/// Scans an XML document with bounded nesting depth and calls `on_node` for
/// every start or empty element.
///
/// `position` is the raw byte offset at the start of the element. Only a
/// single root element is accepted, and DTD (`DOCTYPE`) declarations are
/// rejected.
pub(crate) fn scan_xml<F>(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    mut on_node: F,
) -> OoxmlResult<()>
where
    F: FnMut(&BytesStart<'_>, u32, u64) -> OoxmlResult<()>,
{
    read_xml_events(part, xml, limits, |event, depth, position| {
        if let Event::Start(element) | Event::Empty(element) = event {
            on_node(element, depth, position)?;
        }
        Ok(())
    })
}

/// Appends textual XML content from `Text`, `CData`, and entity-reference
/// events to `out`. Entities outside the five predefined XML entities and
/// numeric character references are rejected (DTDs are forbidden).
pub(crate) fn append_xml_text(
    part: &str,
    event: &Event<'_>,
    position: u64,
    out: &mut String,
) -> OoxmlResult<()> {
    match event {
        Event::Text(text) => {
            out.push_str(&text.xml_content(XmlVersion::Implicit1_0));
        }
        Event::CData(data) => {
            out.push_str(&data.xml_content(XmlVersion::Implicit1_0));
        }
        Event::GeneralRef(reference) => {
            let resolved = reference
                .resolve_char_ref()
                .map_err(|error| OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: position,
                    detail: format!("invalid character reference: {error}"),
                })?;
            if let Some(ch) = resolved {
                out.push(ch);
            } else {
                let name: &str = reference.as_ref();
                match name {
                    "amp" => out.push('&'),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "quot" => out.push('"'),
                    "apos" => out.push('\''),
                    other => {
                        return Err(OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: position,
                            detail: format!("unknown entity reference '&{other};'"),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Returns a normalized attribute value matched by local name (ignoring any
/// namespace prefix), or `None` when the attribute is absent.
pub(crate) fn attribute_local_value(
    part: &str,
    element: &BytesStart<'_>,
    local_name: &str,
    position: u64,
) -> OoxmlResult<Option<String>> {
    let mut found = None;
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| OoxmlError::Xml {
            part: part.to_owned(),
            offset: position,
            detail: format!("invalid attribute: {error}"),
        })?;
        let raw_key = attribute.key.as_ref();
        let local = raw_key.rsplit_once(':').map_or(raw_key, |(_, local)| local);
        if local == local_name {
            if found.is_some() {
                return Err(OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: position,
                    detail: format!("duplicate attribute with local name '{local_name}'"),
                });
            }
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: position,
                    detail: format!("invalid attribute '{raw_key}': {error}"),
                })?;
            found = Some(value.into_owned());
        }
    }
    Ok(found)
}

/// Returns a normalized attribute value from a start/empty element, or `None`
/// when the attribute is absent.
pub(crate) fn attribute_value(
    part: &str,
    element: &BytesStart<'_>,
    name: &str,
    position: u64,
) -> OoxmlResult<Option<String>> {
    let mut found = None;
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| OoxmlError::Xml {
            part: part.to_owned(),
            offset: position,
            detail: format!("invalid attribute: {error}"),
        })?;
        if attribute.key.as_ref() == name {
            if found.is_some() {
                return Err(OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: position,
                    detail: format!("duplicate attribute '{name}'"),
                });
            }
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| OoxmlError::Xml {
                    part: part.to_owned(),
                    offset: position,
                    detail: format!("invalid attribute '{name}': {error}"),
                })?;
            found = Some(value.into_owned());
        }
    }
    Ok(found)
}

/// Reads the root element name and namespace IRI of an XML document.
///
/// Returns `(local_name, namespace_iri)` and validates that the root element
/// exists and no DTD is present.
pub(crate) fn root_element_and_namespace(
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<(String, Option<String>)> {
    let mut root: Option<(String, Option<String>)> = None;
    let mut stop = false;
    scan_xml(part, xml, limits, |element, depth, position| {
        if stop || depth != 1 || root.is_some() {
            return Ok(());
        }
        let qname = element.name();
        let qname_text = qname.into_inner();
        let local = match qname_text.rsplit_once(':') {
            Some((_, local)) => local.to_owned(),
            None => qname_text.to_owned(),
        };
        let prefix = qname_text.rsplit_once(':').map(|(prefix, _)| prefix);

        let mut default_ns: Option<String> = None;
        let mut prefixed_ns: Option<String> = None;
        for attribute in element.attributes() {
            let attribute = attribute.map_err(|error| OoxmlError::Xml {
                part: part.to_owned(),
                offset: position,
                detail: format!("invalid attribute: {error}"),
            })?;
            let key = attribute.key.as_ref();
            let matches = match prefix {
                None => key == "xmlns",
                Some(prefix) => key
                    .strip_prefix("xmlns:")
                    .is_some_and(|candidate| candidate == prefix),
            };
            if matches {
                let value = attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(|error| OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: position,
                        detail: format!("invalid namespace declaration: {error}"),
                    })?;
                if prefix.is_none() {
                    default_ns = Some(value.into_owned());
                } else {
                    prefixed_ns = Some(value.into_owned());
                }
            }
        }

        let namespace = match prefix {
            None => default_ns,
            Some(_) => prefixed_ns,
        };
        root = Some((local, namespace));
        stop = true;
        Ok(())
    })?;

    root.ok_or_else(|| OoxmlError::Xml {
        part: part.to_owned(),
        offset: 0,
        detail: "missing root element".to_owned(),
    })
}
