use super::{Limits, OoxmlError, OoxmlResult, Range};

/// Kind of an XML lexical token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XmlTokenKind {
    /// UTF-8 byte-order mark token (only when present).
    Bom,
    /// XML declaration (`<?xml ...?>`).
    Declaration,
    /// Processing instruction (`<?target ...?>`).
    ProcessingInstruction,
    /// Comment (`<!-- ... -->`).
    Comment,
    /// CDATA section (`<![CDATA[ ... ]]>`).
    CData,
    /// Document type declaration (`<!DOCTYPE ...>`).
    Doctype,
    /// Start tag (`<name ...>`).
    StartTag,
    /// End tag (`</name>`).
    EndTag,
    /// Empty-element tag (`<name .../>`).
    EmptyTag,
    /// Character data between markup tokens.
    Text,
    /// Other markup declaration (`<!...>`).
    OtherMarkup,
}

impl XmlTokenKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bom => "bom",
            Self::Declaration => "declaration",
            Self::ProcessingInstruction => "processing_instruction",
            Self::Comment => "comment",
            Self::CData => "cdata",
            Self::Doctype => "doctype",
            Self::StartTag => "start_tag",
            Self::EndTag => "end_tag",
            Self::EmptyTag => "empty_tag",
            Self::Text => "text",
            Self::OtherMarkup => "other_markup",
        }
    }
}

/// One raw XML token with its exact byte span in the original input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlToken {
    /// Token kind.
    pub kind: XmlTokenKind,
    /// Exact token text (UTF-8).
    pub text: String,
    /// Start byte offset in the original input (inclusive).
    pub start: usize,
    /// End byte offset in the original input (exclusive).
    pub end: usize,
}

impl XmlToken {
    /// Returns the byte span of the token.
    #[must_use]
    pub fn span(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// Resource bounds for [`diff_xml_tokens_with_options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlDiffLimits {
    /// Maximum token count allowed on either side.
    pub max_tokens: usize,
    /// Maximum LCS dynamic-programming table cell count (`(n+1)*(m+1)`).
    pub max_lcs_cells: u64,
}

impl Default for XmlDiffLimits {
    fn default() -> Self {
        Self {
            max_tokens: 100_000,
            max_lcs_cells: 4_000_000,
        }
    }
}

/// Classification of an XML token diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlTokenHunkKind {
    /// Tokens were only removed from the before side.
    Removed,
    /// Tokens were only added on the after side.
    Added,
    /// Tokens were replaced.
    Replaced,
}

/// One contiguous changed region in a token-level XML diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlTokenHunk {
    /// Token-index range in the before token stream.
    pub before_tokens: Range<usize>,
    /// Token-index range in the after token stream.
    pub after_tokens: Range<usize>,
    /// Byte span in the before input (zero-width for pure insertion).
    pub before_span: Range<usize>,
    /// Byte span in the after input (zero-width for pure removal).
    pub after_span: Range<usize>,
    /// Removed before-side tokens.
    pub removed: Vec<XmlToken>,
    /// Added after-side tokens.
    pub added: Vec<XmlToken>,
}

impl XmlTokenHunk {
    /// Returns the hunk classification.
    #[must_use]
    pub fn kind(&self) -> XmlTokenHunkKind {
        if self.removed.is_empty() {
            XmlTokenHunkKind::Added
        } else if self.added.is_empty() {
            XmlTokenHunkKind::Removed
        } else {
            XmlTokenHunkKind::Replaced
        }
    }
}

/// Token-level diff result with byte-span hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlTokenDiff {
    /// Number of tokens on the before side.
    pub before_token_count: usize,
    /// Number of tokens on the after side.
    pub after_token_count: usize,
    /// Changed hunks in deterministic order.
    pub hunks: Vec<XmlTokenHunk>,
}

impl XmlTokenDiff {
    /// Returns whether both token streams are identical.
    #[must_use]
    pub fn is_identical(&self) -> bool {
        self.hunks.is_empty()
    }

