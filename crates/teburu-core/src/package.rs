//! OPC package model: validated part names, ordered raw parts, ZIP entry
//! metadata, original archive bytes for F0 pass-through, and dirty tracking.
//!
//! This module performs no ZIP/XML parsing and has no I/O. It is the
//! parser-independent representation that `teburu-ooxml` populates and patches:
//! every part payload is preserved verbatim, content-type/relationship parts are
//! retained as ordinary raw parts with optional roles, and the original archive
//! bytes are kept for byte-identical F0 emission.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};

/// Canonical package part name for OPC content types.
pub const CONTENT_TYPES_PART_NAME: &str = "[Content_Types].xml";

/// Canonical package part name for the root package relationships part.
pub const ROOT_RELATIONSHIPS_PART_NAME: &str = "_rels/.rels";

/// Canonical package part name for a read-only VBA project.
pub const VBA_PROJECT_PART_NAME: &str = "xl/vbaProject.bin";

/// Errors produced when validating or normalizing an OPC part name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PartNameError {
    /// The input was empty (or only a leading slash).
    Empty,
    /// More than one leading slash was supplied.
    MultipleLeadingSlashes,
    /// The name ended with `/`.
    TrailingSlash,
    /// An empty path segment (`//`) was present.
    EmptySegment,
    /// A `.` or `..` traversal segment (including percent-encoded variants) was present.
    Traversal,
    /// A backslash was present; part names use `/` separators only.
    Backslash,
    /// A colon was present; absolute filesystem paths and URIs are not part names.
    Colon,
    /// A character that is not allowed in a package part name was present.
    ForbiddenCharacter(char),
}

impl fmt::Display for PartNameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("package part name is empty"),
            Self::MultipleLeadingSlashes => {
                formatter.write_str("package part name has multiple leading slashes")
            }
            Self::TrailingSlash => formatter.write_str("package part name ends with '/'"),
            Self::EmptySegment => formatter.write_str("package part name has an empty segment"),
            Self::Traversal => {
                formatter.write_str("package part name contains a traversal segment")
            }
            Self::Backslash => formatter.write_str("package part name contains a backslash"),
            Self::Colon => {
                formatter.write_str("package part name contains ':' (absolute path or URI)")
            }
            Self::ForbiddenCharacter(ch) => {
                write!(
                    formatter,
                    "package part name contains forbidden character {ch:?}"
                )
            }
        }
    }
}

impl std::error::Error for PartNameError {}

/// A validated and normalized OPC package part name.
///
/// # Normalization and validation
///
/// - A single leading `/` (OPC root-relative form) is accepted and stripped;
///   the canonical stored form has **no** leading slash, matching ordinary ZIP
///   entry names (`xl/workbook.xml`). [`Self::opc_name`] formats the leading-slash
///   OPC form.
/// - Empty input, a bare `/`, multiple leading slashes, empty segments (`a//b`),
///   trailing `/`, backslashes, colons (Windows drives, `file:` URIs), `?`, `#`,
///   whitespace, control characters, and `.`/`..` segments (including
///   percent-encoded `%2e`/`%2e%2e`) are rejected.
/// - The name is always package-relative and can never escape a package root.
///
/// # Examples
///
/// ```
/// use teburu_core::package::PartName;
///
/// let name = PartName::new("/xl/workbook.xml").expect("valid part");
/// assert_eq!(name.as_str(), "xl/workbook.xml");
/// assert_eq!(name.opc_name(), "/xl/workbook.xml");
/// assert!(PartName::new("../escape.xml").is_err());
/// assert!(PartName::new("C:/absolute.xml").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PartName(String);

impl PartName {
    /// Validates and normalizes a package part name.
    ///
    /// # Errors
    ///
    /// Returns [`PartNameError`] if the name is empty, contains traversal or
    /// absolute-path markers, or contains forbidden characters.
    pub fn new(name: impl Into<String>) -> Result<Self, PartNameError> {
        let name = name.into();
        let normalized = normalize_part_name(&name)?;
        Ok(Self(normalized))
    }

    /// Alias for [`Self::new`].
    ///
    /// # Errors
    ///
    /// Returns [`PartNameError`] if the name is invalid.
    pub fn parse(name: &str) -> Result<Self, PartNameError> {
        Self::new(name)
    }

    /// Returns the canonical package-relative name without a leading slash.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes the name and returns the canonical string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    /// Returns the OPC-style name with a single leading slash.
    #[must_use]
    pub fn opc_name(&self) -> String {
        let mut out = String::with_capacity(self.0.len() + 1);
        out.push('/');
        out.push_str(&self.0);
        out
    }
}

impl AsRef<str> for PartName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PartName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for PartName {
    type Err = PartNameError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::new(input)
    }
}

impl TryFrom<&str> for PartName {
    type Error = PartNameError;

    fn try_from(input: &str) -> Result<Self, Self::Error> {
        Self::new(input)
    }
}

impl TryFrom<String> for PartName {
    type Error = PartNameError;

    fn try_from(input: String) -> Result<Self, Self::Error> {
        Self::new(input)
    }
}

fn normalize_part_name(input: &str) -> Result<String, PartNameError> {
    if input.is_empty() {
        return Err(PartNameError::Empty);
    }
    let stripped = input.strip_prefix('/').unwrap_or(input);
    if stripped.is_empty() {
        return Err(PartNameError::Empty);
    }
    if stripped.starts_with('/') {
        return Err(PartNameError::MultipleLeadingSlashes);
    }
    if stripped.ends_with('/') {
        return Err(PartNameError::TrailingSlash);
    }
    for ch in stripped.chars() {
        match ch {
            '\\' => return Err(PartNameError::Backslash),
            ':' => return Err(PartNameError::Colon),
            '?' | '#' => return Err(PartNameError::ForbiddenCharacter(ch)),
            _ if ch.is_control() || ch.is_whitespace() => {
                return Err(PartNameError::ForbiddenCharacter(ch));
            }
            _ => {}
        }
    }
    for segment in stripped.split('/') {
        if segment.is_empty() {
            return Err(PartNameError::EmptySegment);
        }
        let folded = segment.to_ascii_lowercase();
        if segment == "."
            || segment == ".."
            || folded.contains("%2e")
            || folded.contains("%2f")
            || folded.contains("%5c")
        {
            return Err(PartNameError::Traversal);
        }
    }
    Ok(stripped.to_owned())
}

