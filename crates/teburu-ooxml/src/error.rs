//! Typed error values for OOXML/OPC package detection, reading, and emission.

use std::fmt;

/// Result alias for OOXML/OPC operations.
pub type OoxmlResult<T> = Result<T, OoxmlError>;

/// Errors produced while detecting, reading, validating, or emitting OOXML
/// packages.
///
/// Every variant is deterministic and self-describing; no error carries an
/// opaque I/O handle. ZIP/XML library errors are wrapped with the affected part
/// and context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OoxmlError {
    /// The input does not start with a recognized ZIP signature.
    NotZip,
    /// The input starts with the OLE/CFB signature used by legacy `.xls` files
    /// and encrypted/IRM-wrapped Office documents (for example Agile/Standard
    /// encrypted `.xlsx` files).
    ///
    /// These containers are pass-through-only in the compatibility matrix and
    /// are never parsed or edited by this crate.
    OleOrEncryptedContainer,
    /// The ZIP archive is structurally invalid or uses an unsupported archive
    /// feature.
    InvalidArchive {
        /// Human-readable context including the wrapped ZIP error.
        detail: String,
    },
    /// The ZIP archive contains no directory entries or no real parts.
    EmptyArchive,
    /// The input byte length exceeds [`teburu_core::Limits::max_archive_bytes`].
    ArchiveTooLarge {
        /// Actual input size in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// The archive contains more entries than
    /// [`teburu_core::Limits::max_archive_entries`].
    TooManyEntries {
        /// Declared number of ZIP entries.
        count: usize,
        /// Configured limit.
        limit: u32,
    },
    /// A single part exceeds [`teburu_core::Limits::max_entry_bytes`] (declared
    /// or actual decompressed size).
    PartTooLarge {
        /// Affected part name or archive entry name.
        part: String,
        /// Observed or declared size in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// The total uncompressed size of all parts exceeds
    /// [`teburu_core::Limits::max_uncompressed_bytes`].
    TotalUncompressedTooLarge {
        /// Observed or declared total in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// Memory could not be reserved while reading a bounded part payload.
    AllocationFailed {
        /// Affected part name.
        part: String,
        /// Number of additional bytes that could not be reserved.
        size: u64,
    },
    /// The supplied [`teburu_core::Limits`] failed validation (a zero limit).
    InvalidLimits {
        /// Stable name of the offending field.
        field: &'static str,
    },
    /// A ZIP entry has the encryption flag set; encrypted ZIPs are not parsed.
    EncryptedEntry {
        /// Affected entry/part name.
        part: String,
    },
    /// A ZIP entry uses a compression method other than Stored or Deflated.
    UnsupportedCompression {
        /// Affected part name.
        part: String,
        /// Raw ZIP compression method code.
        method: u16,
    },
    /// The recomputed CRC-32 of a part did not match the ZIP metadata.
    CrcMismatch {
        /// Affected part name.
        part: String,
        /// CRC-32 declared by the archive.
        expected: u32,
        /// CRC-32 of the bytes actually read.
        actual: u32,
    },
    /// The actual decompressed size did not match the declared size.
    SizeMismatch {
        /// Affected part name.
        part: String,
        /// Size declared by the archive.
        declared: u64,
        /// Number of decompressed bytes actually read.
        actual: u64,
    },
    /// A ZIP entry name is not a valid OPC part name (absolute, traversal,
    /// backslash, colon, whitespace/control, percent-encoded traversal, etc.).
    InvalidPartName {
        /// Raw or decoded entry name.
        name: String,
        /// Validation reason from [`teburu_core::PartName`] or a ZIP policy check.
        detail: String,
    },
    /// The ZIP central directory contains exact duplicate entry names.
    DuplicateZipEntry,
    /// Two package parts share the same canonical name.
    DuplicatePart {
        /// Duplicated canonical part name.
        name: String,
    },
    /// Two package parts differ only by ASCII case.
    CaseConflict {
        /// Existing part name.
        existing: String,
        /// Incoming conflicting part name.
        incoming: String,
    },
    /// The required `[Content_Types].xml` stream is absent.
    MissingContentTypes,
    /// `_rels/.rels` is absent and the workbook main part could not be
    /// identified from content types.
    MissingRootRelationships,
    /// No workbook main part could be located from relationships or content
    /// types.
    MissingWorkbookPart,
    /// The workbook main part has no resolvable content type.
    MissingWorkbookContentType {
        /// Workbook main part name.
        part: String,
    },
    /// The main part content type is not a supported SpreadsheetML workbook
    /// type (for example a Word or PowerPoint package part).
    UnsupportedWorkbookContentType {
        /// Unsupported content type.
        content_type: String,
    },
    /// The package is an `.xlsb` binary workbook, which is rejected with a
    /// typed error in 1.0.
    BinaryWorkbookUnsupported,
    /// XML parsing failed in a metadata part.
    Xml {
        /// Part containing the malformed XML.
        part: String,
        /// Byte offset reported by the XML parser.
        offset: u64,
        /// Parser error description.
        detail: String,
    },
    /// XML input uses an encoding outside the supported UTF-8/UTF-16 set, or
    /// declares an encoding incompatible with the detected byte encoding.
    UnsupportedXmlEncoding {
        /// Part containing the unsupported encoding.
        part: String,
        /// Specific encoding problem.
        detail: String,
    },
    /// XML nesting exceeded [`teburu_core::Limits::max_xml_depth`].
    XmlDepthExceeded {
        /// Part whose XML exceeded the depth limit.
        part: String,
        /// Configured depth limit.
        limit: u32,
    },
    /// A DTD / `DOCTYPE` declaration was encountered in OPC metadata XML.
    ///
    /// DTDs and external entities are never resolved.
    DtdForbidden {
        /// Part containing the DTD.
        part: String,
    },
    /// Duplicate `Default` content-type entry for an extension.
    DuplicateContentTypeDefault {
        /// Conflicting extension (lowercased).
        extension: String,
    },
    /// Duplicate `Override` content-type entry for a part.
    DuplicateContentTypeOverride {
        /// Conflicting canonical part name.
        part: String,
    },
    /// A content-type element is missing required attributes or has an invalid
    /// part name/content type.
    InvalidContentTypeEntry {
        /// Content-types stream name.
        part: String,
        /// Specific validation failure.
        detail: String,
    },
    /// A content-type override names a part that does not exist in the
    /// package.
    ContentTypeOverrideMissingPart {
        /// Missing part name.
        part: String,
    },
    /// A relationships stream is structurally invalid.
    InvalidRelationships {
        /// Relationships part name.
        part: String,
        /// Specific validation failure.
        detail: String,
    },
    /// Two relationships in the same stream share an `Id`.
    DuplicateRelationshipId {
        /// Relationships part name.
        part: String,
        /// Duplicated relationship id.
        id: String,
    },
    /// A relationship entry is malformed (missing/empty attributes, unknown
    /// target mode, etc.).
    InvalidRelationship {
        /// Relationships part name.
        part: String,
        /// Relationship id, if known.
        id: String,
        /// Specific validation failure.
        detail: String,
    },
    /// A relationship target could not be resolved safely inside the package.
    InvalidRelationshipTarget {
        /// Relationships part name.
        part: String,
        /// Relationship id.
        id: String,
        /// Raw target attribute.
        target: String,
        /// Specific validation failure.
        detail: String,
    },
    /// An internal relationship points to a part that is not in the package.
    MissingRelationshipTarget {
        /// Relationships part name.
        part: String,
        /// Relationship id.
        id: String,
        /// Resolved missing part name.
        target: String,
    },
    /// More than one package-level `officeDocument` relationship exists.
    AmbiguousWorkbookRelationship {
        /// Number of matching relationships found.
        count: usize,
    },
    /// Package state is empty or otherwise invalid for emission.
    EmptyPackage,
    /// A requested part does not exist.
    PartNotFound {
        /// Missing part name.
        name: String,
    },
    /// ZIP entry metadata cannot be represented by the writer.
    InvalidEntryMetadata {
        /// Affected part name.
        part: String,
        /// Specific metadata problem.
        detail: String,
    },
    /// The workbook main part is semantically invalid or references a missing
    /// relationship/part.
    InvalidWorkbook {
        /// Workbook main part name.
        part: String,
        /// Specific semantic failure.
        detail: String,
    },
    /// A worksheet part contains malformed cell data, formulas, values, or
    /// unsupported cell types.
    InvalidWorksheet {
        /// Worksheet part name.
        part: String,
        /// Specific semantic failure.
        detail: String,
    },
    /// The shared-strings part is structurally or semantically invalid.
    InvalidSharedStrings {
        /// Shared-strings part name.
        part: String,
        /// Specific semantic failure.
        detail: String,
    },
    /// A table part is malformed or missing required attributes/elements.
    InvalidTable {
        /// Table part name.
        part: String,
        /// Specific semantic failure.
        detail: String,
    },
    /// An external-link part is malformed or references an unknown
    /// relationship.
    InvalidExternalLink {
        /// External-link part name.
        part: String,
        /// Specific semantic failure.
        detail: String,
    },
    /// A cell referenced a shared-string index outside the shared-strings table.
    SharedStringOutOfRange {
        /// Worksheet part containing the referencing cell.
        part: String,
        /// Requested zero-based shared-string index.
        index: u64,
        /// Number of shared strings available.
        count: usize,
    },
    /// Importing the workbook would exceed [`teburu_core::Limits::max_cells`].
    CellLimitExceeded {
        /// Configured cell limit.
        limit: u64,
    },
    /// Core semantic workbook validation rejected the imported workbook.
    Workbook {
        /// Underlying core validation error.
        error: teburu_core::WorkbookError,
    },
    /// Core document construction/validation rejected the imported workbook.
    Document {
        /// Underlying core document error.
        error: teburu_core::DocumentError,
    },
    /// A committed or requested edit cannot be applied losslessly (complex
    /// formula ownership, unprovable layout, blocked fidelity, unsupported
    /// structural change, or unsafe cached-result write).
    UnsupportedEdit {
        /// Human-readable explanation of the fail-closed decision.
        detail: String,
    },
    /// A cell value, formula, or text string cannot be encoded as valid
    /// SpreadsheetML XML (non-finite number, illegal XML character, empty
    /// formula, or unsupported cached-value encoding).
    InvalidCellValue {
        /// Specific encoding failure.
        detail: String,
    },
    /// Formula text failed validation, length/feature limits, or canonical
    /// parsing with the shared `teburu-formula` front end.
    InvalidFormula {
        /// Stable formula error code (for example `formula.too_long` or a
        /// parser/translation error code).
        code: &'static str,
        /// Human-readable detail.
        detail: String,
    },
    /// Shared-formula member expansion failed closed (missing master/range,
    /// conflict, or untranslatable reference).
    SharedFormulaConflict {
        /// Human-readable explanation.
        detail: String,
    },
    /// The raw `vbaProject.bin` part is read-only and cannot be replaced or
    /// removed through package/OOXML mutation helpers.
    VbaProjectReadOnly {
        /// Attempted operation context.
        detail: String,
    },
    /// The emitted archive would exceed the configured export size limit.
    ExportTooLarge {
        /// Emitted size in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// Writing the ZIP archive failed.
    WriteFailed {
        /// Context including the wrapped ZIP error.
        detail: String,
    },
    /// A bounded validation or XML token-diff operation exceeded its
    /// configured work budget and was rejected fail-closed.
    DiffLimitExceeded {
        /// Human-readable explanation of the exceeded budget.
        detail: String,
    },
}

impl fmt::Display for OoxmlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotZip => formatter.write_str("input is not a ZIP/OOXML archive"),
            Self::OleOrEncryptedContainer => formatter.write_str(
                "input is an OLE/CFB container (legacy .xls or encrypted Office document)",
            ),
            Self::InvalidArchive { detail } => write!(formatter, "invalid ZIP archive: {detail}"),
            Self::EmptyArchive => formatter.write_str("ZIP archive is empty"),
            Self::ArchiveTooLarge { size, limit } => {
                write!(formatter, "archive size {size} exceeds limit {limit}")
            }
            Self::TooManyEntries { count, limit } => {
                write!(
                    formatter,
                    "archive entry count {count} exceeds limit {limit}"
                )
            }
            Self::PartTooLarge { part, size, limit } => {
                write!(formatter, "part '{part}' size {size} exceeds limit {limit}")
            }
            Self::TotalUncompressedTooLarge { size, limit } => {
                write!(
                    formatter,
                    "total uncompressed size {size} exceeds limit {limit}"
                )
            }
            Self::AllocationFailed { part, size } => {
                write!(
                    formatter,
                    "could not allocate {size} bytes for part '{part}'"
                )
            }
            Self::InvalidLimits { field } => {
                write!(formatter, "limit '{field}' must be greater than zero")
            }
            Self::EncryptedEntry { part } => {
                write!(
                    formatter,
                    "ZIP entry '{part}' is encrypted and cannot be read"
                )
            }
            Self::UnsupportedCompression { part, method } => {
                write!(
                    formatter,
                    "part '{part}' uses unsupported ZIP compression method {method}"
                )
            }
            Self::CrcMismatch {
                part,
                expected,
                actual,
            } => write!(
                formatter,
                "CRC-32 mismatch for part '{part}': expected {expected:#010x}, got {actual:#010x}"
            ),
            Self::SizeMismatch {
                part,
                declared,
                actual,
            } => write!(
                formatter,
                "size mismatch for part '{part}': declared {declared} bytes, read {actual}"
            ),
            Self::InvalidPartName { name, detail } => {
                write!(formatter, "invalid package part name {name:?}: {detail}")
            }
            Self::DuplicateZipEntry => {
                formatter.write_str("ZIP archive contains duplicate entry names")
            }
            Self::DuplicatePart { name } => write!(formatter, "duplicate package part '{name}'"),
            Self::CaseConflict { existing, incoming } => write!(
                formatter,
                "package part '{incoming}' conflicts by case with '{existing}'"
            ),
            Self::MissingContentTypes => {
                formatter.write_str("package is missing [Content_Types].xml")
            }
            Self::MissingRootRelationships => formatter.write_str("package is missing _rels/.rels"),
            Self::MissingWorkbookPart => {
                formatter.write_str("package has no resolvable workbook main part")
            }
            Self::MissingWorkbookContentType { part } => {
                write!(formatter, "workbook part '{part}' has no content type")
            }
            Self::UnsupportedWorkbookContentType { content_type } => write!(
                formatter,
                "unsupported workbook content type '{content_type}'"
            ),
            Self::BinaryWorkbookUnsupported => {
                formatter.write_str("binary .xlsb workbooks are not supported in 1.0")
            }
            Self::Xml {
                part,
                offset,
                detail,
            } => write!(
                formatter,
                "malformed XML in part '{part}' at byte {offset}: {detail}"
            ),
            Self::UnsupportedXmlEncoding { part, detail } => {
                write!(
                    formatter,
                    "unsupported XML encoding in part '{part}': {detail}"
                )
            }
            Self::XmlDepthExceeded { part, limit } => write!(
                formatter,
                "XML nesting in part '{part}' exceeds limit {limit}"
            ),
            Self::DtdForbidden { part } => {
                write!(formatter, "DTD declarations are forbidden in part '{part}'")
            }
            Self::DuplicateContentTypeDefault { extension } => write!(
                formatter,
                "duplicate default content type for extension '{extension}'"
            ),
            Self::DuplicateContentTypeOverride { part } => {
                write!(
                    formatter,
                    "duplicate content type override for part '{part}'"
                )
            }
            Self::InvalidContentTypeEntry { part, detail } => {
                write!(
                    formatter,
                    "invalid content-type entry in '{part}': {detail}"
                )
            }
            Self::ContentTypeOverrideMissingPart { part } => {
                write!(
                    formatter,
                    "content-type override references missing part '{part}'"
                )
            }
            Self::InvalidRelationships { part, detail } => {
                write!(formatter, "invalid relationships stream '{part}': {detail}")
            }
            Self::DuplicateRelationshipId { part, id } => {
                write!(formatter, "duplicate relationship id '{id}' in '{part}'")
            }
            Self::InvalidRelationship { part, id, detail } => {
                write!(
                    formatter,
                    "invalid relationship '{id}' in '{part}': {detail}"
                )
            }
            Self::InvalidRelationshipTarget {
                part,
                id,
                target,
                detail,
            } => write!(
                formatter,
                "invalid target {target:?} for relationship '{id}' in '{part}': {detail}"
            ),
            Self::MissingRelationshipTarget { part, id, target } => write!(
                formatter,
                "relationship '{id}' in '{part}' targets missing part '{target}'"
            ),
            Self::AmbiguousWorkbookRelationship { count } => write!(
                formatter,
                "package has {count} officeDocument relationships"
            ),
            Self::EmptyPackage => formatter.write_str("package has no parts"),
            Self::PartNotFound { name } => write!(formatter, "package part '{name}' not found"),
            Self::InvalidEntryMetadata { part, detail } => {
                write!(
                    formatter,
                    "invalid ZIP metadata for part '{part}': {detail}"
                )
            }
            Self::InvalidWorkbook { part, detail } => {
                write!(formatter, "invalid workbook part '{part}': {detail}")
            }
            Self::InvalidWorksheet { part, detail } => {
                write!(formatter, "invalid worksheet part '{part}': {detail}")
            }
            Self::InvalidSharedStrings { part, detail } => {
                write!(formatter, "invalid shared-strings part '{part}': {detail}")
            }
            Self::InvalidTable { part, detail } => {
                write!(formatter, "invalid table part '{part}': {detail}")
            }
            Self::InvalidExternalLink { part, detail } => {
                write!(formatter, "invalid external-link part '{part}': {detail}")
            }
            Self::SharedStringOutOfRange { part, index, count } => write!(
                formatter,
                "shared-string index {index} in '{part}' is out of range ({count} entries)"
            ),
            Self::CellLimitExceeded { limit } => {
                write!(formatter, "workbook cell count exceeds limit {limit}")
            }
            Self::Workbook { error } => write!(formatter, "invalid workbook model: {error}"),
            Self::Document { error } => write!(formatter, "invalid workbook document: {error}"),
            Self::UnsupportedEdit { detail } => write!(formatter, "unsupported edit: {detail}"),
            Self::InvalidCellValue { detail } => {
                write!(formatter, "invalid cell value: {detail}")
            }
            Self::InvalidFormula { code, detail } => {
                write!(formatter, "invalid formula [{code}]: {detail}")
            }
            Self::SharedFormulaConflict { detail } => {
                write!(formatter, "shared-formula conflict: {detail}")
            }
            Self::VbaProjectReadOnly { detail } => {
                write!(formatter, "vbaProject.bin is read-only: {detail}")
            }
            Self::ExportTooLarge { size, limit } => {
                write!(
                    formatter,
                    "emitted archive size {size} exceeds limit {limit}"
                )
            }
            Self::WriteFailed { detail } => {
                write!(formatter, "failed to write ZIP archive: {detail}")
            }
            Self::DiffLimitExceeded { detail } => {
                write!(
                    formatter,
                    "bounded diff/validation limit exceeded: {detail}"
                )
            }
        }
    }
}

impl std::error::Error for OoxmlError {}

impl From<teburu_core::WorkbookError> for OoxmlError {
    fn from(error: teburu_core::WorkbookError) -> Self {
        Self::Workbook { error }
    }
}

impl From<teburu_core::DocumentError> for OoxmlError {
    fn from(error: teburu_core::DocumentError) -> Self {
        Self::Document { error }
    }
}

impl From<teburu_core::PackageError> for OoxmlError {
    fn from(error: teburu_core::PackageError) -> Self {
        match error {
            teburu_core::PackageError::DuplicatePart { name } => Self::DuplicatePart {
                name: name.to_string(),
            },
            teburu_core::PackageError::CaseConflict { existing, incoming } => Self::CaseConflict {
                existing: existing.to_string(),
                incoming: incoming.to_string(),
            },
            teburu_core::PackageError::PartNotFound { name } => Self::PartNotFound {
                name: name.to_string(),
            },
        }
    }
}