    /// Returns the changed before-side byte spans.
    #[must_use]
    pub fn before_spans(&self) -> Vec<Range<usize>> {
        self.hunks
            .iter()
            .map(|hunk| hunk.before_span.clone())
            .collect()
    }

    /// Returns the changed after-side byte spans.
    #[must_use]
    pub fn after_spans(&self) -> Vec<Range<usize>> {
        self.hunks
            .iter()
            .map(|hunk| hunk.after_span.clone())
            .collect()
    }
}

/// One intended-change whitelist entry expressed as before/after byte spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedXmlChange {
    /// Allowed changed byte span in the before input.
    pub before_span: Range<usize>,
    /// Allowed changed byte span in the after input.
    pub after_span: Range<usize>,
}

impl AllowedXmlChange {
    /// Creates a whitelist entry from exact before/after byte spans.
    #[must_use]
    pub fn new(before_span: Range<usize>, after_span: Range<usize>) -> Self {
        Self {
            before_span,
            after_span,
        }
    }

    fn permits(&self, hunk: &XmlTokenHunk) -> bool {
        self.before_span.start <= hunk.before_span.start
            && self.before_span.end >= hunk.before_span.end
            && self.after_span.start <= hunk.after_span.start
            && self.after_span.end >= hunk.after_span.end
    }
}

/// Intended-change whitelist for token-level XML diffs.
///
/// A hunk is allowed when at least one entry's before/after byte spans fully
/// contain the hunk's before/after spans.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct XmlChangeWhitelist {
    allowed: Vec<AllowedXmlChange>,
}

impl XmlChangeWhitelist {
    /// Creates an empty whitelist (no changes permitted unless the diff is
    /// empty).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            allowed: Vec::new(),
        }
    }

    /// Creates a whitelist with one allowed before/after span pair.
    #[must_use]
    pub fn with_change(before_span: Range<usize>, after_span: Range<usize>) -> Self {
        Self::new().allow(before_span, after_span)
    }

    /// Adds an allowed before/after span pair and returns `self`.
    #[must_use]
    pub fn allow(mut self, before_span: Range<usize>, after_span: Range<usize>) -> Self {
        self.allowed
            .push(AllowedXmlChange::new(before_span, after_span));
        self
    }

    /// Returns all allowed span entries.
    #[must_use]
    pub fn entries(&self) -> &[AllowedXmlChange] {
        &self.allowed
    }

    /// Returns whether `hunk` is contained in at least one whitelist entry.
    #[must_use]
    pub fn permits(&self, hunk: &XmlTokenHunk) -> bool {
        self.allowed.iter().any(|allowed| allowed.permits(hunk))
    }
}

/// Result of verifying an XML token diff against an intended-change whitelist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhitelistedXmlDiff {
    /// Complete token diff.
    pub diff: XmlTokenDiff,
    /// Indices into `diff.hunks` that were allowed by the whitelist.
    pub allowed_hunks: Vec<usize>,
    /// Hunks that fell outside every whitelist entry.
    pub unexpected_hunks: Vec<XmlTokenHunk>,
}

impl WhitelistedXmlDiff {
    /// Returns whether every changed hunk was covered by the whitelist.
    #[must_use]
    pub fn is_allowed(&self) -> bool {
        self.unexpected_hunks.is_empty()
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() || haystack.len() - from < needle.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset)
}

fn xml_error_at(offset: usize, detail: impl Into<String>) -> OoxmlError {
    OoxmlError::Xml {
        part: "<xml-token-diff>".to_owned(),
        offset: offset as u64,
        detail: detail.into(),
    }
}

fn scan_tag_end(bytes: &[u8], start: usize, allow_brackets: bool) -> OoxmlResult<usize> {
    let mut index = start;
    let mut quote: Option<u8> = None;
    let mut bracket_depth: usize = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(quote_byte) = quote {
            if byte == quote_byte {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'[' if allow_brackets => bracket_depth = bracket_depth.saturating_add(1),
                b']' if allow_brackets => bracket_depth = bracket_depth.saturating_sub(1),
                b'>' if bracket_depth == 0 => return Ok(index + 1),
                _ => {}
            }
        }
        index += 1;
    }
    Err(xml_error_at(start, "unterminated XML markup token"))
}

