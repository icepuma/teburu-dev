//! Hardened read-only CFB/OLE container reader for `vbaProject.bin`.
//!
//! The container is opened through the `cfb` plumbing crate with strict
//! validation, bounded stream extraction, and pre-validation of the CFB header.
//! No write API is exposed and the original bytes are never modified.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Component;

use teburu_core::Limits;

use crate::error::{VbaError, VbaResult};

/// Standard stream containing project properties.
pub const PROJECT_STREAM: &str = "PROJECT";
/// Standard stream containing MBCS/UTF-16 module name mappings.
pub const PROJECT_WM_STREAM: &str = "PROJECTwm";
/// Standard storage containing the directory and module streams.
pub const VBA_STORAGE: &str = "VBA";
/// Standard stream containing version-independent project records.
pub const DIR_STREAM: &str = "VBA/dir";
/// CFB/OLE compound file magic signature.
pub const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

const CFB_HEADER_LEN: usize = 512;
const CFB_MIN_SECTOR_SHIFT: u16 = 9;
const CFB_MAX_SECTOR_SHIFT: u16 = 12;
const CFB_MINI_SECTOR_SHIFT: u16 = 6;
const CFB_BYTE_ORDER_MARK: u16 = 0xFFFE;
const CFB_MINI_STREAM_CUTOFF: u32 = 4096;
const CFB_BUFFER_LIMIT: usize = 64 * 1024;

/// Read-only metadata for a single stream in the compound file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    /// Normalized path using `/` separators and no leading slash (for example
    /// `PROJECT` or `VBA/Module1`).
    pub name: String,
    /// Declared stream size in bytes.
    pub size: u64,
}

/// Read-only, bounded view of all streams in a `vbaProject.bin` container.
///
/// Stream payloads are copied out once during [`VbaContainer::open`] within
/// configured limits, so all later accesses are immutable slices and cannot
/// touch the underlying file or mutate project bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaContainer {
    streams: BTreeMap<String, Vec<u8>>,
    stream_info: Vec<StreamInfo>,
    storages: BTreeSet<String>,
    total_stream_bytes: u64,
}

impl VbaContainer {
    /// Opens a compound file from memory with default [`Limits`].
    ///
    /// # Errors
    ///
    /// Returns [`VbaError`] if the container is not a CFB file, violates a CFB
    /// invariant, or exceeds configured size/count limits.
    pub fn open_default(bytes: &[u8]) -> VbaResult<Self> {
        Self::open(bytes, &Limits::default())
    }

    /// Opens a compound file from memory with explicit resource limits.
    ///
    /// The CFB header is pre-validated, then `cfb` opens the container with
    /// structural validation while tolerating benign metadata quirks found in
    /// real-world writers (for example storage entries carrying an
    /// `END_OF_CHAIN` start sector). Directory entries are enumerated without
    /// filesystem extraction, and each stream is read with bounds checked
    /// against [`Limits::max_entry_bytes`] and
    /// [`Limits::max_uncompressed_bytes`].
    ///
    /// # Errors
    ///
    /// Returns [`VbaError`] for invalid limits, oversized input or streams,
    /// malformed CFB structures, duplicate entries, or short reads.
    pub fn open(bytes: &[u8], limits: &Limits) -> VbaResult<Self> {
        limits.validate()?;
        validate_cfb_header(bytes)?;
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > limits.max_archive_bytes {
            return Err(VbaError::ProjectTooLarge {
                size,
                limit: limits.max_archive_bytes,
            });
        }
        let result = catch_unwind(AssertUnwindSafe(|| open_inner(bytes, limits)));
        match result {
            Ok(inner) => inner,
            Err(_) => Err(VbaError::InvalidCfb {
                detail: "CFB parser aborted while reading malformed container".to_string(),
            }),
        }
    }

    /// Returns metadata for all streams sorted by normalized name.
    #[must_use]
    pub fn streams(&self) -> &[StreamInfo] {
        &self.stream_info
    }

    /// Returns normalized names of non-root storages in sorted order.
    pub fn storages(&self) -> impl Iterator<Item = &str> {
        self.storages.iter().map(String::as_str)
    }

    /// Returns whether a storage with this normalized path exists.
    #[must_use]
    pub fn has_storage(&self, path: &str) -> bool {
        self.storages.contains(path)
    }

    /// Returns the payload for a stream by exact name, or a unique
    /// ASCII-case-insensitive match if no exact match exists.
    #[must_use]
    pub fn stream(&self, name: &str) -> Option<&[u8]> {
        if let Some(bytes) = self.streams.get(name) {
            return Some(bytes);
        }
        let mut matches = self
            .streams
            .iter()
            .filter(|(candidate, _)| candidate.eq_ignore_ascii_case(name));
        let (_, bytes) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(bytes)
    }