/// Compression method recorded in a ZIP entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum CompressionMethod {
    /// No compression (ZIP method 0).
    #[default]
    Stored,
    /// Deflate compression (ZIP method 8).
    Deflated,
    /// Any other raw ZIP method code.
    Other(u16),
}

impl CompressionMethod {
    /// Converts a raw ZIP compression method code into a [`CompressionMethod`].
    #[must_use]
    pub const fn from_u16(value: u16) -> Self {
        match value {
            0 => Self::Stored,
            8 => Self::Deflated,
            other => Self::Other(other),
        }
    }

    /// Returns the raw ZIP compression method code.
    #[must_use]
    pub const fn to_u16(self) -> u16 {
        match self {
            Self::Stored => 0,
            Self::Deflated => 8,
            Self::Other(other) => other,
        }
    }

    /// Returns whether the method is [`CompressionMethod::Stored`].
    #[must_use]
    pub const fn is_stored(self) -> bool {
        matches!(self, Self::Stored)
    }

    /// Returns whether the method is [`CompressionMethod::Deflated`].
    #[must_use]
    pub const fn is_deflated(self) -> bool {
        matches!(self, Self::Deflated)
    }
}

/// ZIP entry-level metadata preserved for lossless re-emission.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZipEntryMetadata {
    /// Uncompressed payload CRC-32 value.
    pub crc32: u32,
    /// Compressed payload size in bytes.
    pub compressed_size: u64,
    /// Uncompressed payload size in bytes.
    pub uncompressed_size: u64,
    /// ZIP compression method.
    pub compression_method: CompressionMethod,
    /// MS-DOS modification time word.
    pub dos_time: u16,
    /// MS-DOS modification date word.
    pub dos_date: u16,
    /// General-purpose bit flags.
    pub flags: u16,
    /// Optional raw entry comment bytes.
    pub comment: Option<Vec<u8>>,
    /// Optional raw extra-field bytes.
    pub extra: Option<Vec<u8>>,
}

/// Semantic role of a package part, used for lightweight lookup without XML
/// parsing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartRole {
    /// `[Content_Types].xml` content-types stream.
    ContentTypes,
    /// A package or part relationships stream (`*.rels`).
    Relationships,
    /// Main workbook part.
    Workbook,
    /// A worksheet part.
    Worksheet,
    /// Shared-strings table.
    SharedStrings,
    /// Styles part.
    Styles,
    /// Theme part.
    Theme,
    /// Table (`ListObject`) part.
    Table,
    /// Read-only VBA project (`vbaProject.bin`).
    VbaProject,
    /// Calculation chain part.
    CalcChain,
    /// Cell metadata part.
    Metadata,
    /// Drawing part.
    Drawing,
    /// Chart part.
    Chart,
    /// Custom XML part.
    CustomXml,
    /// Any other part role tag.
    Other(String),
}

impl PartRole {
    /// Returns the stable lowercase role name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::ContentTypes => "content_types",
            Self::Relationships => "relationships",
            Self::Workbook => "workbook",
            Self::Worksheet => "worksheet",
            Self::SharedStrings => "shared_strings",
            Self::Styles => "styles",
            Self::Theme => "theme",
            Self::Table => "table",
            Self::VbaProject => "vba_project",
            Self::CalcChain => "calc_chain",
            Self::Metadata => "metadata",
            Self::Drawing => "drawing",
            Self::Chart => "chart",
            Self::CustomXml => "custom_xml",
            Self::Other(name) => name.as_str(),
        }
    }
}

impl fmt::Display for PartRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A validated part can discard its cache without changing its logical bytes.
/// Clones share immutable bytes, but evict and mutate independently.
#[derive(Clone)]
enum Payload {
    Bytes(Arc<Vec<u8>>),
    Replay {
        len: usize,
        load: Arc<dyn Fn() -> Vec<u8> + Send + Sync + std::panic::RefUnwindSafe>,
        cache: OnceLock<Arc<Vec<u8>>>,
    },
}

impl Payload {
    fn bytes(&self) -> &Arc<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Replay { load, cache, .. } => cache.get_or_init(|| Arc::new(load())),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Replay { len, .. } => *len,
        }
    }
}

impl fmt::Debug for Payload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Payload").field("len", &self.len()).finish()
    }
}

impl PartialEq for Payload {
    fn eq(&self, other: &Self) -> bool {
        if let (Self::Replay { load: a, .. }, Self::Replay { load: b, .. }) = (self, other)
            && Arc::ptr_eq(a, b)
        {
            return true;
        }
        self.len() == other.len() && self.bytes() == other.bytes()
    }
}

impl Eq for Payload {}

/// One raw OPC package part with payload, optional content type/role, ZIP
/// metadata, and a dirty flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePart {
    name: PartName,
    content_type: Option<String>,
    payload: Payload,
    metadata: ZipEntryMetadata,
    role: Option<PartRole>,
    dirty: bool,
}

