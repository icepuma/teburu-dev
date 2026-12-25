//! Lazy OPC part store: archive metadata is validated eagerly while part
//! payloads are decompressed on demand with bounded streaming and borrowed
//! access for stored entries.
//!
//! The existing [`crate::read_package`] path remains the eager, fully
//! materialized package model used by semantic import and lossless emission.
//! [`PartStore`] is the low-memory/lazy companion for large archives and sparse
//! workbooks: construction validates the ZIP directory and declared limits
//! without decompressing any payload, `part_bytes` borrows stored payloads
//! directly from the original archive (or returns an owned buffer for deflated
//! parts), and `write_part_streaming` streams decompression into a writer with
//! a fixed-size buffer and CRC/size verification.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{Cursor, Read, Write};
use std::mem::size_of;
use std::sync::Arc;

use crc32fast::Hasher;
use teburu_core::{CompressionMethod, Limits, PartName, ZipEntryMetadata};
use zip::ZipArchive;

use crate::detect::{FormatDetection, detect_format};
use crate::error::{OoxmlError, OoxmlResult};
use crate::reader::ArchiveBytes;

const STREAM_BUFFER_BYTES: usize = 64 * 1024;

/// One lazily accessible archive entry with its preserved ZIP metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartEntry {
    name: PartName,
    metadata: ZipEntryMetadata,
    data_start: u64,
    zip_index: usize,
}

impl PartEntry {
    /// Returns the canonical package part name.
    #[must_use]
    pub const fn name(&self) -> &PartName {
        &self.name
    }

    /// Returns the preserved ZIP entry metadata.
    #[must_use]
    pub const fn metadata(&self) -> &ZipEntryMetadata {
        &self.metadata
    }

    /// Returns the compression method declared by the entry.
    #[must_use]
    pub const fn compression_method(&self) -> CompressionMethod {
        self.metadata.compression_method
    }

    /// Returns the declared compressed payload size in bytes.
    #[must_use]
    pub const fn compressed_size(&self) -> u64 {
        self.metadata.compressed_size
    }

    /// Returns the declared uncompressed payload size in bytes.
    #[must_use]
    pub const fn uncompressed_size(&self) -> u64 {
        self.metadata.uncompressed_size
    }

    /// Returns the declared CRC-32 of the uncompressed payload.
    #[must_use]
    pub const fn crc32(&self) -> u32 {
        self.metadata.crc32
    }

    /// Returns the byte offset of the compressed payload within the original
    /// archive.
    #[must_use]
    pub const fn data_start(&self) -> u64 {
        self.data_start
    }

    /// Returns the entry's zero-based index in archive order.
    #[must_use]
    pub const fn zip_index(&self) -> usize {
        self.zip_index
    }

    fn metadata_heap_bytes(&self) -> usize {
        self.name.as_str().len()
            + self
                .metadata
                .extra
                .as_ref()
                .map_or(0, std::vec::Vec::capacity)
            + self
                .metadata
                .comment
                .as_ref()
                .map_or(0, std::vec::Vec::capacity)
    }
}

/// Shared archive bytes paired with a parsed, cloneable ZIP central directory
/// so repeated deflated reads avoid re-parsing the central directory.
#[derive(Clone)]
struct CachedArchive {
    bytes: Arc<Vec<u8>>,
    zip: ZipArchive<Cursor<ArchiveBytes>>,
}

impl fmt::Debug for CachedArchive {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CachedArchive")
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

impl PartialEq for CachedArchive {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }
}

impl Eq for CachedArchive {}

/// Lazy validated OPC archive: original bytes + entry metadata, with on-demand
/// decompression and bounded streaming access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartStore {
    archive: CachedArchive,
    entries: Vec<PartEntry>,
    index: BTreeMap<PartName, usize>,
    archive_comment: Option<Vec<u8>>,
    limits: Limits,
    declared_uncompressed_bytes: u64,
}

impl PartStore {
    /// Builds a lazy part store from borrowed archive bytes, copying the
    /// original archive into the store for later borrowed/streaming access.
    ///
    /// Only the ZIP directory and entry metadata are inspected; payloads are
    /// not decompressed until requested.
    ///
    /// # Errors
    ///
    /// Returns the same typed validation errors as the eager reader for invalid
    /// ZIP structure, duplicate/case-conflicting names, encryption,
    /// unsupported compression, invalid part names, or declared size/count
    /// limit violations. Payload CRC/size errors are reported when the part is
    /// materialized or streamed.
    pub fn from_bytes(bytes: &[u8], limits: &Limits) -> OoxmlResult<Self> {
        Self::from_archive(bytes.to_vec(), limits)
    }

