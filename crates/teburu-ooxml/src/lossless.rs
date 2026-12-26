//! Lossless raw-span XML editing primitives and SpreadsheetML cell encoding.
//!
//! The lossless model is intentionally *not* a reserializing DOM. A part is
//! scanned once with quick-xml (hardened, bounded) to record raw byte spans for
//! the few elements the patcher needs. Edits are then expressed as local
//! byte-span replacements over the original bytes; every byte outside the
//! targeted regions is copied verbatim. This preserves XML declarations,
//! whitespace, comments, processing instructions, CDATA/entity spellings,
//! attribute order/quotes, namespace prefixes, and opaque extension content.

use std::collections::BTreeMap;

use teburu_core::{
    Cell, CellContent, CellValue, FormulaKind, Limits, PackagePart, PartName, ZipEntryMetadata,
};

use crate::error::{OoxmlError, OoxmlResult};
use crate::options::CachedValueMode;
use crate::xml::XmlEncoding;

/// Validates that `text` contains only XML 1.0 characters.
pub(crate) fn validate_xml_text(text: &str, context: &str) -> OoxmlResult<()> {
    for character in text.chars() {
        let scalar = u32::from(character);
        let valid = matches!(
            scalar,
            0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF
        );
        if !valid {
            return Err(OoxmlError::InvalidCellValue {
                detail: format!("{context} contains XML-illegal character U+{scalar:04X}"),
            });
        }
    }
    Ok(())
}

/// Escapes text for an XML element body, preserving CR via a character
/// reference and rejecting XML-illegal characters.
pub(crate) fn escape_xml_text(text: &str, context: &str) -> OoxmlResult<String> {
    validate_xml_text(text, context)?;
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\r' => escaped.push_str("&#xD;"),
            other => escaped.push(other),
        }
    }
    Ok(escaped)
}

/// Escapes a value for an XML attribute delimited by `quote`.
pub(crate) fn escape_xml_attr(text: &str, quote: u8) -> OoxmlResult<String> {
    validate_xml_text(text, "attribute value")?;
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' if quote == b'"' => escaped.push_str("&quot;"),
            '\'' if quote == b'\'' => escaped.push_str("&apos;"),
            '\r' => escaped.push_str("&#xD;"),
            '\n' => escaped.push_str("&#xA;"),
            '\t' => escaped.push_str("&#x9;"),
            other => escaped.push(other),
        }
    }
    Ok(escaped)
}

/// Returns the raw byte length of the UTF-8 prefix `text[..local]` when encoded
/// in `encoding`.
pub(crate) fn raw_delta(encoding: XmlEncoding, text: &str, local: usize) -> usize {
    let mut local = local.min(text.len());
    while local > 0 && !text.is_char_boundary(local) {
        local -= 1;
    }
    if !encoding.is_utf16() {
        return local;
    }
    text[..local]
        .chars()
        .map(|character| if u32::from(character) > 0xFFFF { 4 } else { 2 })
        .sum()
}

/// Rewrites our generated cell child tags (`f`, `v`, `is`, `t`) with the
/// namespace prefix in scope for the cell so prefixed SpreadsheetML documents
/// remain namespace-correct.
pub(crate) fn prefix_inner_xml(inner: &str, prefix: Option<&str>) -> String {
    let Some(prefix) = prefix.filter(|prefix| !prefix.is_empty()) else {
        return inner.to_owned();
    };
    let bytes = inner.as_bytes();
    let mut output = String::with_capacity(inner.len() + prefix.len() * 4);
    let mut cursor = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let closing = bytes.get(index + 1) == Some(&b'/');
        let name_start = index + 1 + usize::from(closing);
        let rest = &inner[name_start..];
        let matched = ["is", "f", "v", "t"].into_iter().find(|tag| {
            rest.strip_prefix(tag).is_some_and(|after| {
                if closing {
                    after.starts_with('>')
                } else {
                    after.starts_with(['>', ' ', '\t', '\r', '\n', '/'])
                }
            })
        });
        if let Some(tag) = matched {
            output.push_str(&inner[cursor..name_start]);
            output.push_str(prefix);
            output.push(':');
            output.push_str(tag);
            cursor = name_start + tag.len();
            index = cursor;
        } else {
            index += 1;
        }
    }
    output.push_str(&inner[cursor..]);
    output
}

