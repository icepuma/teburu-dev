//! Typed errors for bundle construction, encoding, validation, and restoration.

use std::fmt;
use std::io;

use teburu_core::document::DocumentError;
use teburu_core::workbook::WorkbookError;
use teburu_graph::GraphInvariantError;

use crate::base64::Base64Error;
use crate::json::JsonError;
use crate::ndjson::NdjsonError;

/// Error returned by all bundle export, import, validation, and restore
/// operations.
///
/// Errors are deterministic and typed; callers can distinguish schema-version
/// refusals, malformed wire data, integrity failures, resource limits, graph
/// invariants, and graph-only read-only refusal without parsing error strings.
#[derive(Debug)]
pub enum BundleError {
    /// JSON parsing or canonical serialization failed.
    Json {
        /// Operation/context in which the failure occurred.
        context: &'static str,
        /// Underlying JSON error.
        source: JsonError,
    },
    /// NDJSON framing or per-line JSON parsing failed.
    Ndjson {
        /// Table or operation context.
        context: &'static str,
        /// Underlying NDJSON error.
        source: NdjsonError,
    },
    /// Strict Base64 decoding failed.
    Base64 {
        /// Field or operation context.
        context: String,
        /// Underlying Base64 error.
        source: Base64Error,
    },
    /// Underlying I/O failed while reading or writing a stream.
    Io {
        /// Operation/context.
        context: &'static str,
        /// Underlying I/O error.
        source: io::Error,
    },
    /// A ZIP container was malformed, truncated, encrypted, or otherwise
    /// unsupported.
    Zip {
        /// Operation/context.
        context: &'static str,
        /// Human-readable reason.
        reason: String,
    },
    /// The manifest's schema version is newer than this implementation or not
    /// supported by any migration.
    UnsupportedSchemaVersion {
        /// Version found in the input.
        found: u64,
        /// Highest supported schema version.
        supported: u32,
    },
    /// The manifest schema identifier is not the supported identifier.
    UnsupportedSchema {
        /// Schema identifier found in the input.
        found: String,
        /// Expected schema identifier.
        expected: &'static str,
    },
    /// The manifest is structurally present but invalid.
    MalformedManifest {
        /// Human-readable reason.
        reason: String,
    },
    /// A field in a wire record is missing, out of range, or has the wrong
    /// shape.
    InvalidField {
        /// Record/section context.
        context: &'static str,
        /// Field name.
        field: &'static str,
        /// Human-readable reason.
        reason: String,
    },
    /// A package part name is not a valid canonical OPC part name.
    InvalidPartName {
        /// Rejected part name.
        name: String,
        /// Human-readable reason.
        reason: String,
    },
    /// Two package entries use the same part name or differ only by ASCII case.
    DuplicatePackageEntry {
        /// Conflicting part name.
        name: String,
    },
    /// A package entry's `order` does not equal its array position.
    PackageEntryOrderMismatch {
        /// Array position (zero-based).
        index: usize,
        /// Declared `order` value.
        declared: u64,
    },
    /// Two graph nodes share the same node ID.
    DuplicateNodeId {
        /// Duplicated node identifier.
        id: String,
    },
    /// Two graph edges share the same edge ID.
    DuplicateEdgeId {
        /// Duplicated edge identifier.
        id: String,
    },
    /// Two blob records share the same SHA-256 digest.
    DuplicateBlob {
        /// Duplicated blob digest.
        sha256: String,
    },
    /// A referenced blob is absent from the bundle.
    MissingBlob {
        /// Missing blob digest.
        sha256: String,
        /// Entry or manifest field that referenced it.
        referenced_by: String,
    },
    /// A blob exists in the bundle but nothing references it.
    UnreferencedBlob {
        /// Unreferenced blob digest.
        sha256: String,
    },
    /// Blob bytes do not hash to the declared SHA-256 digest.
    BlobHashMismatch {
        /// Declared blob digest.
        expected: String,
        /// Actual digest computed from the bytes.
        actual: String,
    },
    /// Blob byte length does not match the declared size.
    BlobSizeMismatch {
        /// Blob digest.
        sha256: String,
        /// Declared byte length.
        expected: u64,
        /// Actual byte length.
        actual: u64,
    },
    /// A blob descriptor (size, media type, or ordering) disagrees with the
    /// blob record or manifest index.
    BlobMetadataMismatch {
        /// Blob digest.
        sha256: String,
        /// Human-readable reason.
        reason: String,
    },
    /// A SHA-256 hex digest is not 64 lowercase hexadecimal characters.
    InvalidHash {
        /// Field/section context.
        context: &'static str,
        /// Rejected value.
        value: String,
    },
    /// A manifest count does not match the actual number of records.
    CountMismatch {
        /// Section name.
        section: &'static str,
        /// Declared count.
        declared: u64,
        /// Actual count.
        actual: u64,
    },
    /// A manifest content hash does not match the canonical section bytes.
    HashMismatch {
        /// Section name.
        section: &'static str,
        /// Declared hash.
        expected: String,
        /// Computed hash.
        actual: String,
    },
    /// Imported graph records violate `teburu.graph.v1` invariants.
    GraphInvariant {
        /// Deterministic graph invariant violations.
        errors: Vec<GraphInvariantError>,
    },
    /// A graph property value could not be converted to/from canonical JSON.
    InvalidGraphValue {
        /// Property name or context.
        property: String,
        /// Human-readable reason.
        reason: String,
    },
    /// A canonical identifier or address string is invalid.
    InvalidId {
        /// Identifier kind (for example `workbook_id`, `sheet_id`, `node_id`).
        kind: &'static str,
        /// Rejected value.
        value: String,
        /// Human-readable reason.
        reason: String,
    },
    /// A workbook model in the bundle violates core validation invariants.
    InvalidWorkbook {
        /// Human-readable reason.
        reason: String,
    },
    /// Core workbook validation failed.
    Workbook {
        /// Underlying workbook error.
        source: WorkbookError,
    },
    /// Core document construction or edit replay failed.
    Document {
        /// Underlying document error.
        source: DocumentError,
    },
    /// The documented edits/overlays/structure in a bundle are inconsistent
    /// with its canonical workbook model.
    InvalidDocument {
        /// Human-readable reason.
        reason: String,
    },
    /// A floating-point value was `NaN` or infinite.
    NonFiniteNumber {
        /// Field/context that contained the non-finite value.
        context: String,
    },
    /// Workbook emission was requested from a graph-only projection.
    GraphOnlyReadOnly,
    /// A configured resource limit was exceeded.
    LimitExceeded {
        /// Stable limit field name.
        limit: &'static str,
        /// Observed/requested value.
        actual: u64,
        /// Configured maximum.
        maximum: u64,
    },
    /// A limit field was zero or otherwise invalid.
    InvalidLimit {
        /// Offending field name.
        field: &'static str,
    },
    /// A container or directory entry name is unsafe or not recognized.
    InvalidEntryPath {
        /// Rejected entry name.
        entry: String,
    },
    /// A container or directory contains an unexpected entry.
    UnexpectedEntry {
        /// Unexpected entry name.
        entry: String,
    },
    /// A required container or directory entry is missing.
    MissingEntry {
        /// Missing entry name.
        entry: String,
    },
    /// A container contains duplicate entries (including duplicate part paths).
    DuplicateEntry {
        /// Duplicated entry name.
        entry: String,
    },
    /// A container's bytes are corrupt or truncated.
    CorruptContainer {
        /// Human-readable reason.
        reason: String,
    },
    /// The requested operation is not supported for this bundle kind.
    UnsupportedOperation {
        /// Human-readable reason.
        reason: String,
    },
}