impl PackagePart {
    /// Creates a clean raw part with default metadata.
    #[must_use]
    pub fn new(name: PartName, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            name,
            content_type: None,
            payload: Payload::Bytes(Arc::new(payload.into())),
            metadata: ZipEntryMetadata::default(),
            role: None,
            dirty: false,
        }
    }

    /// Sets the part content type (useful for `[Content_Types].xml` overrides
    /// or a parsed content-type view).
    #[must_use]
    pub fn with_content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// Sets the ZIP entry metadata.
    #[must_use]
    pub fn with_metadata(mut self, metadata: ZipEntryMetadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Sets the semantic role.
    #[must_use]
    pub fn with_role(mut self, role: PartRole) -> Self {
        self.role = Some(role);
        self
    }

    /// Returns the canonical part name.
    #[must_use]
    pub const fn name(&self) -> &PartName {
        &self.name
    }

    /// Returns the optional content type.
    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// Supplies deterministic replay for a validated payload. The reader
    /// must return the same bytes from an immutable source on every call.
    #[must_use]
    pub fn with_payload_replay(
        mut self,
        load: impl Fn() -> Vec<u8> + Send + Sync + std::panic::RefUnwindSafe + 'static,
    ) -> Self {
        self.payload = Payload::Replay {
            len: self.payload_len(),
            load: Arc::new(load),
            cache: OnceLock::from(Arc::clone(self.payload.bytes())),
        };
        self
    }

    /// Creates a clean part after streaming verification of its length and
    /// contents. The immutable source must reproduce the verified bytes.
    #[must_use]
    pub fn from_payload_replay(
        name: PartName,
        len: usize,
        load: impl Fn() -> Vec<u8> + Send + Sync + std::panic::RefUnwindSafe + 'static,
    ) -> Self {
        Self {
            name,
            payload: Payload::Replay {
                len,
                load: Arc::new(load),
                cache: OnceLock::new(),
            },
            content_type: None,
            metadata: ZipEntryMetadata::default(),
            role: None,
            dirty: false,
        }
    }

    /// Returns whether the payload is available without replaying its source.
    #[must_use]
    pub fn is_payload_resident(&self) -> bool {
        match &self.payload {
            Payload::Bytes(_) => true,
            Payload::Replay { cache, .. } => cache.get().is_some(),
        }
    }

    /// Returns the raw payload bytes, caching them on first access after release.
    #[must_use]
    pub fn payload(&self) -> &[u8] {
        self.payload.bytes()
    }

    /// Returns the raw payload length in bytes.
    #[must_use]
    pub fn payload_len(&self) -> usize {
        self.payload.len()
    }

    /// Returns mutable access to the payload bytes, marking this part dirty.
    pub fn payload_mut(&mut self) -> &mut Vec<u8> {
        self.dirty = true;
        if let Payload::Replay { .. } = self.payload {
            self.payload = Payload::Bytes(Arc::clone(self.payload.bytes()));
        }
        match &mut self.payload {
            Payload::Bytes(bytes) => Arc::make_mut(bytes),
            Payload::Replay { .. } => unreachable!("converted to owned bytes above"),
        }
    }

    /// Replaces the payload, marking this part dirty when the bytes change.
    ///
    /// Returns `true` when the payload changed.
    pub fn set_payload(&mut self, payload: impl Into<Vec<u8>>) -> bool {
        let payload = payload.into();
        if self.payload() == payload {
            return false;
        }
        self.payload = Payload::Bytes(Arc::new(payload));
        self.dirty = true;
        true
    }

    /// Returns the ZIP entry metadata.
    #[must_use]
    pub const fn metadata(&self) -> &ZipEntryMetadata {
        &self.metadata
    }

    /// Replaces the ZIP entry metadata, marking this part dirty when it changes.
    ///
    /// Returns `true` when the metadata changed.
    pub fn set_metadata(&mut self, metadata: ZipEntryMetadata) -> bool {
        if self.metadata == metadata {
            return false;
        }
        self.metadata = metadata;
        self.dirty = true;
        true
    }

    /// Returns the semantic role, if assigned.
    #[must_use]
    pub const fn role(&self) -> Option<&PartRole> {
        self.role.as_ref()
    }

    /// Replaces the semantic role, marking this part dirty when it changes.
    ///
    /// Returns `true` when the role changed.
    pub fn set_role(&mut self, role: Option<PartRole>) -> bool {
        if self.role == role {
            return false;
        }
        self.role = role;
        self.dirty = true;
        true
    }

    /// Replaces the content type, marking this part dirty when it changes.
    ///
    /// Returns `true` when the content type changed.
    pub fn set_content_type(&mut self, content_type: Option<String>) -> bool {
        if self.content_type == content_type {
            return false;
        }
        self.content_type = content_type;
        self.dirty = true;
        true
    }

    /// Returns whether this part has unsaved modifications.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Marks this part as dirty.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Returns whether two parts have identical names, content types, payloads,
    /// metadata, and roles (ignoring dirty flags).
    #[must_use]
    pub fn has_same_content(&self, other: &Self) -> bool {
        self.name == other.name
            && self.content_type == other.content_type
            && self.payload == other.payload
            && self.metadata == other.metadata
            && self.role == other.role
    }
}

/// Errors produced by package operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    /// A part with this exact name already exists.
    DuplicatePart {
        /// Duplicated part name.
        name: PartName,
    },
    /// A part name differs only by ASCII case from an existing part.
    CaseConflict {
        /// Existing part name.
        existing: PartName,
        /// Incoming conflicting name.
        incoming: PartName,
    },
    /// A replacement/removal referenced a missing part.
    PartNotFound {
        /// Missing part name.
        name: PartName,
    },
}

impl fmt::Display for PackageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicatePart { name } => write!(formatter, "duplicate package part {name}"),
            Self::CaseConflict { existing, incoming } => write!(
                formatter,
                "package part {incoming} conflicts by case with existing part {existing}"
            ),
            Self::PartNotFound { name } => write!(formatter, "package part {name} not found"),
        }
    }
}

impl std::error::Error for PackageError {}

/// OOXML-level protection marker state for a raw `vbaProject.bin` part.
///
/// Real VBA project protection fields (`CMG`/`DPB`/`GC`) live inside the CFB
/// container and are decoded read-only by `teburu-vba`; the core package model
/// exposes package-level markers (for example a companion
/// `vbaProjectSignature.bin` part) plus a CFB-header flag without ever
/// rewriting bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VbaProjectProtection {
    /// No OOXML-level protection/signature marker detected.
    #[default]
    Unknown,
    /// An OOXML-level signature/protection marker part is present alongside
    /// the VBA project.
    ProtectedMarker,
}

impl VbaProjectProtection {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::ProtectedMarker => "protected_marker",
        }
    }

    /// Returns whether an OOXML-level protection marker was detected.
    #[must_use]
    pub const fn is_protected_marker(self) -> bool {
        matches!(self, Self::ProtectedMarker)
    }
}

/// Read-only metadata for a raw `vbaProject.bin` part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaProjectMetadata {
    /// Canonical part name (normally `xl/vbaProject.bin`).
    pub name: PartName,
    /// Raw byte length.
    pub size: usize,
    /// Lowercase SHA-256 hex digest of the raw bytes.
    pub sha256: String,
    /// Declared content type, if any.
    pub content_type: Option<String>,
    /// Whether the raw bytes start with the OLE/CFB magic header.
    pub cfb_container: bool,
    /// Related VBA project signature parts found in the package.
    pub signature_parts: Vec<PartName>,
    /// OOXML-level protection marker state.
    pub protection: VbaProjectProtection,
}

