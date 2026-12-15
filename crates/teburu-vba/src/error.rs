//! Typed error values for MS-OVBA project parsing and decompression.

use std::fmt;

use crate::compression::CompressionError;

/// Result alias for VBA project container, metadata, and module operations.
pub type VbaResult<T> = Result<T, VbaError>;

/// Error type returned by VBA project parsing and extraction APIs.
///
/// The alias [`VbaProjectError`] is provided for callers that prefer a
/// project-scoped name; both names refer to the same enum.
pub type VbaProjectError = VbaError;

/// Errors produced while opening or parsing a read-only `vbaProject.bin`.
///
/// All failures on untrusted input are surfaced through this typed error; no
/// parser path panics or mutates the input bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VbaError {
    /// A configured [`teburu_core::Limits`] field was zero.
    InvalidLimits {
        /// Stable name of the offending limit field.
        field: &'static str,
    },
    /// The project container exceeds the configured archive byte limit.
    ProjectTooLarge {
        /// Observed container size in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// The compound file contains more directory entries than allowed.
    TooManyEntries {
        /// Observed number of entries.
        count: usize,
        /// Configured entry limit.
        limit: u32,
    },
    /// The input does not begin with the CFB/OLE magic signature.
    NotCfb,
    /// The compound file is structurally invalid or violates a CFB invariant.
    InvalidCfb {
        /// Human-readable context from the CFB reader or pre-validator.
        detail: String,
    },
    /// A stream's declared or actual size exceeds the per-entry byte limit.
    StreamTooLarge {
        /// Normalized stream path inside the project container.
        name: String,
        /// Stream size in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// The combined size of extracted or decompressed data exceeds the limit.
    TotalSizeExceeded {
        /// Observed total size in bytes.
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// A stream could not be read or its declared size did not match its data.
    StreamRead {
        /// Normalized stream path inside the project container.
        name: String,
        /// Human-readable failure detail.
        detail: String,
    },
    /// Memory for a bounded stream payload could not be reserved.
    AllocationFailed {
        /// Stream being read.
        name: String,
        /// Number of bytes requested.
        size: u64,
    },
    /// A required stream is missing from the project container.
    MissingStream {
        /// Required normalized stream path.
        name: String,
    },
    /// The `PROJECT` stream is missing.
    MissingProjectStream,
    /// The `VBA/dir` stream is missing.
    MissingDirStream,
    /// MS-OVBA compressed-container decompression failed.
    Compression {
        /// Stream whose compressed payload was being decoded.
        stream: String,
        /// Underlying decompression error.
        source: CompressionError,
    },
    /// The project's code page is not supported by the decoding layer.
    UnsupportedCodepage {
        /// Windows code page identifier from `PROJECTCODEPAGE`.
        codepage: u16,
    },
    /// The decompressed `VBA/dir` record stream is malformed or truncated.
    DirParse {
        /// Byte offset in the decompressed directory stream.
        offset: usize,
        /// Human-readable failure detail.
        detail: String,
    },
    /// The `PROJECT` or `PROJECTwm` text stream is malformed.
    ProjectParse {
        /// Stream name (`PROJECT` or `PROJECTwm`).
        stream: String,
        /// Human-readable failure detail.
        detail: String,
    },
    /// A module stream referenced by `VBA/dir` is absent from the container.
    ModuleStreamNotFound {
        /// Module name from the directory record.
        module: String,
        /// Expected stream name (relative to the `VBA` storage).
        stream: String,
    },
    /// `MODULEOFFSET` points past the end of the module stream.
    ModuleOffsetOutOfRange {
        /// Module name from the directory record.
        module: String,
        /// Declared source text offset.
        offset: u32,
        /// Compressed module stream length in bytes.
        len: usize,
    },
    /// Execution was requested for a protected or hidden project without a
    /// successful password verification.
    ProtectedProject {
        /// Human-readable description of the protection state.
        detail: String,
    },
}

impl fmt::Display for VbaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLimits { field } => {
                write!(formatter, "limit '{field}' must be greater than zero")
            }
            Self::ProjectTooLarge { size, limit } => {
                write!(formatter, "project size {size} exceeds limit {limit}")
            }
            Self::TooManyEntries { count, limit } => {
                write!(
                    formatter,
                    "project directory has {count} entries, exceeding limit {limit}"
                )
            }
            Self::NotCfb => formatter.write_str("input is not a CFB/OLE compound file"),
            Self::InvalidCfb { detail } => write!(formatter, "invalid CFB container: {detail}"),
            Self::StreamTooLarge { name, size, limit } => {
                write!(
                    formatter,
                    "stream '{name}' size {size} exceeds limit {limit}"
                )
            }
            Self::TotalSizeExceeded { size, limit } => {
                write!(
                    formatter,
                    "total decoded data size {size} exceeds limit {limit}"
                )
            }
            Self::StreamRead { name, detail } => {
                write!(formatter, "failed to read stream '{name}': {detail}")
            }
            Self::AllocationFailed { name, size } => {
                write!(
                    formatter,
                    "could not reserve {size} bytes for stream '{name}'"
                )
            }
            Self::MissingStream { name } => {
                write!(formatter, "required stream '{name}' is missing")
            }
            Self::MissingProjectStream => formatter.write_str("missing PROJECT stream"),
            Self::MissingDirStream => formatter.write_str("missing VBA/dir stream"),
            Self::Compression { stream, source } => {
                write!(
                    formatter,
                    "failed to decompress stream '{stream}': {source}"
                )
            }
            Self::UnsupportedCodepage { codepage } => {
                write!(formatter, "unsupported project code page {codepage}")
            }
            Self::DirParse { offset, detail } => {
                write!(
                    formatter,
                    "malformed VBA/dir stream at offset {offset}: {detail}"
                )
            }
            Self::ProjectParse { stream, detail } => {
                write!(formatter, "malformed {stream} stream: {detail}")
            }
            Self::ModuleStreamNotFound { module, stream } => write!(
                formatter,
                "module '{module}' references missing stream 'VBA/{stream}'"
            ),
            Self::ModuleOffsetOutOfRange {
                module,
                offset,
                len,
            } => write!(
                formatter,
                "module '{module}' source offset {offset} is outside stream length {len}"
            ),
            Self::ProtectedProject { detail } => {
                write!(formatter, "VBA project is protected: {detail}")
            }
        }
    }
}

impl std::error::Error for VbaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Compression { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<teburu_core::LimitError> for VbaError {
    fn from(error: teburu_core::LimitError) -> Self {
        match error {
            teburu_core::LimitError::Zero { field } => Self::InvalidLimits { field },
        }
    }
}