    /// Builds a lazy part store taking ownership of the original archive bytes
    /// without an extra whole-archive copy.
    ///
    /// # Errors
    ///
    /// Returns typed [`OoxmlError`] values under the same conditions as
    /// [`Self::from_bytes`].
    pub fn from_archive(bytes: Vec<u8>, limits: &Limits) -> OoxmlResult<Self> {
        validate_limits(limits)?;
        let size = bytes.len() as u64;
        if size > limits.max_archive_bytes {
            return Err(OoxmlError::ArchiveTooLarge {
                size,
                limit: limits.max_archive_bytes,
            });
        }

        match detect_format(&bytes) {
            FormatDetection::Ooxml => {}
            FormatDetection::OleOrEncrypted => return Err(OoxmlError::OleOrEncryptedContainer),
            FormatDetection::NotZip => return Err(OoxmlError::NotZip),
        }

        let bytes = Arc::new(bytes);
        let mut archive = ZipArchive::new(Cursor::new(ArchiveBytes(Arc::clone(&bytes))))
            .map_err(|error| map_zip_error("opening ZIP central directory", error))?;
        if archive.has_duplicate_names() {
            return Err(OoxmlError::DuplicateZipEntry);
        }
        let entry_count = archive.len();
        if entry_count == 0 {
            return Err(OoxmlError::EmptyArchive);
        }
        if entry_count > limits.max_archive_entries as usize {
            return Err(OoxmlError::TooManyEntries {
                count: entry_count,
                limit: limits.max_archive_entries,
            });
        }
        let overlaps = archive
            .has_overlapping_entries()
            .map_err(|error| map_zip_error("checking ZIP entry overlap", error))?;
        if overlaps {
            return Err(OoxmlError::InvalidArchive {
                detail: "ZIP entries overlap in the archive".to_owned(),
            });
        }

        let archive_comment = {
            let comment = archive.comment();
            if comment.is_empty() {
                None
            } else {
                Some(comment.to_vec())
            }
        };

        let mut entries = Vec::new();
        let mut index = BTreeMap::new();
        let mut seen_names: BTreeMap<String, PartName> = BTreeMap::new();
        let mut total_uncompressed: u64 = 0;

        for zip_index in 0..archive.len() {
            let file = archive
                .by_index_raw(zip_index)
                .map_err(|error| map_zip_error("archive entry", error))?;
            let raw_name = file
                .name()
                .map_err(|error| OoxmlError::InvalidArchive {
                    detail: format!("entry {zip_index} name could not be decoded: {error}"),
                })?
                .into_owned();
            let is_dir = file.is_dir();
            let is_symlink = file.is_symlink();
            let encrypted = file.encrypted() || file.flags().is_encrypted();
            let compression = file.compression();
            let declared_size = file.size();
            let compressed_size = file.compressed_size();
            let expected_crc = file.crc32();
            let modified_time = file
                .last_modified()
                .map(|value| (value.timepart(), value.datepart()));
            let flags = file.flags().as_u16();
            let comment_raw = file.comment_raw().to_vec();
            let extra = file.extra_data();
            let data_start = file.data_start();

            if is_symlink {
                return Err(OoxmlError::InvalidArchive {
                    detail: format!("ZIP entry {raw_name:?} is a symbolic link"),
                });
            }
            if encrypted {
                return Err(OoxmlError::EncryptedEntry { part: raw_name });
            }
            if is_dir {
                if raw_name.ends_with('\\') || raw_name.contains('\\') {
                    return Err(OoxmlError::InvalidPartName {
                        name: raw_name,
                        detail: "directory entry name contains a backslash".to_owned(),
                    });
                }
                let trimmed = raw_name.strip_suffix('/').unwrap_or(raw_name.as_str());
                if trimmed.is_empty() {
                    return Err(OoxmlError::InvalidPartName {
                        name: raw_name,
                        detail: "directory entry has an empty name".to_owned(),
                    });
                }
                PartName::new(trimmed).map_err(|error| OoxmlError::InvalidPartName {
                    name: raw_name.clone(),
                    detail: error.to_string(),
                })?;
                if declared_size != 0 || compressed_size != 0 {
                    return Err(OoxmlError::InvalidArchive {
                        detail: format!("directory entry {raw_name:?} carries payload data"),
                    });
                }
                continue;
            }
            if raw_name.starts_with('/') {
                return Err(OoxmlError::InvalidPartName {
                    name: raw_name,
                    detail: "absolute ZIP entry names are not allowed".to_owned(),
                });
            }
            let part_name =
                PartName::new(raw_name.clone()).map_err(|error| OoxmlError::InvalidPartName {
                    name: raw_name,
                    detail: error.to_string(),
                })?;
            let folded = part_name.as_str().to_ascii_lowercase();
            if let Some(existing) = seen_names.get(&folded) {
                if existing == &part_name {
                    return Err(OoxmlError::DuplicatePart {
                        name: part_name.to_string(),
                    });
                }
                return Err(OoxmlError::CaseConflict {
                    existing: existing.to_string(),
                    incoming: part_name.to_string(),
                });
            }
            seen_names.insert(folded, part_name.clone());

            let compression_method = match compression {
                zip::CompressionMethod::Stored => CompressionMethod::Stored,
                zip::CompressionMethod::Deflated => CompressionMethod::Deflated,
                other => {
                    return Err(OoxmlError::UnsupportedCompression {
                        part: part_name.to_string(),
                        method: zip_method_code(other),
                    });
                }
            };
            if declared_size > limits.max_entry_bytes {
                return Err(OoxmlError::PartTooLarge {
                    part: part_name.to_string(),
                    size: declared_size,
                    limit: limits.max_entry_bytes,
                });
            }
            let declared_total = total_uncompressed.saturating_add(declared_size);
            if declared_total > limits.max_uncompressed_bytes {
                return Err(OoxmlError::TotalUncompressedTooLarge {
                    size: declared_total,
                    limit: limits.max_uncompressed_bytes,
                });
            }
            let data_start = data_start.ok_or_else(|| OoxmlError::InvalidArchive {
                detail: format!("entry '{part_name}' has no resolvable data offset"),
            })?;
            if compression_method.is_stored() {
                let end = data_start.checked_add(declared_size).ok_or_else(|| {
                    OoxmlError::InvalidArchive {
                        detail: format!("stored entry '{part_name}' range overflows u64"),
                    }
                })?;
                if end > size {
                    return Err(OoxmlError::InvalidArchive {
                        detail: format!("stored entry '{part_name}' extends past archive end"),
                    });
                }
            }
            total_uncompressed = declared_total;
            let (dos_time, dos_date) = modified_time.unwrap_or((0, 0));
            let metadata = ZipEntryMetadata {
                crc32: expected_crc,
                compressed_size,
                uncompressed_size: declared_size,
                compression_method,
                dos_time,
                dos_date,
                flags,
                comment: if comment_raw.is_empty() {
                    None
                } else {
                    Some(comment_raw)
                },
                extra,
            };
            let entry_index = entries.len();
            index.insert(part_name.clone(), entry_index);
            entries.push(PartEntry {
                name: part_name,
                metadata,
                data_start,
                zip_index,
            });
        }

        if entries.is_empty() {
            return Err(OoxmlError::EmptyArchive);
        }
        Ok(Self {
            archive: CachedArchive {
                bytes,
                zip: archive,
            },
            entries,
            index,
            archive_comment,
            limits: limits.clone(),
            declared_uncompressed_bytes: total_uncompressed,
        })
    }