/// Tokenizes UTF-8 XML into exact-span lexical tokens.
///
/// This is a lexical splitter for lossless diffing, not an XML validator; use
/// [`super::validate_package`] / [`super::validate_bytes`] for well-formedness. UTF-16 input
/// is rejected fail-closed with [`OoxmlError::UnsupportedXmlEncoding`].
///
/// # Errors
///
/// Returns a typed XML error for invalid UTF-8, UTF-16 input, or unterminated
/// markup tokens.
pub fn tokenize_xml(xml: &[u8]) -> OoxmlResult<Vec<XmlToken>> {
    if xml.starts_with(&[0xFF, 0xFE])
        || xml.starts_with(&[0xFE, 0xFF])
        || xml.starts_with(&[0x3C, 0x00])
        || xml.starts_with(&[0x00, 0x3C])
    {
        return Err(OoxmlError::UnsupportedXmlEncoding {
            part: "<xml-token-diff>".to_owned(),
            detail: "XML token diff supports UTF-8 input only; UTF-16 is rejected fail-closed"
                .to_owned(),
        });
    }
    let text = std::str::from_utf8(xml).map_err(|error| OoxmlError::Xml {
        part: "<xml-token-diff>".to_owned(),
        offset: error.valid_up_to() as u64,
        detail: format!("invalid UTF-8: {error}"),
    })?;

    let mut tokens = Vec::new();
    let mut offset = 0usize;
    if xml.starts_with(&[0xEF, 0xBB, 0xBF]) {
        tokens.push(XmlToken {
            kind: XmlTokenKind::Bom,
            text: text[..3].to_owned(),
            start: 0,
            end: 3,
        });
        offset = 3;
    }

    while offset < xml.len() {
        if xml[offset] == b'<' {
            let (kind, end) = if xml[offset..].starts_with(b"<!--") {
                let close = find_subslice(xml, b"-->", offset + 4)
                    .ok_or_else(|| xml_error_at(offset, "unterminated XML comment"))?;
                (XmlTokenKind::Comment, close + 3)
            } else if xml[offset..].starts_with(b"<![CDATA[") {
                let close = find_subslice(xml, b"]]>", offset + 9)
                    .ok_or_else(|| xml_error_at(offset, "unterminated CDATA section"))?;
                (XmlTokenKind::CData, close + 3)
            } else if xml[offset..].starts_with(b"<?") {
                let close = find_subslice(xml, b"?>", offset + 2)
                    .ok_or_else(|| xml_error_at(offset, "unterminated processing instruction"))?;
                let end = close + 2;
                let inner = &xml[offset + 2..close];
                let is_declaration =
                    inner.starts_with(b"xml") && inner.get(3).is_none_or(u8::is_ascii_whitespace);
                let kind = if is_declaration {
                    XmlTokenKind::Declaration
                } else {
                    XmlTokenKind::ProcessingInstruction
                };
                (kind, end)
            } else if xml[offset..].starts_with(b"<!") {
                let end = scan_tag_end(xml, offset + 2, true)?;
                let is_doctype = xml[offset..].starts_with(b"<!DOCTYPE");
                let kind = if is_doctype {
                    XmlTokenKind::Doctype
                } else {
                    XmlTokenKind::OtherMarkup
                };
                (kind, end)
            } else {
                let end = scan_tag_end(xml, offset + 1, false)?;
                let inner = &xml[offset + 1..end - 1];
                let trimmed_end = inner
                    .iter()
                    .rposition(|byte| !byte.is_ascii_whitespace())
                    .map_or(0, |index| index + 1);
                let trimmed = &inner[..trimmed_end];
                let kind = if trimmed.starts_with(b"/") {
                    XmlTokenKind::EndTag
                } else if trimmed.ends_with(b"/") {
                    XmlTokenKind::EmptyTag
                } else {
                    XmlTokenKind::StartTag
                };
                (kind, end)
            };
            tokens.push(XmlToken {
                kind,
                text: text[offset..end].to_owned(),
                start: offset,
                end,
            });
            offset = end;
        } else {
            let next = find_subslice(xml, b"<", offset).unwrap_or(xml.len());
            tokens.push(XmlToken {
                kind: XmlTokenKind::Text,
                text: text[offset..next].to_owned(),
                start: offset,
                end: next,
            });
            offset = next;
        }
    }
    Ok(tokens)
}