/// Format a finite number for a SpreadsheetML `<v>` element.
pub(crate) fn format_number(value: f64) -> OoxmlResult<String> {
    if !value.is_finite() {
        return Err(OoxmlError::InvalidCellValue {
            detail: format!("non-finite numeric value {value:?}"),
        });
    }
    if value == 0.0 {
        Ok("0".to_owned())
    } else {
        Ok(value.to_string())
    }
}

/// Encoded cell child elements and the desired `t` attribute state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EncodedCellContent {
    /// Desired cell type attribute (`None` removes `t`, making the cell the
    /// default numeric type).
    pub(crate) type_attr: Option<&'static str>,
    /// Raw XML for the cell's `<f>`, `<v>`, or `<is>` children.
    pub(crate) inner: String,
}

/// Planned XML change for a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CellWritePlan {
    /// Remove the cell element entirely.
    Remove,
    /// Leave the existing cell bytes exactly unchanged (preserved formula
    /// cache for an unchanged raw formula under [`CachedValueMode::PreserveCached`]).
    PreserveUnchanged,
    /// Replace the cell's typed content.
    Encode(EncodedCellContent),
}

/// Plans the lossless XML mutation for `current` relative to `baseline`.
pub(crate) fn plan_cell_write(
    current: Option<&Cell>,
    baseline: Option<&Cell>,
    mode: CachedValueMode,
    limits: &Limits,
) -> OoxmlResult<CellWritePlan> {
    let Some(cell) = current else {
        return Ok(CellWritePlan::Remove);
    };
    match cell.content() {
        CellContent::Value(CellValue::Empty) if cell.style_index().is_none() => {
            Ok(CellWritePlan::Remove)
        }
        CellContent::Value(value) => {
            let (type_attr, inner) = encode_value_cell(value)?;
            Ok(CellWritePlan::Encode(EncodedCellContent {
                type_attr,
                inner,
            }))
        }
        CellContent::Formula(formula) => {
            if !formula.kind().is_normal() {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: format!(
                        "{} formulas are read-only for lossless cell emission",
                        formula.kind().name()
                    ),
                });
            }
            if formula.raw_text().trim().is_empty() {
                return Err(OoxmlError::InvalidCellValue {
                    detail: "formula text cannot be empty".to_owned(),
                });
            }
            if mode == CachedValueMode::PreserveCached
                && let Some(baseline_formula) = baseline.and_then(Cell::formula)
                && baseline_formula.kind() == FormulaKind::Normal
                && baseline_formula.raw_text() == formula.raw_text()
            {
                return Ok(CellWritePlan::PreserveUnchanged);
            }
            let formula_text = formula.formula_body();
            if formula_text.trim().is_empty() {
                return Err(OoxmlError::InvalidCellValue {
                    detail: "formula text cannot be empty after removing '='".to_owned(),
                });
            }
            // Validate and canonicalize newly edited/emitted formulas through
            // the shared formula front end: strips leading '=', applies
            // `_xlfn.`/`_xlws.`/`_xlpm.` metadata prefixes, normalizes array
            // constant separators/escaping, and enforces parse/depth/node
            // and byte-length limits.
            let canonical = crate::formula::canonical_formula_text(formula.raw_text(), limits)?;
            let escaped = escape_xml_text(&canonical, "formula text")?;
            let mut inner = format!("<f>{escaped}</f>");
            let mut type_attr = None;
            if mode == CachedValueMode::WriteComputed
                && let Some(cached) = formula.cached_value()
                && !cached.is_empty()
            {
                if cell.metadata_cm().is_some() || cell.metadata_vm().is_some() {
                    return Err(OoxmlError::UnsupportedEdit {
                        detail: "cannot write cached formula values for a cell carrying cm/vm metadata; dynamic-array/metadata cache writes are fail-closed".to_owned(),
                    });
                }
                let (cached_type, cached_xml) = encode_cached_value(cached)?;
                type_attr = cached_type;
                inner.push_str(&cached_xml);
            }
            Ok(CellWritePlan::Encode(EncodedCellContent {
                type_attr,
                inner,
            }))
        }
    }
}

