//! Hardened streaming XML scanning helpers for OPC metadata parts.
//!
//! The parser is configured to reject DTDs and mismatched tags and never
//! resolves external entities. Nesting depth is bounded by
//! [`teburu_core::Limits::max_xml_depth`].

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use teburu_core::Limits;

use crate::error::{OoxmlError, OoxmlResult};

/// Streams XML events with hardened configuration: DTDs rejected, depth
/// bounded by [`Limits::max_xml_depth`], mismatched tags rejected, and a
/// single complete root element required.
///
/// `depth` passed to `on_event` is the element nesting depth: for `Start` and
/// `Empty` it is the depth of the opened element, for `End` it is the depth of
/// the element being closed (before it is popped), and for text/CDATA/entity
/// events it is the depth of the enclosing element. `position` is the parser's
/// byte offset at the event.
pub(crate) fn read_xml_events<F>(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    mut on_event: F,
) -> OoxmlResult<()>
where
    F: FnMut(&Event<'_>, u32, u64) -> OoxmlResult<()>,
{
    let mut reader = Reader::from_reader(xml);
    {
        let config = reader.config_mut();
        config.check_end_names = true;
        config.check_comments = true;
        config.allow_dangling_amp = false;
        config.allow_unmatched_ends = false;
        config.expand_empty_elements = false;
        config.trim_text(false);
    }

    let mut buffer = Vec::new();
    let mut depth: u32 = 0;
    let mut saw_root = false;
    let mut finished_root = false;

    loop {
        let position = reader.buffer_position();
        let event = reader
            .read_event_into(&mut buffer)
            .map_err(|error| OoxmlError::Xml {
                part: part.to_owned(),
                offset: reader.error_position(),
                detail: error.to_string(),
            })?;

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
                        offset: position,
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
                on_event(&event, depth, position)?;
            }
            Event::Empty(_) => {
                if depth == 0 {
                    if saw_root {
                        return Err(OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: position,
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
                on_event(&event, node_depth, position)?;
            }
            Event::End(_) => {
                if depth == 0 {
                    return Err(OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: position,
                        detail: "unmatched end tag".to_owned(),
                    });
                }
                on_event(&event, depth, position)?;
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
                on_event(&event, depth, position)?;
            }
        }
    }

    if !saw_root || depth != 0 {
        return Err(OoxmlError::Xml {
            part: part.to_owned(),
            offset: reader.buffer_position(),
            detail: "document has no complete root element".to_owned(),
        });
    }
    Ok(())
}

/// Scans an XML document with bounded nesting depth and calls `on_node` for
/// every start or empty element.
///
/// `position` is the parser's byte offset at the start of the element. Only a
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