impl BundleError {
    pub(crate) fn invalid_field(
        context: &'static str,
        field: &'static str,
        reason: impl Into<String>,
    ) -> Self {
        Self::InvalidField {
            context,
            field,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for BundleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json { context, source } => write!(formatter, "{context}: {source}"),
            Self::Ndjson { context, source } => write!(formatter, "{context}: {source}"),
            Self::Base64 { context, source } => {
                write!(formatter, "invalid base64 in {context}: {source}")
            }
            Self::Io { context, source } => write!(formatter, "I/O error in {context}: {source}"),
            Self::Zip { context, reason } => {
                write!(formatter, "zip container error in {context}: {reason}")
            }
            Self::UnsupportedSchemaVersion { found, supported } => write!(
                formatter,
                "unsupported bundle schema version {found} (highest supported version is {supported})"
            ),
            Self::UnsupportedSchema { found, expected } => {
                write!(
                    formatter,
                    "unsupported bundle schema {found:?}; expected {expected:?}"
                )
            }
            Self::MalformedManifest { reason } => {
                write!(formatter, "malformed bundle manifest: {reason}")
            }
            Self::InvalidField {
                context,
                field,
                reason,
            } => write!(formatter, "{context}: invalid field {field:?}: {reason}"),
            Self::InvalidPartName { name, reason } => {
                write!(formatter, "invalid package part name {name:?}: {reason}")
            }
            Self::DuplicatePackageEntry { name } => {
                write!(formatter, "duplicate package entry {name:?}")
            }
            Self::PackageEntryOrderMismatch { index, declared } => write!(
                formatter,
                "package entry at position {index} declares order {declared}"
            ),
            Self::DuplicateNodeId { id } => write!(formatter, "duplicate node id {id}"),
            Self::DuplicateEdgeId { id } => write!(formatter, "duplicate edge id {id}"),
            Self::DuplicateBlob { sha256 } => write!(formatter, "duplicate blob {sha256}"),
            Self::MissingBlob {
                sha256,
                referenced_by,
            } => write!(
                formatter,
                "missing blob {sha256} referenced by {referenced_by}"
            ),
            Self::UnreferencedBlob { sha256 } => write!(formatter, "unreferenced blob {sha256}"),
            Self::BlobHashMismatch { expected, actual } => {
                write!(
                    formatter,
                    "blob hash mismatch: expected {expected}, got {actual}"
                )
            }
            Self::BlobSizeMismatch {
                sha256,
                expected,
                actual,
            } => write!(
                formatter,
                "blob {sha256} size mismatch: expected {expected} bytes, got {actual}"
            ),
            Self::BlobMetadataMismatch { sha256, reason } => {
                write!(formatter, "blob {sha256} metadata mismatch: {reason}")
            }
            Self::InvalidHash { context, value } => {
                write!(formatter, "{context}: invalid SHA-256 digest {value:?}")
            }
            Self::CountMismatch {
                section,
                declared,
                actual,
            } => write!(
                formatter,
                "{section} count mismatch: manifest declares {declared}, found {actual}"
            ),
            Self::HashMismatch {
                section,
                expected,
                actual,
            } => write!(
                formatter,
                "{section} content hash mismatch: expected {expected}, computed {actual}"
            ),
            Self::GraphInvariant { errors } => {
                write!(formatter, "graph invariant violation: ")?;
                for (index, error) in errors.iter().enumerate() {
                    if index > 0 {
                        formatter.write_str("; ")?;
                    }
                    write!(formatter, "{error}")?;
                }
                Ok(())
            }
            Self::InvalidGraphValue { property, reason } => {
                write!(formatter, "invalid graph value for {property:?}: {reason}")
            }
            Self::InvalidId {
                kind,
                value,
                reason,
            } => {
                write!(formatter, "invalid {kind} {value:?}: {reason}")
            }
            Self::InvalidWorkbook { reason } => {
                write!(formatter, "invalid workbook in bundle: {reason}")
            }
            Self::Workbook { source } => write!(formatter, "{source}"),
            Self::Document { source } => write!(formatter, "{source}"),
            Self::InvalidDocument { reason } => {
                write!(formatter, "invalid document state in bundle: {reason}")
            }
            Self::NonFiniteNumber { context } => {
                write!(formatter, "non-finite number in {context}")
            }
            Self::GraphOnlyReadOnly => formatter
                .write_str("graph-only bundle projection is read-only and cannot emit a workbook"),
            Self::LimitExceeded {
                limit,
                actual,
                maximum,
            } => write!(
                formatter,
                "bundle limit {limit:?} exceeded: {actual} > {maximum}"
            ),
            Self::InvalidLimit { field } => {
                write!(
                    formatter,
                    "bundle limit {field:?} must be greater than zero"
                )
            }
            Self::InvalidEntryPath { entry } => {
                write!(
                    formatter,
                    "invalid container/directory entry path {entry:?}"
                )
            }
            Self::UnexpectedEntry { entry } => {
                write!(formatter, "unexpected container/directory entry {entry:?}")
            }
            Self::MissingEntry { entry } => {
                write!(
                    formatter,
                    "missing required container/directory entry {entry:?}"
                )
            }
            Self::DuplicateEntry { entry } => {
                write!(formatter, "duplicate container/directory entry {entry:?}")
            }
            Self::CorruptContainer { reason } => {
                write!(formatter, "corrupt bundle container: {reason}")
            }
            Self::UnsupportedOperation { reason } => {
                write!(formatter, "unsupported bundle operation: {reason}")
            }
        }
    }
}

impl std::error::Error for BundleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json { source, .. } => Some(source),
            Self::Ndjson { source, .. } => Some(source),
            Self::Base64 { source, .. } => Some(source),
            Self::Io { source, .. } => Some(source),
            Self::Workbook { source } => Some(source),
            Self::Document { source } => Some(source),
            _ => None,
        }
    }
}

impl From<JsonError> for BundleError {
    fn from(source: JsonError) -> Self {
        Self::Json {
            context: "json",
            source,
        }
    }
}

impl From<NdjsonError> for BundleError {
    fn from(source: NdjsonError) -> Self {
        Self::Ndjson {
            context: "ndjson",
            source,
        }
    }
}

impl From<WorkbookError> for BundleError {
    fn from(source: WorkbookError) -> Self {
        Self::Workbook { source }
    }
}

impl From<DocumentError> for BundleError {
    fn from(source: DocumentError) -> Self {
        Self::Document { source }
    }
}