fn encode_value_cell(value: &CellValue) -> OoxmlResult<(Option<&'static str>, String)> {
    match value {
        CellValue::Empty => Ok((None, String::new())),
        CellValue::Number(number) => {
            let formatted = format_number(*number)?;
            Ok((None, format!("<v>{formatted}</v>")))
        }
        CellValue::Text(text) => {
            let escaped = escape_xml_text(&crate::xstring::encode(text), "cell text")?;
            let preserve = text.chars().next().is_some_and(char::is_whitespace)
                || text.chars().next_back().is_some_and(char::is_whitespace)
                || text.contains(['\n', '\r', '\t']);
            let space = if preserve {
                " xml:space=\"preserve\""
            } else {
                ""
            };
            Ok((
                Some("inlineStr"),
                format!("<is><t{space}>{escaped}</t></is>"),
            ))
        }
        CellValue::Bool(value) => Ok((
            Some("b"),
            format!("<v>{}</v>", if *value { "1" } else { "0" }),
        )),
        CellValue::Error(error) => {
            let escaped = escape_xml_text(error.as_str(), "error literal")?;
            Ok((Some("e"), format!("<v>{escaped}</v>")))
        }
    }
}

fn encode_cached_value(value: &CellValue) -> OoxmlResult<(Option<&'static str>, String)> {
    match value {
        CellValue::Empty => Ok((None, String::new())),
        CellValue::Number(number) => {
            let formatted = format_number(*number)?;
            Ok((None, format!("<v>{formatted}</v>")))
        }
        CellValue::Text(text) => {
            let escaped = escape_xml_text(&crate::xstring::encode(text), "cached text value")?;
            Ok((Some("str"), format!("<v>{escaped}</v>")))
        }
        CellValue::Bool(value) => Ok((
            Some("b"),
            format!("<v>{}</v>", if *value { "1" } else { "0" }),
        )),
        CellValue::Error(error) => {
            let escaped = escape_xml_text(error.as_str(), "cached error literal")?;
            Ok((Some("e"), format!("<v>{escaped}</v>")))
        }
    }
}

/// One raw attribute parsed from a start tag slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawAttribute {
    /// Attribute name as written (possibly prefixed).
    pub(crate) name: String,
    /// Start of whitespace preceding the attribute (or name start).
    pub(crate) leading_start: usize,
    /// Start of the attribute name.
    pub(crate) name_start: usize,
    /// End of the attribute name.
    pub(crate) name_end: usize,
    /// Start of the raw value inside quotes.
    pub(crate) value_start: usize,
    /// End of the raw value inside quotes.
    pub(crate) value_end: usize,
    /// End position after the closing quote.
    pub(crate) attr_end: usize,
    /// Quote delimiter byte (`'` or `"`).
    pub(crate) quote: u8,
    /// Raw value text (not entity-decoded).
    pub(crate) raw_value: String,
}

/// Parsed start/empty tag from a decoded XML event slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawStartTag {
    /// Full qualified name as written.
    pub(crate) qname: String,
    /// Namespace prefix, if any.
    pub(crate) prefix: Option<String>,
    /// Local element name.
    pub(crate) local: String,
    /// Whether the tag is self-closing (`<.../>`).
    pub(crate) self_closing: bool,
    /// Parsed attributes in document order.
    pub(crate) attrs: Vec<RawAttribute>,
    /// Position where a new attribute ` name="value"` can be inserted.
    pub(crate) attr_insert_pos: usize,
    /// Position of `>` or the `/` in `/>`.
    pub(crate) close_start: usize,
    /// Length of the tag slice.
    pub(crate) tag_end: usize,
}

impl RawStartTag {
    /// Finds an unprefixed attribute by exact name.
    pub(crate) fn attr(&self, name: &str) -> Option<&RawAttribute> {
        self.attrs.iter().find(|attribute| attribute.name == name)
    }
}