    /// Returns the original archive bytes.
    #[must_use]
    pub fn original_archive(&self) -> &[u8] {
        &self.archive.bytes
    }

    /// Returns the archive-level ZIP comment, if non-empty.
    #[must_use]
    pub fn archive_comment(&self) -> Option<&[u8]> {
        self.archive_comment.as_deref()
    }

    /// Returns the validated limits used by this store.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Returns entries in archive order.
    #[must_use]
    pub fn entries(&self) -> &[PartEntry] {
        &self.entries
    }

    /// Returns the number of real parts in the store.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the store contains no real parts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the entry with the exact canonical part name.
    #[must_use]
    pub fn entry(&self, name: &PartName) -> Option<&PartEntry> {
        self.index
            .get(name)
            .and_then(|entry_index| self.entries.get(*entry_index))
    }

    /// Returns the entry with a parsed/normalized name, or `None` if the name
    /// is invalid or absent.
    #[must_use]
    pub fn entry_by_name(&self, name: &str) -> Option<&PartEntry> {
        let parsed = PartName::new(name).ok()?;
        self.entry(&parsed)
    }

    /// Returns whether a part with the exact canonical name exists.
    #[must_use]
    pub fn contains(&self, name: &PartName) -> bool {
        self.index.contains_key(name)
    }

    /// Returns the total declared uncompressed size across all parts.
    #[must_use]
    pub const fn declared_uncompressed_bytes(&self) -> u64 {
        self.declared_uncompressed_bytes
    }