fn span_for_tokens(tokens: &[XmlToken], range: &Range<usize>) -> Range<usize> {
    if range.start < range.end
        && let (Some(first), Some(last)) = (tokens.get(range.start), tokens.get(range.end - 1))
    {
        return first.start..last.end;
    }
    let position = if range.start == 0 {
        0
    } else {
        tokens.get(range.start - 1).map_or(0, |token| token.end)
    };
    position..position
}

/// Computes a bounded token-level XML diff using default [`XmlDiffLimits`].
///
/// # Errors
///
/// Returns [`OoxmlError::DiffLimitExceeded`] when input sizes, token counts, or
/// LCS table size exceed the configured limits, or a typed XML error for
/// untokenizable input.
pub fn diff_xml_tokens(before: &[u8], after: &[u8], limits: &Limits) -> OoxmlResult<XmlTokenDiff> {
    if let Err(error) = limits.validate() {
        return Err(OoxmlError::InvalidLimits {
            field: match error {
                teburu_core::LimitError::Zero { field } => field,
            },
        });
    }
    if before.len() as u64 > limits.max_entry_bytes || after.len() as u64 > limits.max_entry_bytes {
        return Err(OoxmlError::DiffLimitExceeded {
            detail: format!(
                "XML diff input size exceeds max_entry_bytes ({})",
                limits.max_entry_bytes
            ),
        });
    }
    diff_xml_tokens_with_options(before, after, &XmlDiffLimits::default())
}