impl VbaProjectMetadata {
    /// Returns whether an OOXML-level protection marker was detected.
    #[must_use]
    pub const fn is_protected_marker(&self) -> bool {
        self.protection.is_protected_marker()
    }
}

fn has_cfb_header(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
}

/// Ordered OPC package with raw parts, original archive bytes, and dirty state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Package {
    parts: Vec<PackagePart>,
    index: BTreeMap<PartName, usize>,
    original_archive: Option<Arc<Vec<u8>>>,
    removed_parts: Vec<PartName>,
    dirty: bool,
}

impl Package {
    /// Creates an empty package without original archive bytes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a package from ordered parts and optional original archive bytes.
    ///
    /// Part order is preserved exactly as supplied.
    ///
    /// # Errors
    ///
    /// Returns [`PackageError::DuplicatePart`] or [`PackageError::CaseConflict`]
    /// when two parts share the same name or differ only by ASCII case.
    pub fn from_parts(
        parts: Vec<PackagePart>,
        original_archive: Option<Vec<u8>>,
    ) -> Result<Self, PackageError> {
        let mut package = Self {
            parts: Vec::new(),
            index: BTreeMap::new(),
            original_archive: original_archive.map(Arc::new),
            removed_parts: Vec::new(),
            dirty: false,
        };
        for part in parts {
            if let Some(existing) = package.parts.iter().find(|existing| {
                existing
                    .name
                    .as_str()
                    .eq_ignore_ascii_case(part.name.as_str())
            }) {
                if existing.name == part.name {
                    return Err(PackageError::DuplicatePart {
                        name: part.name.clone(),
                    });
                }
                return Err(PackageError::CaseConflict {
                    existing: existing.name.clone(),
                    incoming: part.name.clone(),
                });
            }
            let idx = package.parts.len();
            package.index.insert(part.name.clone(), idx);
            package.parts.push(part);
        }
        Ok(package)
    }

    /// Attaches immutable archive bytes shared with validated part readers.
    #[must_use]
    pub fn with_shared_original_archive(mut self, bytes: Arc<Vec<u8>>) -> Self {
        self.original_archive = Some(bytes);
        self
    }

    /// Releases the cached bytes of a replayable part. Other parts are unchanged.
    pub fn release_part_payload(&mut self, name: &PartName) {
        if let Some(index) = self.part_index(name)
            && let Payload::Replay { cache, .. } = &mut self.parts[index].payload
        {
            cache.take();
        }
    }

    /// Sets the original archive bytes without changing dirty state.
    ///
    /// Intended for constructing an imported package baseline before any
    /// mutation.
    #[must_use]
    pub fn with_original_archive(mut self, original_archive: Vec<u8>) -> Self {
        self.original_archive = Some(Arc::new(original_archive));
        self
    }

    /// Returns the parts in package/archive order.
    #[must_use]
    pub fn parts(&self) -> &[PackagePart] {
        &self.parts
    }