/// Parses a start/empty tag event slice. The slice must start with `<` and end
/// with `>`.
pub(crate) fn parse_start_tag(tag: &str) -> Result<RawStartTag, String> {
    let bytes = tag.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'<' || bytes[bytes.len() - 1] != b'>' {
        return Err("expected a complete start tag".to_owned());
    }
    if bytes[1] == b'/' || bytes[1] == b'!' || bytes[1] == b'?' {
        return Err("event is not a start tag".to_owned());
    }
    let mut cursor = 1usize;
    let qname_start = cursor;
    while cursor < bytes.len()
        && !matches!(bytes[cursor], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')
    {
        cursor += 1;
    }
    if cursor == qname_start {
        return Err("empty element name".to_owned());
    }
    let qname = tag[qname_start..cursor].to_owned();
    let (prefix, local) = match qname.rsplit_once(':') {
        Some((prefix, local)) if !prefix.is_empty() && !local.is_empty() => {
            (Some(prefix.to_owned()), local.to_owned())
        }
        Some(_) => return Err(format!("invalid qualified name {qname:?}")),
        None => (None, qname.clone()),
    };
    let gt_pos = bytes.len() - 1;
    let mut scan = gt_pos;
    while scan > cursor && is_xml_ws(bytes[scan - 1]) {
        scan -= 1;
    }
    let (self_closing, attrs_end) = if scan > cursor && bytes[scan - 1] == b'/' {
        (true, scan - 1)
    } else {
        (false, gt_pos)
    };
    let close_start = if self_closing { attrs_end } else { gt_pos };
    let mut attrs = Vec::new();
    let mut seen = BTreeMap::new();
    while cursor < attrs_end {
        let leading_start = cursor;
        while cursor < attrs_end && is_xml_ws(bytes[cursor]) {
            cursor += 1;
        }
        if cursor >= attrs_end {
            break;
        }
        let name_start = cursor;
        while cursor < attrs_end && !is_xml_ws(bytes[cursor]) && bytes[cursor] != b'=' {
            cursor += 1;
        }
        let name_end = cursor;
        if name_end == name_start {
            return Err(format!("malformed attribute near byte {cursor}"));
        }
        let name = tag[name_start..name_end].to_owned();
        if seen.insert(name.clone(), name_start).is_some() {
            return Err(format!("duplicate attribute {name:?}"));
        }
        while cursor < attrs_end && is_xml_ws(bytes[cursor]) {
            cursor += 1;
        }
        if cursor >= attrs_end || bytes[cursor] != b'=' {
            return Err(format!("attribute {name:?} is missing '='"));
        }
        cursor += 1;
        while cursor < attrs_end && is_xml_ws(bytes[cursor]) {
            cursor += 1;
        }
        if cursor >= attrs_end || (bytes[cursor] != b'"' && bytes[cursor] != b'\'') {
            return Err(format!("attribute {name:?} is not quoted"));
        }
        let quote = bytes[cursor];
        cursor += 1;
        let value_start = cursor;
        while cursor < attrs_end && bytes[cursor] != quote {
            cursor += 1;
        }
        if cursor >= attrs_end {
            return Err(format!("attribute {name:?} has an unterminated value"));
        }
        let value_end = cursor;
        cursor += 1;
        let attr_end = cursor;
        attrs.push(RawAttribute {
            name,
            leading_start,
            name_start,
            name_end,
            value_start,
            value_end,
            attr_end,
            quote,
            raw_value: tag[value_start..value_end].to_owned(),
        });
    }
    // Insertion position: last non-whitespace character before the attribute
    // region end, or the end of the qualified name when there are no
    // attributes. This preserves trailing whitespace before `>` or `/>`.
    let qname_end = qname_start + qname.len();
    let mut insert = attrs_end;
    while insert > qname_end && is_xml_ws(bytes[insert - 1]) {
        insert -= 1;
    }
    let attr_insert_pos = if insert < qname_end {
        qname_end
    } else {
        insert
    };
    Ok(RawStartTag {
        qname,
        prefix,
        local,
        self_closing,
        attrs,
        attr_insert_pos,
        close_start,
        tag_end: bytes.len(),
    })
}

fn is_xml_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Local edit over a decoded start tag slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalEdit {
    /// Start offset in the decoded tag slice.
    pub(crate) start: usize,
    /// End offset in the decoded tag slice.
    pub(crate) end: usize,
    /// Replacement UTF-8 text.
    pub(crate) replacement: String,
}

/// Decodes the raw byte range of a start tag for attribute patching.
pub(crate) fn decode_start_tag_for_edit(
    part: &str,
    encoding: XmlEncoding,
    xml: &[u8],
    start: usize,
    end: usize,
) -> OoxmlResult<String> {
    let bytes = xml
        .get(start..end)
        .ok_or_else(|| OoxmlError::InvalidWorksheet {
            part: part.to_owned(),
            detail: format!("start tag span {start}..{end} is outside the part"),
        })?;
    encoding.decode_fragment(part, bytes)
}

/// Converts a self-closing start tag into an opening tag while preserving
/// every other byte/token of the tag.
pub(crate) fn expand_self_closing_tag(tag: &str) -> OoxmlResult<String> {
    let bytes = tag.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'<' || bytes[bytes.len() - 1] != b'>' {
        return Err(OoxmlError::UnsupportedEdit {
            detail: "cannot expand malformed self-closing tag".to_owned(),
        });
    }
    let mut index = bytes.len() - 1;
    while index > 0 && is_xml_ws(bytes[index - 1]) {
        index -= 1;
    }
    if index == 0 || bytes[index - 1] != b'/' {
        return Err(OoxmlError::UnsupportedEdit {
            detail: "expected self-closing tag ending in '/>'".to_owned(),
        });
    }
    let slash = index - 1;
    let mut expanded = String::with_capacity(tag.len() + 1);
    expanded.push_str(&tag[..slash]);
    expanded.push_str(&tag[slash + 1..]);
    Ok(expanded)
}

/// Computes local edits that set, update, or remove an attribute while leaving
/// every other attribute token/quote/order untouched.
pub(crate) fn attr_local_edits(
    tag: &RawStartTag,
    name: &str,
    desired: Option<&str>,
) -> OoxmlResult<Vec<LocalEdit>> {
    let mut matches = tag.attrs.iter().filter(|attribute| attribute.name == name);
    let existing = matches.next();
    if matches.next().is_some() {
        return Err(OoxmlError::UnsupportedEdit {
            detail: format!("duplicate attribute {name:?} on <{}>", tag.qname),
        });
    }
    match (existing, desired) {
        (Some(attribute), Some(value)) => {
            if attribute.raw_value == value {
                Ok(Vec::new())
            } else {
                let escaped = escape_xml_attr(value, attribute.quote)?;
                Ok(vec![LocalEdit {
                    start: attribute.value_start,
                    end: attribute.value_end,
                    replacement: escaped,
                }])
            }
        }
        (Some(attribute), None) => Ok(vec![LocalEdit {
            start: attribute.leading_start,
            end: attribute.attr_end,
            replacement: String::new(),
        }]),
        (None, Some(value)) => {
            let escaped = escape_xml_attr(value, b'"')?;
            Ok(vec![LocalEdit {
                start: tag.attr_insert_pos,
                end: tag.attr_insert_pos,
                replacement: format!(" {name}=\"{escaped}\""),
            }])
        }
        (None, None) => Ok(Vec::new()),
    }
}

/// Applies non-overlapping local edits to `text`.
pub(crate) fn apply_local_edits(text: &str, edits: Vec<LocalEdit>) -> OoxmlResult<String> {
    let mut indexed: Vec<(usize, LocalEdit)> = edits.into_iter().enumerate().collect();
    indexed.sort_by_key(|(index, edit)| (edit.start, edit.end, *index));
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (_, edit) in indexed {
        if edit.start < cursor || edit.end < edit.start || edit.end > text.len() {
            return Err(OoxmlError::UnsupportedEdit {
                detail: "overlapping or out-of-range local XML edits".to_owned(),
            });
        }
        output.push_str(&text[cursor..edit.start]);
        output.push_str(&edit.replacement);
        cursor = edit.end;
    }
    output.push_str(&text[cursor..]);
    Ok(output)
}

/// Accumulates raw byte-span replacements and insertions and assembles the
/// patched bytes by copying untouched regions verbatim.
#[derive(Debug)]
pub(crate) struct RawEditSet {
    encoding: XmlEncoding,
    replacements: Vec<(usize, usize, Vec<u8>)>,
    insertions: BTreeMap<usize, Vec<u8>>,
}

impl RawEditSet {
    /// Creates an edit set targeting bytes in `encoding`.
    pub(crate) fn new(encoding: XmlEncoding) -> Self {
        Self {
            encoding,
            replacements: Vec::new(),
            insertions: BTreeMap::new(),
        }
    }

    /// Returns the encoding of the edited part.
    pub(crate) const fn encoding(&self) -> XmlEncoding {
        self.encoding
    }

    /// Adds a raw replacement (bytes already in the target encoding).
    pub(crate) fn replace_raw(&mut self, start: usize, end: usize, bytes: Vec<u8>) {
        self.replacements.push((start, end, bytes));
    }

    /// Adds a UTF-8 replacement that is encoded into the target encoding.
    pub(crate) fn replace_utf8(&mut self, start: usize, end: usize, replacement: &str) {
        let encoded = self.encoding.encode_str(replacement);
        self.replace_raw(start, end, encoded);
    }

    /// Adds a UTF-8 insertion at `anchor`. Multiple insertions at the same
    /// anchor are concatenated in call order.
    pub(crate) fn insert_utf8(&mut self, anchor: usize, replacement: &str) {
        let encoded = self.encoding.encode_str(replacement);
        self.insertions
            .entry(anchor)
            .or_default()
            .extend_from_slice(&encoded);
    }

    /// Applies all edits transactionally and enforces output limits.
    pub(crate) fn finish(self, input: &[u8], part: &str, limits: &Limits) -> OoxmlResult<Vec<u8>> {
        if input.len() as u64 > limits.max_entry_bytes {
            return Err(OoxmlError::PartTooLarge {
                part: part.to_owned(),
                size: input.len() as u64,
                limit: limits.max_entry_bytes,
            });
        }
        let mut replacements = self.replacements;
        replacements.sort_by_key(|(start, end, _)| (*start, *end));
        let mut previous_end = 0usize;
        for (index, (start, end, _)) in replacements.iter().enumerate() {
            if end < start || *end > input.len() {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: "out-of-range raw XML replacement".to_owned(),
                });
            }
            if index > 0 && *start < previous_end {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: "overlapping raw XML replacements".to_owned(),
                });
            }
            previous_end = *end;
        }
        for anchor in self.insertions.keys() {
            if *anchor > input.len() {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: "out-of-range raw XML insertion".to_owned(),
                });
            }
            // The replacements are sorted and disjoint, so only the last one
            // that starts before the anchor can contain it.
            let before = replacements.partition_point(|(start, _, _)| start < anchor);
            if let Some((start, end, _)) = replacements[..before]
                .last()
                .filter(|(_, end, _)| anchor < end)
            {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: format!(
                        "XML insertion at {anchor} falls inside replaced span {start}..{end}"
                    ),
                });
            }
        }

        let mut operations: Vec<(usize, usize, Vec<u8>, bool)> = Vec::new();
        for (start, end, bytes) in replacements {
            operations.push((start, end, bytes, false));
        }
        for (anchor, bytes) in self.insertions {
            operations.push((anchor, anchor, bytes, true));
        }
        operations.sort_by_key(|(start, end, _, is_insert)| {
            (*start, if *is_insert { 0u8 } else { 1u8 }, *end)
        });

        let mut output = Vec::with_capacity(input.len());
        let mut cursor = 0usize;
        for (start, end, bytes, _) in operations {
            if start < cursor {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: "overlapping raw XML edit operations".to_owned(),
                });
            }
            output.extend_from_slice(&input[cursor..start]);
            output.extend_from_slice(&bytes);
            cursor = end;
        }
        output.extend_from_slice(&input[cursor..]);

        let size = output.len() as u64;
        if size > limits.max_entry_bytes {
            return Err(OoxmlError::PartTooLarge {
                part: part.to_owned(),
                size,
                limit: limits.max_entry_bytes,
            });
        }
        if size > limits.max_export_bytes {
            return Err(OoxmlError::ExportTooLarge {
                size,
                limit: limits.max_export_bytes,
            });
        }
        Ok(output)
    }
}

/// Replaces an existing package part's payload while preserving every metadata,
/// content-type, and role field.
pub(crate) fn replace_part_payload_preserving_metadata(
    package: &mut teburu_core::Package,
    name: &PartName,
    payload: Vec<u8>,
) -> OoxmlResult<bool> {
    let Some(existing) = package.part(name).cloned() else {
        return Err(OoxmlError::PartNotFound {
            name: name.to_string(),
        });
    };
    if existing.payload() == payload.as_slice() {
        return Ok(false);
    }
    let replacement = replacement_part(name, &existing, payload);
    let replaced = package.replace_part(replacement)?;
    Ok(replaced.is_some())
}

/// Builds a `PackagePart` with metadata/content-type/role preserved.
pub(crate) fn replacement_part(
    name: &PartName,
    existing: &PackagePart,
    payload: Vec<u8>,
) -> PackagePart {
    let metadata: &ZipEntryMetadata = existing.metadata();
    let mut part = PackagePart::new(name.clone(), payload).with_metadata(metadata.clone());
    if let Some(role) = existing.role() {
        part = part.with_role(role.clone());
    }
    if let Some(content_type) = existing.content_type() {
        part = part.with_content_type(content_type.to_owned());
    }
    part
}