    /// Returns a deterministic estimate of the bytes retained by this store
    /// (original archive + entry metadata + name/index bookkeeping).
    ///
    /// Payloads materialized by [`Self::read_part`] or [`Self::part_bytes`] are
    /// caller-owned and are not retained; [`Self::write_part_streaming`] uses a
    /// fixed buffer.
    #[must_use]
    pub fn memory_estimate_bytes(&self) -> usize {
        size_of::<Self>()
            + self.archive.bytes.len()
            + self.entries.capacity() * size_of::<PartEntry>()
            + self
                .entries
                .iter()
                .map(PartEntry::metadata_heap_bytes)
                .sum::<usize>()
            + self.index.len() * (size_of::<PartName>() + size_of::<usize>() + 48)
            + self
                .archive_comment
                .as_ref()
                .map_or(0, std::vec::Vec::capacity)
    }

    /// Returns the metadata/bookkeeping portion of
    /// [`Self::memory_estimate_bytes`] excluding the original archive bytes.
    #[must_use]
    pub fn metadata_memory_estimate_bytes(&self) -> usize {
        self.memory_estimate_bytes()
            .saturating_sub(self.archive.bytes.len())
    }

    fn lookup(&self, name: &PartName) -> OoxmlResult<&PartEntry> {
        self.entry(name).ok_or_else(|| OoxmlError::PartNotFound {
            name: name.to_string(),
        })
    }