/// Computes a bounded token-level XML diff with explicit work limits.
///
/// # Errors
///
/// Returns [`OoxmlError::DiffLimitExceeded`] when bounds are exceeded, or a
/// typed XML error for untokenizable input.
pub fn diff_xml_tokens_with_options(
    before: &[u8],
    after: &[u8],
    options: &XmlDiffLimits,
) -> OoxmlResult<XmlTokenDiff> {
    #[derive(Clone, Copy)]
    enum Op {
        Equal,
        Delete(usize),
        Insert(usize),
    }

    let before_tokens = tokenize_xml(before)?;
    let after_tokens = tokenize_xml(after)?;
    let n = before_tokens.len();
    let m = after_tokens.len();
    if n > options.max_tokens || m > options.max_tokens {
        return Err(OoxmlError::DiffLimitExceeded {
            detail: format!(
                "token count ({n} before, {m} after) exceeds limit {}",
                options.max_tokens
            ),
        });
    }
    let cells =
        (n as u64 + 1)
            .checked_mul(m as u64 + 1)
            .ok_or_else(|| OoxmlError::DiffLimitExceeded {
                detail: "LCS table size overflow".to_owned(),
            })?;
    if cells > options.max_lcs_cells {
        return Err(OoxmlError::DiffLimitExceeded {
            detail: format!(
                "LCS table cell count {cells} exceeds limit {}",
                options.max_lcs_cells
            ),
        });
    }

    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let value = if before_tokens[i].kind == after_tokens[j].kind
                && before_tokens[i].text == after_tokens[j].text
            {
                table[(i + 1) * width + (j + 1)] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + (j + 1)])
            };
            table[i * width + j] = value;
        }
    }

    let mut ops = Vec::with_capacity(n + m);
    let mut i = 0usize;
    let mut j = 0usize;
    while i < n && j < m {
        if before_tokens[i].kind == after_tokens[j].kind
            && before_tokens[i].text == after_tokens[j].text
        {
            ops.push(Op::Equal);
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + (j + 1)] {
            ops.push(Op::Delete(i));
            i += 1;
        } else {
            ops.push(Op::Insert(j));
            j += 1;
        }
    }
    while i < n {
        ops.push(Op::Delete(i));
        i += 1;
    }
    while j < m {
        ops.push(Op::Insert(j));
        j += 1;
    }

    let mut hunks = Vec::new();
    let mut bi = 0usize;
    let mut ai = 0usize;
    let mut before_start: Option<usize> = None;
    let mut after_start: Option<usize> = None;
    let mut removed_indices: Vec<usize> = Vec::new();
    let mut added_indices: Vec<usize> = Vec::new();

    let flush = |hunks: &mut Vec<XmlTokenHunk>,
                 bi: usize,
                 ai: usize,
                 before_start: &mut Option<usize>,
                 after_start: &mut Option<usize>,
                 removed_indices: &mut Vec<usize>,
                 added_indices: &mut Vec<usize>| {
        if removed_indices.is_empty() && added_indices.is_empty() {
            return;
        }
        let b_start = before_start.unwrap_or(bi);
        let b_end = b_start + removed_indices.len();
        let a_start = after_start.unwrap_or(ai);
        let a_end = a_start + added_indices.len();
        let before_range = b_start..b_end;
        let after_range = a_start..a_end;
        let before_span = span_for_tokens(&before_tokens, &before_range);
        let after_span = span_for_tokens(&after_tokens, &after_range);
        hunks.push(XmlTokenHunk {
            before_tokens: before_range,
            after_tokens: after_range,
            before_span,
            after_span,
            removed: removed_indices
                .iter()
                .map(|index| before_tokens[*index].clone())
                .collect(),
            added: added_indices
                .iter()
                .map(|index| after_tokens[*index].clone())
                .collect(),
        });
        *before_start = None;
        *after_start = None;
        removed_indices.clear();
        added_indices.clear();
    };

    for op in ops {
        match op {
            Op::Equal => {
                flush(
                    &mut hunks,
                    bi,
                    ai,
                    &mut before_start,
                    &mut after_start,
                    &mut removed_indices,
                    &mut added_indices,
                );
                bi += 1;
                ai += 1;
            }
            Op::Delete(index) => {
                if before_start.is_none() && after_start.is_none() {
                    before_start = Some(bi);
                    after_start = Some(ai);
                }
                removed_indices.push(index);
                bi += 1;
            }
            Op::Insert(index) => {
                if before_start.is_none() && after_start.is_none() {
                    before_start = Some(bi);
                    after_start = Some(ai);
                }
                added_indices.push(index);
                ai += 1;
            }
        }
    }
    flush(
        &mut hunks,
        bi,
        ai,
        &mut before_start,
        &mut after_start,
        &mut removed_indices,
        &mut added_indices,
    );

    Ok(XmlTokenDiff {
        before_token_count: n,
        after_token_count: m,
        hunks,
    })
}

/// Computes a token-level XML diff and checks each hunk against `whitelist`.
///
/// # Errors
///
/// Returns the same typed errors as [`diff_xml_tokens`].
pub fn verify_xml_diff(
    before: &[u8],
    after: &[u8],
    whitelist: &XmlChangeWhitelist,
    limits: &Limits,
) -> OoxmlResult<WhitelistedXmlDiff> {
    let diff = diff_xml_tokens(before, after, limits)?;
    let mut allowed_hunks = Vec::new();
    let mut unexpected_hunks = Vec::new();
    for (index, hunk) in diff.hunks.iter().enumerate() {
        if whitelist.permits(hunk) {
            allowed_hunks.push(index);
        } else {
            unexpected_hunks.push(hunk.clone());
        }
    }
    Ok(WhitelistedXmlDiff {
        diff,
        allowed_hunks,
        unexpected_hunks,
    })
}