    /// Returns whether a stream with this name exists.
    #[must_use]
    pub fn has_stream(&self, name: &str) -> bool {
        self.stream(name).is_some()
    }

    /// Total number of bytes read from all streams into this view.
    #[must_use]
    pub const fn total_stream_bytes(&self) -> u64 {
        self.total_stream_bytes
    }
}

fn validate_cfb_header(bytes: &[u8]) -> VbaResult<()> {
    if bytes.len() < CFB_HEADER_LEN {
        if bytes.len() >= CFB_MAGIC.len() && bytes[..CFB_MAGIC.len()] != CFB_MAGIC {
            return Err(VbaError::NotCfb);
        }
        return Err(VbaError::InvalidCfb {
            detail: format!(
                "header is {} bytes, shorter than {CFB_HEADER_LEN}",
                bytes.len()
            ),
        });
    }
    if bytes[..CFB_MAGIC.len()] != CFB_MAGIC {
        return Err(VbaError::NotCfb);
    }
    let version = u16::from_le_bytes([bytes[26], bytes[27]]);
    let sector_shift = u16::from_le_bytes([bytes[30], bytes[31]]);
    let mini_sector_shift = u16::from_le_bytes([bytes[32], bytes[33]]);
    let byte_order = u16::from_le_bytes([bytes[28], bytes[29]]);
    let mini_cutoff = u32::from_le_bytes([bytes[56], bytes[57], bytes[58], bytes[59]]);
    let expected_shift = match version {
        3 => CFB_MIN_SECTOR_SHIFT,
        4 => CFB_MAX_SECTOR_SHIFT,
        other => {
            return Err(VbaError::InvalidCfb {
                detail: format!("unsupported CFB major version {other}"),
            });
        }
    };
    if byte_order != CFB_BYTE_ORDER_MARK {
        return Err(VbaError::InvalidCfb {
            detail: format!("invalid CFB byte-order mark 0x{byte_order:04X}"),
        });
    }
    if sector_shift != expected_shift {
        return Err(VbaError::InvalidCfb {
            detail: format!("sector shift {sector_shift} does not match CFB version {version}"),
        });
    }
    if mini_sector_shift != CFB_MINI_SECTOR_SHIFT {
        return Err(VbaError::InvalidCfb {
            detail: format!("invalid mini-sector shift {mini_sector_shift}"),
        });
    }
    if mini_cutoff != CFB_MINI_STREAM_CUTOFF {
        return Err(VbaError::InvalidCfb {
            detail: format!("invalid mini-stream cutoff {mini_cutoff}"),
        });
    }
    Ok(())
}