    /// Returns the number of parts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.parts.len()
    }

    /// Returns whether there are no parts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Returns the part with the exact canonical name.
    #[must_use]
    pub fn part(&self, name: &PartName) -> Option<&PackagePart> {
        let index = self.index.get(name)?;
        self.parts.get(*index)
    }

    /// Returns the part with a parsed/normalized name, or `None` if the name is
    /// invalid or absent.
    #[must_use]
    pub fn part_by_name(&self, name: &str) -> Option<&PackagePart> {
        let parsed = PartName::new(name).ok()?;
        self.part(&parsed)
    }

    /// Returns whether a part with the exact canonical name exists.
    #[must_use]
    pub fn contains(&self, name: &PartName) -> bool {
        self.index.contains_key(name)
    }

    /// Returns whether a part with a parsed/normalized name exists.
    #[must_use]
    pub fn contains_name(&self, name: &str) -> bool {
        PartName::new(name).is_ok_and(|parsed| self.index.contains_key(&parsed))
    }

    /// Returns the part index in package order.
    #[must_use]
    pub fn part_index(&self, name: &PartName) -> Option<usize> {
        self.index.get(name).copied()
    }

    /// Inserts a new part, rejecting duplicate and case-conflicting names.
    ///
    /// Marks the package and inserted part dirty.
    ///
    /// # Errors
    ///
    /// Returns [`PackageError::DuplicatePart`] or [`PackageError::CaseConflict`]
    /// when the name collides with an existing part.
    pub fn insert_part(&mut self, mut part: PackagePart) -> Result<(), PackageError> {
        if self.index.contains_key(&part.name) {
            return Err(PackageError::DuplicatePart {
                name: part.name.clone(),
            });
        }
        if let Some(existing) = self.parts.iter().find(|existing| {
            existing
                .name
                .as_str()
                .eq_ignore_ascii_case(part.name.as_str())
        }) {
            return Err(PackageError::CaseConflict {
                existing: existing.name.clone(),
                incoming: part.name.clone(),
            });
        }
        part.mark_dirty();
        let idx = self.parts.len();
        self.index.insert(part.name.clone(), idx);
        self.parts.push(part);
        self.dirty = true;
        Ok(())
    }

    /// Replaces an existing part, preserving its position in the package.
    ///
    /// If the incoming content, metadata, role, and content type are identical
    /// to the existing part (ignoring dirty flags), this is a no-op returning
    /// `Ok(None)` and does not mark anything dirty. Otherwise the part is
    /// marked dirty, the package is marked dirty, and the previous part is
    /// returned.
    ///
    /// # Errors
    ///
    /// Returns [`PackageError::PartNotFound`] if no exact-name part exists, or
    /// [`PackageError::CaseConflict`] if the name collides with another part.
    pub fn replace_part(
        &mut self,
        mut part: PackagePart,
    ) -> Result<Option<PackagePart>, PackageError> {
        let Some(&idx) = self.index.get(&part.name) else {
            return Err(PackageError::PartNotFound {
                name: part.name.clone(),
            });
        };
        if let Some(other) = self
            .parts
            .iter()
            .enumerate()
            .find_map(|(other_idx, existing)| {
                if other_idx != idx
                    && existing
                        .name
                        .as_str()
                        .eq_ignore_ascii_case(part.name.as_str())
                {
                    Some(existing)
                } else {
                    None
                }
            })
        {
            return Err(PackageError::CaseConflict {
                existing: other.name.clone(),
                incoming: part.name.clone(),
            });
        }
        if self.parts[idx].has_same_content(&part) {
            return Ok(None);
        }
        part.mark_dirty();
        let previous = std::mem::replace(&mut self.parts[idx], part);
        self.dirty = true;
        Ok(Some(previous))
    }

    /// Removes a part by exact name, marking the package dirty and recording
    /// the removed part name.
    pub fn remove_part(&mut self, name: &PartName) -> Option<PackagePart> {
        let idx = self.index.remove(name)?;
        let removed = self.parts.remove(idx);
        self.rebuild_index();
        if !self.removed_parts.contains(name) {
            self.removed_parts.push(name.clone());
        }
        self.dirty = true;
        Some(removed)
    }

    /// Removes a part by parsed/normalized name.
    pub fn remove_part_by_name(&mut self, name: &str) -> Option<PackagePart> {
        let parsed = PartName::new(name).ok()?;
        self.remove_part(&parsed)
    }

    /// Returns the original archive bytes supplied at import time, if any.
    #[must_use]
    pub fn original_archive(&self) -> Option<&[u8]> {
        self.original_archive.as_deref().map(Vec::as_slice)
    }

    /// Returns whether original archive bytes are stored.
    #[must_use]
    pub fn has_original_archive(&self) -> bool {
        self.original_archive.is_some()
    }

    /// Returns whether this package has any unsaved modifications or dirty
    /// parts.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty || !self.removed_parts.is_empty() || self.parts.iter().any(PackagePart::is_dirty)
    }

    /// Returns whether the package is untouched and eligible for F0 pass-through:
    /// original archive bytes are present and nothing is dirty/removed.
    #[must_use]
    pub fn is_pristine(&self) -> bool {
        self.original_archive.is_some() && !self.is_dirty()
    }

    /// Iterates parts marked dirty in package order.
    pub fn dirty_parts(&self) -> impl Iterator<Item = &PackagePart> + '_ {
        self.parts.iter().filter(|part| part.is_dirty())
    }

    /// Returns part names removed since import in removal order.
    #[must_use]
    pub fn removed_parts(&self) -> &[PartName] {
        &self.removed_parts
    }

    /// Returns the VBA project part (by role or canonical name), if present.
    #[must_use]
    pub fn vba_project_part(&self) -> Option<&PackagePart> {
        self.parts.iter().find(|part| {
            matches!(part.role(), Some(PartRole::VbaProject))
                || part
                    .name()
                    .as_str()
                    .eq_ignore_ascii_case(VBA_PROJECT_PART_NAME)
        })
    }

    /// Returns the raw read-only `vbaProject.bin` payload, if present.
    ///
    /// This helper never exposes mutable access; VBA project bytes are preserved
    /// verbatim and never rewritten by Teburu.
    #[must_use]
    pub fn vba_project_bytes(&self) -> Option<&[u8]> {
        self.vba_project_part().map(PackagePart::payload)
    }

    /// Returns read-only VBA project metadata (size, SHA-256, content type,
    /// CFB container flag, signature parts, and protection marker).
    #[must_use]
    pub fn vba_project_metadata(&self) -> Option<VbaProjectMetadata> {
        let part = self.vba_project_part()?;
        let bytes = part.payload();
        let sha256 = crate::sha256_hex(bytes);
        let mut signature_parts: Vec<PartName> = self
            .parts
            .iter()
            .filter(|candidate| {
                let lower_name = candidate.name.as_str().to_ascii_lowercase();
                let lower_type = candidate
                    .content_type
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                lower_name.ends_with("/vbaprojectsignature.bin")
                    || lower_name.ends_with("/vbaprojectsignature")
                    || lower_type.contains("vbaprojectsignature")
            })
            .map(|candidate| candidate.name.clone())
            .collect();
        signature_parts.sort();
        let protection = if signature_parts.is_empty() {
            VbaProjectProtection::Unknown
        } else {
            VbaProjectProtection::ProtectedMarker
        };
        Some(VbaProjectMetadata {
            name: part.name.clone(),
            size: bytes.len(),
            sha256,
            content_type: part.content_type.clone(),
            cfb_container: has_cfb_header(bytes),
            signature_parts,
            protection,
        })
    }

    /// Returns the content-types part (`[Content_Types].xml`) if present.
    ///
    /// Raw XML bytes remain in the part payload; detailed parsing belongs to
    /// `teburu-ooxml`.
    #[must_use]
    pub fn content_types_part(&self) -> Option<&PackagePart> {
        self.parts.iter().find(|part| {
            matches!(part.role(), Some(PartRole::ContentTypes))
                || part
                    .name()
                    .as_str()
                    .eq_ignore_ascii_case(CONTENT_TYPES_PART_NAME)
        })
    }

    /// Returns raw `[Content_Types].xml` bytes, if present.
    #[must_use]
    pub fn content_types_bytes(&self) -> Option<&[u8]> {
        self.content_types_part().map(PackagePart::payload)
    }

    /// Returns the root package relationships part (`_rels/.rels`) if present.
    #[must_use]
    pub fn root_relationships_part(&self) -> Option<&PackagePart> {
        self.parts.iter().find(|part| {
            part.name()
                .as_str()
                .eq_ignore_ascii_case(ROOT_RELATIONSHIPS_PART_NAME)
        })
    }

    /// Returns raw root relationships bytes, if present.
    #[must_use]
    pub fn root_relationships_bytes(&self) -> Option<&[u8]> {
        self.root_relationships_part().map(PackagePart::payload)
    }

    /// Returns the declared content type for a part, if any.
    #[must_use]
    pub fn content_type_for(&self, name: &PartName) -> Option<&str> {
        self.part(name).and_then(PackagePart::content_type)
    }

    fn rebuild_index(&mut self) {
        self.index.clear();
        for (idx, part) in self.parts.iter().enumerate() {
            self.index.insert(part.name.clone(), idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONTENT_TYPES_PART_NAME, CompressionMethod, Package, PackageError, PackagePart, PartName,
        PartNameError, PartRole, ROOT_RELATIONSHIPS_PART_NAME, VBA_PROJECT_PART_NAME,
        ZipEntryMetadata,
    };

    fn name(value: &str) -> PartName {
        PartName::new(value).expect("valid part name")
    }

    fn part(path: &str, payload: &[u8]) -> PackagePart {
        PackagePart::new(name(path), payload.to_vec())
    }

    #[test]
    fn part_name_normalizes_leading_slash_and_round_trips() {
        let plain = PartName::new("xl/workbook.xml").expect("plain");
        let slashed = PartName::new("/xl/workbook.xml").expect("slashed");
        assert_eq!(plain, slashed);
        assert_eq!(plain.as_str(), "xl/workbook.xml");
        assert_eq!(plain.opc_name(), "/xl/workbook.xml");
        assert_eq!(plain.to_string(), "xl/workbook.xml");
        assert_eq!(plain.as_ref(), "xl/workbook.xml");
        assert_eq!(
            "xl/workbook.xml".parse::<PartName>().expect("fromstr"),
            plain
        );
        assert_eq!(
            PartName::try_from("/xl/workbook.xml").expect("tryfrom"),
            plain
        );
        assert_eq!(
            PartName::try_from(String::from("xl/workbook.xml")).expect("tryfrom string"),
            plain
        );
        assert_eq!(plain.clone().into_string(), "xl/workbook.xml");
        assert!(PartName::new("[Content_Types].xml").is_ok());
        assert!(PartName::new("_rels/.rels").is_ok());
        assert!(PartName::new("xl/worksheets/sheet1.xml").is_ok());
    }

    #[test]
    fn part_name_rejects_empty_traversal_and_absolute_paths() {
        assert_eq!(PartName::new(""), Err(PartNameError::Empty));
        assert_eq!(PartName::new("/"), Err(PartNameError::Empty));
        assert_eq!(
            PartName::new("//xl/workbook.xml"),
            Err(PartNameError::MultipleLeadingSlashes)
        );
        assert_eq!(
            PartName::new("xl/workbook.xml/"),
            Err(PartNameError::TrailingSlash)
        );
        assert_eq!(
            PartName::new("xl//workbook.xml"),
            Err(PartNameError::EmptySegment)
        );
        assert_eq!(
            PartName::new("../escape.xml"),
            Err(PartNameError::Traversal)
        );
        assert_eq!(
            PartName::new("xl/./workbook.xml"),
            Err(PartNameError::Traversal)
        );
        assert_eq!(
            PartName::new("xl/%2e%2e/workbook.xml"),
            Err(PartNameError::Traversal)
        );
        assert_eq!(
            PartName::new("xl/%2e%2e%2fsecret.xml"),
            Err(PartNameError::Traversal)
        );
        assert_eq!(
            PartName::new("xl/..%5csecret.xml"),
            Err(PartNameError::Traversal)
        );
        assert_eq!(
            PartName::new("xl\\workbook.xml"),
            Err(PartNameError::Backslash)
        );
        assert_eq!(
            PartName::new("C:/temp/workbook.xml"),
            Err(PartNameError::Colon)
        );
        assert_eq!(
            PartName::new("file:///tmp/workbook.xml"),
            Err(PartNameError::Colon)
        );
        assert_eq!(
            PartName::new("\\\\server\\share\\book.xml"),
            Err(PartNameError::Backslash)
        );
        assert!(matches!(
            PartName::new("xl/worksheets/bad name.xml"),
            Err(PartNameError::ForbiddenCharacter(' '))
        ));
        assert!(matches!(
            PartName::new("xl/workbook.xml?query"),
            Err(PartNameError::ForbiddenCharacter('?'))
        ));
        assert!(matches!(
            PartName::new("xl/workbook.xml#frag"),
            Err(PartNameError::ForbiddenCharacter('#'))
        ));
        assert!(matches!(
            PartName::new("xl/\0bad"),
            Err(PartNameError::ForbiddenCharacter('\0'))
        ));
        assert!(!PartNameError::Traversal.to_string().is_empty());
        assert!(!PartNameError::Colon.to_string().is_empty());
    }

    #[test]
    fn compression_method_round_trips_codes() {
        assert_eq!(CompressionMethod::from_u16(0), CompressionMethod::Stored);
        assert_eq!(CompressionMethod::from_u16(8), CompressionMethod::Deflated);
        assert_eq!(
            CompressionMethod::from_u16(99),
            CompressionMethod::Other(99)
        );
        assert_eq!(CompressionMethod::Stored.to_u16(), 0);
        assert_eq!(CompressionMethod::Deflated.to_u16(), 8);
        assert_eq!(CompressionMethod::Other(99).to_u16(), 99);
        assert_eq!(CompressionMethod::default(), CompressionMethod::Stored);
        assert!(CompressionMethod::Stored.is_stored());
        assert!(CompressionMethod::Deflated.is_deflated());
        assert!(!CompressionMethod::Other(12).is_deflated());
    }

    #[test]
    fn zip_metadata_has_defaults_and_preserves_optional_bytes() {
        let metadata = ZipEntryMetadata::default();
        assert_eq!(metadata.crc32, 0);
        assert_eq!(metadata.compression_method, CompressionMethod::Stored);
        assert_eq!(metadata.comment, None);
        assert_eq!(metadata.extra, None);
        let custom = ZipEntryMetadata {
            crc32: 0xdead_beef,
            compressed_size: 10,
            uncompressed_size: 42,
            compression_method: CompressionMethod::Deflated,
            dos_time: 0x6c20,
            dos_date: 0x5a21,
            flags: 0x0800,
            comment: Some(b"note".to_vec()),
            extra: Some(vec![1, 2, 3]),
        };
        let mut part = part("xl/workbook.xml", b"<workbook/>").with_metadata(custom.clone());
        assert_eq!(part.metadata(), &custom);
        assert!(part.metadata().comment.as_deref() == Some(b"note".as_slice()));
        assert!(!part.set_metadata(custom));
    }

    #[test]
    fn package_preserves_part_order_and_lookup() {
        let parts = vec![
            part("xl/workbook.xml", b"workbook"),
            part("xl/worksheets/sheet1.xml", b"sheet"),
            part("[Content_Types].xml", b"types"),
        ];
        let package = Package::from_parts(parts, Some(b"PK-archive".to_vec())).expect("package");
        let names: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
        assert_eq!(
            names,
            [
                "xl/workbook.xml",
                "xl/worksheets/sheet1.xml",
                "[Content_Types].xml"
            ]
        );
        assert_eq!(package.len(), 3);
        assert!(!package.is_empty());
        assert_eq!(
            package
                .part(&name("xl/workbook.xml"))
                .expect("part")
                .payload(),
            b"workbook"
        );
        assert_eq!(
            package
                .part_by_name("/xl/worksheets/sheet1.xml")
                .expect("part")
                .payload(),
            b"sheet"
        );
        assert!(package.part_by_name("../bad").is_none());
        assert!(package.part_by_name("missing.xml").is_none());
        assert!(package.contains(&name("xl/workbook.xml")));
        assert!(package.contains_name("/xl/workbook.xml"));
        assert!(!package.contains_name(""));
        assert_eq!(package.part_index(&name("[Content_Types].xml")), Some(2));
        assert_eq!(package.part_index(&name("missing")), None);
    }

    #[test]
    fn from_parts_rejects_duplicates_and_case_conflicts() {
        let duplicate =
            Package::from_parts(vec![part("xl/a.xml", b"1"), part("/xl/a.xml", b"2")], None);
        assert_eq!(
            duplicate,
            Err(PackageError::DuplicatePart {
                name: name("xl/a.xml")
            })
        );
        let conflict =
            Package::from_parts(vec![part("xl/A.xml", b"1"), part("xl/a.xml", b"2")], None);
        assert_eq!(
            conflict,
            Err(PackageError::CaseConflict {
                existing: name("xl/A.xml"),
                incoming: name("xl/a.xml")
            })
        );
        assert!(
            !PackageError::PartNotFound { name: name("x") }
                .to_string()
                .is_empty()
        );
    }

    #[test]
    fn insert_part_marks_dirty_and_rejects_conflicts() {
        let mut package = Package::new();
        assert!(!package.is_dirty());
        assert!(!package.is_pristine());
        package
            .insert_part(part("xl/workbook.xml", b"wb"))
            .expect("insert");
        assert!(package.is_dirty());
        assert!(
            package
                .part(&name("xl/workbook.xml"))
                .expect("part")
                .is_dirty()
        );
        assert_eq!(
            package.insert_part(part("xl/workbook.xml", b"other")),
            Err(PackageError::DuplicatePart {
                name: name("xl/workbook.xml")
            })
        );
        assert_eq!(
            package.insert_part(part("xl/Workbook.xml", b"case")),
            Err(PackageError::CaseConflict {
                existing: name("xl/workbook.xml"),
                incoming: name("xl/Workbook.xml")
            })
        );
        assert_eq!(package.len(), 1);
    }

    #[test]
    fn replace_part_is_noop_on_identical_content_and_dirty_otherwise() {
        let original = Package::from_parts(
            vec![
                part("xl/workbook.xml", b"old"),
                part("xl/styles.xml", b"styles"),
            ],
            Some(b"archive".to_vec()),
        )
        .expect("package");
        let mut package = original.clone();
        assert!(package.is_pristine());
        let same = part("xl/workbook.xml", b"old");
        assert_eq!(package.replace_part(same).expect("replace"), None);
        assert!(package.is_pristine());
        assert!(package.parts().iter().all(|p| !p.is_dirty()));

        let replacement = part("xl/workbook.xml", b"new");
        let previous = package
            .replace_part(replacement)
            .expect("replace")
            .expect("previous");
        assert_eq!(previous.payload(), b"old");
        assert_eq!(
            package
                .part(&name("xl/workbook.xml"))
                .expect("part")
                .payload(),
            b"new"
        );
        assert!(package.parts()[0].is_dirty());
        assert!(!package.parts()[1].is_dirty());
        assert!(package.is_dirty());
        assert!(!package.is_pristine());
        // Original part order is preserved after replacement.
        let names: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
        assert_eq!(names, ["xl/workbook.xml", "xl/styles.xml"]);
        assert_eq!(
            package.replace_part(part("xl/missing.xml", b"x")),
            Err(PackageError::PartNotFound {
                name: name("xl/missing.xml")
            })
        );
    }

    #[test]
    fn remove_part_marks_dirty_and_tracks_removed_names() {
        let mut package = Package::from_parts(
            vec![
                part("a.xml", b"a"),
                part("b.xml", b"b"),
                part("c.xml", b"c"),
            ],
            Some(b"archive".to_vec()),
        )
        .expect("package");
        let removed = package.remove_part(&name("b.xml")).expect("removed");
        assert_eq!(removed.payload(), b"b");
        assert_eq!(package.removed_parts(), &[name("b.xml")]);
        assert!(package.is_dirty());
        assert!(!package.is_pristine());
        let names: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
        assert_eq!(names, ["a.xml", "c.xml"]);
        assert_eq!(package.part(&name("c.xml")).expect("c").payload(), b"c");
        assert_eq!(package.part_index(&name("c.xml")), Some(1));
        assert!(package.remove_part(&name("b.xml")).is_none());
        let removed_by_name = package.remove_part_by_name("/c.xml").expect("removed c");
        assert_eq!(removed_by_name.payload(), b"c");
        assert!(package.remove_part_by_name("bad/../name").is_none());
        assert_eq!(package.removed_parts().len(), 2);
    }

    #[test]
    fn original_archive_accessor_and_with_original_archive() {
        let package = Package::from_parts(vec![part("a.xml", b"a")], None).expect("package");
        assert_eq!(package.original_archive(), None);
        assert!(!package.has_original_archive());
        assert!(!package.is_pristine());
        let package = package.with_original_archive(b"bytes".to_vec());
        assert_eq!(package.original_archive(), Some(b"bytes".as_slice()));
        assert!(package.has_original_archive());
        assert!(package.is_pristine());
        assert!(!package.is_dirty());
    }

    #[test]
    fn replay_cache_is_independent_of_clones_and_mutations() {
        let path = name("xl/worksheets/sheet1.xml");
        let part =
            PackagePart::new(path.clone(), b"abc".to_vec()).with_payload_replay(|| b"abc".to_vec());
        let mut package = Package::from_parts(vec![part], None).expect("package");
        let original = package.clone();
        package.release_part_payload(&path);
        assert_eq!(package, original);
        let part = package.part(&path).expect("part");
        assert_eq!(part.payload_len(), 3);
        assert!(!part.is_payload_resident());
        let mut edited = part.clone();
        edited.payload_mut().push(b'd');
        assert_eq!(edited.payload_len(), 4);
        package.replace_part(edited).expect("replace");
        package.release_part_payload(&path);
        assert_eq!(package.part(&path).expect("changed").payload(), b"abcd");
        assert_eq!(original.part(&path).expect("unchanged").payload(), b"abc");
    }

    #[test]
    fn part_mutation_helpers_mark_dirty_only_on_change() {
        let mut part = PackagePart::new(name("xl/sheet.xml"), b"abc".to_vec())
            .with_content_type("application/xml")
            .with_role(PartRole::Worksheet);
        assert!(!part.is_dirty());
        assert!(!part.set_payload(b"abc".to_vec()));
        assert!(!part.is_dirty());
        assert!(!part.set_content_type(Some("application/xml".to_owned())));
        assert!(!part.set_role(Some(PartRole::Worksheet)));
        assert!(!part.is_dirty());

        assert!(part.set_payload(b"xyz".to_vec()));
        assert!(part.is_dirty());
        assert_eq!(part.payload(), b"xyz");
        assert_eq!(part.payload_len(), 3);

        let mut clean = PackagePart::new(name("xl/other.xml"), Vec::new());
        clean.payload_mut().extend_from_slice(b"data");
        assert!(clean.is_dirty());
        clean.set_content_type(Some("text/xml".to_owned()));
        assert_eq!(clean.content_type(), Some("text/xml"));
        clean.set_role(Some(PartRole::Other("custom".to_owned())));
        assert_eq!(clean.role().expect("role").as_str(), "custom");
        assert_eq!(clean.role().expect("role").to_string(), "custom");
        clean.set_role(None);
        assert_eq!(clean.role(), None);
        clean.set_content_type(None);
        clean.mark_dirty();
    }

    #[test]
    fn vba_project_and_content_type_relationship_helpers() {
        let metadata = ZipEntryMetadata {
            compression_method: CompressionMethod::Deflated,
            crc32: 7,
            ..ZipEntryMetadata::default()
        };
        let parts = vec![
            part(CONTENT_TYPES_PART_NAME, b"<Types/>")
                .with_role(PartRole::ContentTypes)
                .with_content_type("application/xml"),
            part(ROOT_RELATIONSHIPS_PART_NAME, b"<Relationships/>")
                .with_role(PartRole::Relationships),
            part("xl/workbook.xml", b"<workbook/>").with_role(PartRole::Workbook),
            PackagePart::new(name(VBA_PROJECT_PART_NAME), b"OLE-PROJECT".to_vec())
                .with_metadata(metadata)
                .with_role(PartRole::VbaProject),
        ];
        let package = Package::from_parts(parts, Some(b"zip".to_vec())).expect("package");
        assert_eq!(package.content_types_bytes(), Some(b"<Types/>".as_slice()));
        assert_eq!(
            package.root_relationships_bytes(),
            Some(b"<Relationships/>".as_slice())
        );
        assert_eq!(
            package.content_type_for(&name(CONTENT_TYPES_PART_NAME)),
            Some("application/xml")
        );
        assert_eq!(package.content_type_for(&name("xl/workbook.xml")), None);
        assert_eq!(package.vba_project_bytes(), Some(b"OLE-PROJECT".as_slice()));
        assert_eq!(
            package.vba_project_part().expect("vba").name().as_str(),
            VBA_PROJECT_PART_NAME
        );
        let no_vba = Package::from_parts(vec![part("xl/workbook.xml", b"x")], None).expect("pkg");
        assert_eq!(no_vba.vba_project_bytes(), None);
        assert_eq!(no_vba.content_types_bytes(), None);
        assert_eq!(no_vba.root_relationships_bytes(), None);
        assert_eq!(PartRole::Styles.as_str(), "styles");
        assert_eq!(PartRole::SharedStrings.to_string(), "shared_strings");
    }

    #[test]
    fn vba_lookup_matches_by_canonical_name_case_insensitively() {
        let package =
            Package::from_parts(vec![part("xl/VBAPROJECT.BIN", b"macro")], None).expect("package");
        assert_eq!(package.vba_project_bytes(), Some(b"macro".as_slice()));
    }

    #[test]
    fn dirty_parts_iterator_is_deterministic() {
        let mut package = Package::from_parts(
            vec![part("a", b"a"), part("b", b"b"), part("c", b"c")],
            Some(b"z".to_vec()),
        )
        .expect("pkg");
        package.replace_part(part("c", b"cc")).expect("replace c");
        package.replace_part(part("a", b"aa")).expect("replace a");
        let dirty: Vec<&str> = package.dirty_parts().map(|p| p.name().as_str()).collect();
        assert_eq!(dirty, ["a", "c"]);
        assert_eq!(
            package.remove_part(&name("a")).expect("removed").payload(),
            b"aa"
        );
        let dirty: Vec<&str> = package.dirty_parts().map(|p| p.name().as_str()).collect();
        assert_eq!(dirty, ["c"]);
        assert!(package.is_dirty());
    }

    #[test]
    fn package_default_is_empty_clean_and_not_pristine() {
        let package = Package::default();
        assert_eq!(package, Package::new());
        assert!(package.is_empty());
        assert_eq!(package.len(), 0);
        assert!(!package.is_dirty());
        assert!(!package.is_pristine());
        assert_eq!(package.original_archive(), None);
        assert_eq!(package.removed_parts(), &[]);
    }

    #[test]
    fn replace_part_replaces_exact_name_and_insert_rejects_case_conflict() {
        let mut package =
            Package::from_parts(vec![part("xl/A.xml", b"a"), part("xl/b.xml", b"b")], None)
                .expect("pkg");
        let incoming = PackagePart::new(name("xl/b.xml"), b"new".to_vec());
        assert_eq!(
            package.replace_part(incoming),
            Ok(Some(part("xl/b.xml", b"b")))
        );
        assert_eq!(
            package.part(&name("xl/b.xml")).expect("b").payload(),
            b"new"
        );
        assert_eq!(
            package.insert_part(PackagePart::new(name("xl/B.xml"), b"x".to_vec())),
            Err(PackageError::CaseConflict {
                existing: name("xl/b.xml"),
                incoming: name("xl/B.xml")
            })
        );
    }
}