    fn stored_slice<'a>(&'a self, entry: &PartEntry) -> OoxmlResult<&'a [u8]> {
        let start = usize::try_from(entry.data_start).map_err(|_| OoxmlError::InvalidArchive {
            detail: format!("stored entry '{}' offset is out of range", entry.name),
        })?;
        let len =
            usize::try_from(entry.uncompressed_size()).map_err(|_| OoxmlError::InvalidArchive {
                detail: format!("stored entry '{}' length is out of range", entry.name),
            })?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| OoxmlError::InvalidArchive {
                detail: format!("stored entry '{}' range overflows usize", entry.name),
            })?;
        self.archive
            .bytes
            .get(start..end)
            .ok_or_else(|| OoxmlError::InvalidArchive {
                detail: format!("stored entry '{}' extends past archive end", entry.name),
            })
    }

    fn verify_payload(entry: &PartEntry, actual_len: u64, actual_crc: u32) -> OoxmlResult<()> {
        if actual_len != entry.uncompressed_size() {
            return Err(OoxmlError::SizeMismatch {
                part: entry.name.to_string(),
                declared: entry.uncompressed_size(),
                actual: actual_len,
            });
        }
        if actual_crc != entry.crc32() {
            return Err(OoxmlError::CrcMismatch {
                part: entry.name.to_string(),
                expected: entry.crc32(),
                actual: actual_crc,
            });
        }
        Ok(())
    }

    fn open_archive(&self) -> ZipArchive<Cursor<ArchiveBytes>> {
        self.archive.zip.clone()
    }

    fn read_deflated(&self, entry: &PartEntry) -> OoxmlResult<Vec<u8>> {
        let mut archive = self.open_archive();
        let mut file = archive
            .by_index(entry.zip_index)
            .map_err(|error| map_zip_error(entry.name.as_str(), error))?;
        let max_allowed = entry
            .uncompressed_size()
            .min(self.limits.max_entry_bytes)
            .min(self.limits.max_uncompressed_bytes);
        let mut limited = (&mut file).take(max_allowed.saturating_add(1));
        let mut payload = Vec::new();
        let mut buffer = [0u8; STREAM_BUFFER_BYTES];
        let mut hasher = Hasher::new();
        loop {
            let read = limited
                .read(&mut buffer)
                .map_err(|error| OoxmlError::InvalidArchive {
                    detail: format!("reading part '{}': {error}", entry.name),
                })?;
            if read == 0 {
                break;
            }
            let new_len = (payload.len() as u64).saturating_add(read as u64);
            if new_len > max_allowed {
                if new_len > self.limits.max_entry_bytes {
                    return Err(OoxmlError::PartTooLarge {
                        part: entry.name.to_string(),
                        size: new_len,
                        limit: self.limits.max_entry_bytes,
                    });
                }
                return Err(OoxmlError::SizeMismatch {
                    part: entry.name.to_string(),
                    declared: entry.uncompressed_size(),
                    actual: new_len,
                });
            }
            payload
                .try_reserve(read)
                .map_err(|_| OoxmlError::AllocationFailed {
                    part: entry.name.to_string(),
                    size: read as u64,
                })?;
            hasher.update(&buffer[..read]);
            payload.extend_from_slice(&buffer[..read]);
        }
        let actual_len = payload.len() as u64;
        Self::verify_payload(entry, actual_len, hasher.finalize())?;
        Ok(payload)
    }

    /// Returns the part payload on demand as a borrowed slice for stored
    /// entries and an owned buffer for deflated entries, verifying CRC-32 and
    /// declared size.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::PartNotFound`] for an unknown part, or typed
    /// decompression/size/CRC/limit errors when materializing the payload.
    pub fn part_bytes<'a>(&'a self, name: &PartName) -> OoxmlResult<Cow<'a, [u8]>> {
        let entry = self.lookup(name)?;
        if entry.compression_method().is_stored() {
            let bytes = self.stored_slice(entry)?;
            Self::verify_payload(entry, bytes.len() as u64, crate::crc32::crc32(bytes))?;
            return Ok(Cow::Borrowed(bytes));
        }
        Ok(Cow::Owned(self.read_deflated(entry)?))
    }

    /// Returns the part payload as an owned buffer, decompressing on demand
    /// and verifying CRC-32 and declared size.
    ///
    /// # Errors
    ///
    /// Returns typed lookup/decompression/size/CRC/limit errors.
    pub fn read_part(&self, name: &PartName) -> OoxmlResult<Vec<u8>> {
        let entry = self.lookup(name)?;
        if entry.compression_method().is_stored() {
            let bytes = self.stored_slice(entry)?;
            Self::verify_payload(entry, bytes.len() as u64, crate::crc32::crc32(bytes))?;
            return Ok(bytes.to_vec());
        }
        self.read_deflated(entry)
    }

    /// Streams the decompressed part into `writer` with a fixed-size buffer,
    /// enforcing limits and verifying CRC-32 and declared size.
    ///
    /// Returns the number of bytes written.
    ///
    /// # Errors
    ///
    /// Returns typed lookup/decompression/limit/CRC/size errors, or
    /// [`OoxmlError::WriteFailed`] if the writer fails.
    pub fn write_part_streaming(
        &self,
        name: &PartName,
        writer: &mut dyn Write,
    ) -> OoxmlResult<u64> {
        let entry = self.lookup(name)?;
        if entry.compression_method().is_stored() {
            let bytes = self.stored_slice(entry)?;
            Self::verify_payload(entry, bytes.len() as u64, crate::crc32::crc32(bytes))?;
            writer
                .write_all(bytes)
                .map_err(|error| OoxmlError::WriteFailed {
                    detail: format!("writing streamed part '{}': {error}", entry.name),
                })?;
            return Ok(bytes.len() as u64);
        }
        let mut archive = self.open_archive();
        let mut file = archive
            .by_index(entry.zip_index)
            .map_err(|error| map_zip_error(entry.name.as_str(), error))?;
        let max_allowed = entry
            .uncompressed_size()
            .min(self.limits.max_entry_bytes)
            .min(self.limits.max_uncompressed_bytes);
        let mut limited = (&mut file).take(max_allowed.saturating_add(1));
        let mut buffer = [0u8; STREAM_BUFFER_BYTES];
        let mut total = 0u64;
        let mut hasher = Hasher::new();
        loop {
            let read = limited
                .read(&mut buffer)
                .map_err(|error| OoxmlError::InvalidArchive {
                    detail: format!("reading part '{}': {error}", entry.name),
                })?;
            if read == 0 {
                break;
            }
            let new_total = total.saturating_add(read as u64);
            if new_total > max_allowed {
                if new_total > self.limits.max_entry_bytes {
                    return Err(OoxmlError::PartTooLarge {
                        part: entry.name.to_string(),
                        size: new_total,
                        limit: self.limits.max_entry_bytes,
                    });
                }
                return Err(OoxmlError::SizeMismatch {
                    part: entry.name.to_string(),
                    declared: entry.uncompressed_size(),
                    actual: new_total,
                });
            }
            hasher.update(&buffer[..read]);
            writer
                .write_all(&buffer[..read])
                .map_err(|error| OoxmlError::WriteFailed {
                    detail: format!("writing streamed part '{}': {error}", entry.name),
                })?;
            total = new_total;
        }
        Self::verify_payload(entry, total, hasher.finalize())?;
        Ok(total)
    }
}

fn validate_limits(limits: &Limits) -> OoxmlResult<()> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })
}

#[expect(deprecated, reason = "required for this code shape")]
fn zip_method_code(method: zip::CompressionMethod) -> u16 {
    match method {
        zip::CompressionMethod::Stored => 0,
        zip::CompressionMethod::Deflated => 8,
        zip::CompressionMethod::Unsupported(code) => code,
        _ => u16::MAX,
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
fn map_zip_error(context: &str, error: zip::result::ZipError) -> OoxmlError {
    OoxmlError::InvalidArchive {
        detail: format!("{context}: {error}"),
    }
}