fn open_inner(bytes: &[u8], limits: &Limits) -> VbaResult<VbaContainer> {
    let options = cfb::OpenOptions::new().max_buffer_size(CFB_BUFFER_LIMIT);
    let mut compound =
        options
            .open_with(Cursor::new(bytes))
            .map_err(|error| VbaError::InvalidCfb {
                detail: error.to_string(),
            })?;

    let mut entries: Vec<(String, Option<u64>)> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut entry_count = 0usize;
    for entry in compound.walk() {
        entry_count += 1;
        if entry_count > limits.max_archive_entries as usize {
            return Err(VbaError::TooManyEntries {
                count: entry_count,
                limit: limits.max_archive_entries,
            });
        }
        if entry.is_root() {
            continue;
        }
        let path = normalize_path(entry.path())?;
        if !seen.insert(path.clone()) {
            return Err(VbaError::InvalidCfb {
                detail: format!("duplicate compound-file entry '{path}'"),
            });
        }
        if entry.is_stream() {
            entries.push((path, Some(entry.len())));
        } else if entry.is_storage() {
            entries.push((path, None));
        }
    }

    let mut storages = BTreeSet::new();
    let mut stream_entries = Vec::new();
    for (path, size) in entries {
        match size {
            Some(size) => stream_entries.push((path, size)),
            None => {
                storages.insert(path);
            }
        }
    }
    stream_entries.sort_by(|left, right| left.0.cmp(&right.0));

    let mut total_declared = 0u64;
    for (name, size) in &stream_entries {
        if *size > limits.max_entry_bytes {
            return Err(VbaError::StreamTooLarge {
                name: name.clone(),
                size: *size,
                limit: limits.max_entry_bytes,
            });
        }
        total_declared = total_declared
            .checked_add(*size)
            .ok_or(VbaError::TotalSizeExceeded {
                size: u64::MAX,
                limit: limits.max_uncompressed_bytes,
            })?;
        if total_declared > limits.max_uncompressed_bytes {
            return Err(VbaError::TotalSizeExceeded {
                size: total_declared,
                limit: limits.max_uncompressed_bytes,
            });
        }
    }

    let mut streams = BTreeMap::new();
    let mut stream_info = Vec::with_capacity(stream_entries.len());
    let mut total_read = 0u64;
    for (name, size) in stream_entries {
        let expected = usize::try_from(size).map_err(|_| VbaError::StreamTooLarge {
            name: name.clone(),
            size,
            limit: u64::try_from(usize::MAX).unwrap_or(u64::MAX),
        })?;
        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(expected)
            .map_err(|_| VbaError::AllocationFailed {
                name: name.clone(),
                size,
            })?;
        let path = format!("/{name}");
        let mut stream = compound
            .open_stream(&path)
            .map_err(|error| VbaError::StreamRead {
                name: name.clone(),
                detail: error.to_string(),
            })?;
        stream
            .read_to_end(&mut buffer)
            .map_err(|error| VbaError::StreamRead {
                name: name.clone(),
                detail: error.to_string(),
            })?;
        if buffer.len() != expected {
            return Err(VbaError::StreamRead {
                name: name.clone(),
                detail: format!(
                    "declared size {size} does not match {} bytes read",
                    buffer.len()
                ),
            });
        }
        total_read = total_read
            .checked_add(size)
            .ok_or(VbaError::TotalSizeExceeded {
                size: u64::MAX,
                limit: limits.max_uncompressed_bytes,
            })?;
        if total_read > limits.max_uncompressed_bytes {
            return Err(VbaError::TotalSizeExceeded {
                size: total_read,
                limit: limits.max_uncompressed_bytes,
            });
        }
        stream_info.push(StreamInfo {
            name: name.clone(),
            size,
        });
        streams.insert(name, buffer);
    }

    Ok(VbaContainer {
        streams,
        stream_info,
        storages,
        total_stream_bytes: total_read,
    })
}

fn normalize_path(path: &std::path::Path) -> VbaResult<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(part) => {
                let part = part.to_str().ok_or_else(|| VbaError::InvalidCfb {
                    detail: "non-UTF-8 entry name".to_string(),
                })?;
                if part.is_empty() || part == "." || part == ".." || part.contains('/') {
                    return Err(VbaError::InvalidCfb {
                        detail: format!("unsafe compound-file entry name '{part}'"),
                    });
                }
                parts.push(part);
            }
            _ => {
                return Err(VbaError::InvalidCfb {
                    detail: "unsafe compound-file path component".to_string(),
                });
            }
        }
    }
    if parts.is_empty() {
        return Err(VbaError::InvalidCfb {
            detail: "empty compound-file entry name".to_string(),
        });
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_cfb_header() {
        assert_eq!(
            VbaContainer::open_default(b"not a compound file"),
            Err(VbaError::NotCfb)
        );
        assert!(matches!(
            VbaContainer::open_default(&[]),
            Err(VbaError::InvalidCfb { .. })
        ));
        let mut bytes = vec![0u8; 1024];
        bytes[..8].copy_from_slice(&CFB_MAGIC);
        assert!(matches!(
            VbaContainer::open_default(&bytes),
            Err(VbaError::InvalidCfb { .. })
        ));
    }

    #[test]
    fn validates_limits_before_opening() {
        let limits = Limits::default().with_max_archive_bytes(0);
        assert_eq!(
            VbaContainer::open(&vec![0u8; 1024], &limits),
            Err(VbaError::InvalidLimits {
                field: "max_archive_bytes"
            })
        );
    }

    #[test]
    fn opens_cfb_with_unpadded_final_sector() {
        use std::io::Write;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut comp = cfb::CompoundFile::create(&mut cursor).expect("create cfb");
            let mut stream = comp.create_stream("/PROJECT").expect("create stream");
            stream
                .write_all(b"Name=\"Test\"\r\n")
                .expect("write stream");
            comp.flush().expect("flush");
        }
        let mut bytes = cursor.into_inner();
        // Append trailing bytes so length is not a multiple of the 512-byte sector size.
        bytes.extend_from_slice(&[0u8; 17]);
        assert!(!bytes.len().is_multiple_of(512));
        let container = VbaContainer::open_default(&bytes).expect("open unpadded cfb");
        assert_eq!(container.stream("PROJECT"), Some(&b"Name=\"Test\"\r\n"[..]));
    }
}
