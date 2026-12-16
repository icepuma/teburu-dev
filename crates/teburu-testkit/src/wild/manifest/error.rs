//! Errors for manifest loading and fixture verification.

use super::{JsonError, PathBuf, fmt, io};

/// Typed error returned when loading, parsing, validating, or verifying a wild corpus.
#[derive(Debug)]
pub enum WildCorpusError {
    /// A manifest or fixture file could not be read.
    Io {
        /// Path involved in the failed operation.
        path: PathBuf,
        /// Underlying I/O error.
        source: io::Error,
    },
    /// The manifest was not valid JSON within parser limits.
    Json {
        /// Logical path of the JSON document being parsed.
        path: PathBuf,
        /// Underlying strict JSON parser error.
        source: JsonError,
    },
    /// The manifest schema identifier was not [`super::WILD_MANIFEST_SCHEMA`].
    Schema {
        /// Expected schema identifier.
        expected: &'static str,
        /// Actual value found in the manifest.
        actual: String,
    },
    /// A required field was absent.
    MissingField {
        /// Context such as `files.ds1-001` or `sources.example`.
        context: String,
        /// Missing field name.
        field: String,
    },
    /// A field was present but had an invalid type or value.
    InvalidField {
        /// Context such as `files.ds1-001` or `summary`.
        context: String,
        /// Invalid field name.
        field: String,
        /// Human-readable reason.
        message: String,
    },
    /// Two manifest entries used the same fixture ID.
    DuplicateId {
        /// Duplicated identifier.
        id: String,
    },
    /// Two manifest entries used the same local path.
    DuplicatePath {
        /// Identifier of the duplicate entry.
        id: String,
        /// Duplicated local path.
        local_path: String,
    },
    /// A manifest local path was absolute, traversing, or otherwise unsafe.
    UnsafePath {
        /// Identifier of the offending entry.
        id: String,
        /// Rejected path or token.
        local_path: String,
        /// Reason the path was rejected.
        reason: String,
    },
    /// A file referenced a source key that is not in `sources`.
    UnknownSource {
        /// Identifier of the offending file entry.
        id: String,
        /// Unknown source key.
        source: String,
    },
    /// A category token was not one of the strict known categories.
    UnknownCategory {
        /// Context where the category appeared.
        context: String,
        /// Rejected category token.
        category: String,
    },
    /// A manifest file entry had no corresponding file on disk.
    MissingFile {
        /// Fixture identifier.
        id: String,
        /// Manifest-relative path.
        local_path: String,
    },
    /// An on-disk fixture's byte length did not match the manifest.
    SizeMismatch {
        /// Fixture identifier.
        id: String,
        /// Manifest-relative path.
        local_path: String,
        /// Byte length recorded in the manifest.
        expected: u64,
        /// Actual on-disk byte length.
        actual: u64,
    },
    /// An on-disk fixture's SHA-256 did not match the manifest.
    DigestMismatch {
        /// Fixture identifier.
        id: String,
        /// Manifest-relative path.
        local_path: String,
        /// Digest recorded in the manifest.
        expected: String,
        /// Actual on-disk digest.
        actual: String,
    },
    /// A referenced license file was missing under `LICENSES/`.
    MissingLicenseFile {
        /// Source key that referenced the license file.
        source: String,
        /// License file name recorded in the manifest.
        file: String,
    },
    /// A file existed in the corpus root but was not listed in the manifest.
    StrayFile {
        /// Corpus-relative path of the stray file.
        path: String,
    },
    /// A summary count or size did not match the file entries.
    SummaryMismatch {
        /// Summary field name.
        field: &'static str,
        /// Value computed from the file entries.
        expected: String,
        /// Value recorded in the manifest.
        actual: String,
    },
}

impl fmt::Display for WildCorpusError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "I/O error for {}: {source}", path.display())
            }
            Self::Json { path, source } => {
                write!(formatter, "invalid JSON in {}: {source}", path.display())
            }
            Self::Schema { expected, actual } => write!(
                formatter,
                "unsupported manifest schema {actual:?}; expected {expected:?}"
            ),
            Self::MissingField { context, field } => {
                write!(formatter, "{context}: missing required field {field:?}")
            }
            Self::InvalidField {
                context,
                field,
                message,
            } => write!(formatter, "{context}: invalid field {field:?}: {message}"),
            Self::DuplicateId { id } => write!(formatter, "duplicate fixture id {id:?}"),
            Self::DuplicatePath { id, local_path } => {
                write!(formatter, "{id}: duplicate local_path {local_path:?}")
            }
            Self::UnsafePath {
                id,
                local_path,
                reason,
            } => write!(
                formatter,
                "{id}: unsafe local_path {local_path:?}: {reason}"
            ),
            Self::UnknownSource { id, source } => {
                write!(formatter, "{id}: unknown source {source:?}")
            }
            Self::UnknownCategory { context, category } => {
                write!(formatter, "{context}: unknown category {category:?}")
            }
            Self::MissingFile { id, local_path } => {
                write!(formatter, "{id}: missing fixture file {local_path:?}")
            }
            Self::SizeMismatch {
                id,
                local_path,
                expected,
                actual,
            } => write!(
                formatter,
                "{id}: {local_path}: size mismatch (manifest {expected} bytes, on disk {actual} bytes)"
            ),
            Self::DigestMismatch {
                id,
                local_path,
                expected,
                actual,
            } => write!(
                formatter,
                "{id}: {local_path}: SHA-256 mismatch (manifest {expected}, on disk {actual})"
            ),
            Self::MissingLicenseFile { source, file } => write!(
                formatter,
                "source {source:?}: missing license file LICENSES/{file}"
            ),
            Self::StrayFile { path } => {
                write!(formatter, "stray file not listed in manifest: {path}")
            }
            Self::SummaryMismatch {
                field,
                expected,
                actual,
            } => write!(
                formatter,
                "summary.{field} mismatch (computed {expected}, manifest {actual})"
            ),
        }
    }
}

impl std::error::Error for WildCorpusError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json { source, .. } => Some(source),
            _ => None,
        }
    }
}
