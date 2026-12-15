//! Package-level OPC ZIP emission (F0 pass-through and F1 raw-copy/re-emit).
//!
//! Preservation policy for dirty/modified packages:
//!
//! - If the package is pristine and the original archive is stored, the
//!   original bytes are returned exactly (F0), including encrypted/signed files.
//! - Otherwise parts are written in `Package` order.
//! - Untouched parts (`!part.is_dirty()`) that exist in a readable original
//!   archive with matching CRC/sizes/compression/timestamp/flags/comment/extra
//!   are raw-copied with `zip::ZipWriter::raw_copy_file`, preserving their
//!   compressed payload and ZIP metadata (including comments, extra fields,
//!   timestamps, system/attributes, and data-descriptor/encrypted flags as the
//!   `zip` crate allows).
//! - Rewritten/new parts are compressed using Stored or Deflated (matching the
//!   recorded method for existing parts; newly inserted parts default to
//!   Stored), preserving the DOS timestamp, file comment (when valid UTF-8),
//!   and extra fields as far as `zip`'s writer API allows. CRC-32 and sizes are
//!   recomputed. ZIP general-purpose flag bits controlled by the writer (for
//!   example UTF-8 name flags and DEFLATE option bits), external attributes,
//!   and malformed/non-UTF-8 comments are not guaranteed on rewritten entries;
//!   raw-copied entries preserve UTF-8/encrypted/data-descriptor flags but the
//!   `zip` writer normalizes DEFLATE option bits.
//! - Directory entries skipped during import are not represented in the core
//!   [`teburu_core::Package`] and therefore are not re-emitted for dirty
//!   packages (the original bytes, including directory entries, are still
//!   returned exactly for F0).

use std::io::{Cursor, Write};

use teburu_core::{CompressionMethod, Limits, Package, PackagePart};
use zip::read::ZipFile;
use zip::write::FullFileOptions;
use zip::{DateTime, ZipArchive, ZipWriter};

use crate::error::{OoxmlError, OoxmlResult};

/// Emits a package as a valid OPC ZIP, preserving F0 exact bytes when pristine.
///
/// See the module docs for the exact preservation policy.
///
/// # Errors
///
/// Returns [`OoxmlError`] when the package state is invalid, limits are
/// exceeded, or ZIP metadata cannot be represented by the writer.
pub fn emit_package(package: &Package, limits: &Limits) -> OoxmlResult<Vec<u8>> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })?;

    if package.is_pristine()
        && let Some(original) = package.original_archive()
    {
        return Ok(original.to_vec());
    }

    let parts = package.parts();
    if parts.is_empty() {
        return Err(OoxmlError::EmptyPackage);
    }
    if package.content_types_part().is_none() {
        return Err(OoxmlError::MissingContentTypes);
    }
    if parts.len() > limits.max_archive_entries as usize {
        return Err(OoxmlError::TooManyEntries {
            count: parts.len(),
            limit: limits.max_archive_entries,
        });
    }

    let mut total_uncompressed: u64 = 0;
    for part in parts {
        let size = part.payload_len() as u64;
        if size > limits.max_entry_bytes {
            return Err(OoxmlError::PartTooLarge {
                part: part.name().to_string(),
                size,
                limit: limits.max_entry_bytes,
            });
        }
        total_uncompressed = total_uncompressed.saturating_add(size);
        if total_uncompressed > limits.max_uncompressed_bytes {
            return Err(OoxmlError::TotalUncompressedTooLarge {
                size: total_uncompressed,
                limit: limits.max_uncompressed_bytes,
            });
        }
    }

    let mut archive_comment: Option<Vec<u8>> = None;
    let mut source_archive = match package.original_archive() {
        Some(bytes) => match ZipArchive::new(Cursor::new(bytes)) {
            Ok(archive) => {
                let comment = archive.comment();
                if !comment.is_empty() {
                    archive_comment = Some(comment.to_vec());
                }
                Some(archive)
            }
            Err(_) => None,
        },
        None => None,
    };

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    if let Some(comment) = archive_comment {
        writer
            .set_raw_comment(comment.into_boxed_slice())
            .map_err(map_write_error)?;
    }

    for part in parts {
        if part.metadata().flags & 0x0001 != 0 {
            return Err(OoxmlError::EncryptedEntry {
                part: part.name().to_string(),
            });
        }
        let is_vba = matches!(part.role(), Some(teburu_core::PartRole::VbaProject))
            || part
                .name()
                .as_str()
                .to_ascii_lowercase()
                .ends_with("/vbaproject.bin");
        if is_vba && part.is_dirty() {
            return Err(OoxmlError::VbaProjectReadOnly {
                detail: format!("refusing to emit modified VBA project part {}", part.name()),
            });
        }

        if !part.is_dirty()
            && let Some(archive) = source_archive.as_mut()
            && try_raw_copy(archive, &mut writer, part)?
        {
            continue;
        }

        write_rewritten_part(&mut writer, part)?;
    }

    let cursor = writer.finish().map_err(map_write_error)?;
    let bytes = cursor.into_inner();
    let size = bytes.len() as u64;
    if size > limits.max_export_bytes {
        return Err(OoxmlError::ExportTooLarge {
            size,
            limit: limits.max_export_bytes,
        });
    }
    Ok(bytes)
}

fn try_raw_copy<R: std::io::Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    writer: &mut ZipWriter<Cursor<Vec<u8>>>,
    part: &PackagePart,
) -> OoxmlResult<bool> {
    let Some(index) = archive.index_for_name(part.name().as_str()) else {
        return Ok(false);
    };
    let Ok(file) = archive.by_index(index) else {
        return Ok(false);
    };
    if !file_metadata_matches(&file, part) {
        return Ok(false);
    }
    writer.raw_copy_file(file).map_err(map_write_error)?;
    Ok(true)
}

fn file_metadata_matches<R: std::io::Read + ?Sized>(
    file: &ZipFile<'_, R>,
    part: &PackagePart,
) -> bool {
    let expected = part.metadata();
    let Some(modified) = file.last_modified() else {
        return false;
    };
    let compression_code = match file.compression() {
        zip::CompressionMethod::Stored => 0,
        zip::CompressionMethod::Deflated => 8,
        _ => return false,
    };
    let expected_compression_code = match expected.compression_method {
        CompressionMethod::Stored => 0,
        CompressionMethod::Deflated => 8,
        CompressionMethod::Other(code) => code,
    };
    let comment_matches = match expected.comment.as_deref() {
        Some(comment) if !comment.is_empty() => file.comment_raw() == comment,
        _ => file.comment_raw().is_empty(),
    };
    let extra_matches = file.extra_data() == expected.extra;

    // The raw copy path is only used for untouched parts; verify the central
    // metadata and local extra fields recorded in the core model match.
    !file.encrypted()
        && file.crc32() == expected.crc32
        && file.compressed_size() == expected.compressed_size
        && file.size() == expected.uncompressed_size
        && compression_code == expected_compression_code
        && file.flags().as_u16() == expected.flags
        && modified.timepart() == expected.dos_time
        && modified.datepart() == expected.dos_date
        && comment_matches
        && extra_matches
}

fn write_rewritten_part(
    writer: &mut ZipWriter<Cursor<Vec<u8>>>,
    part: &PackagePart,
) -> OoxmlResult<()> {
    let metadata = part.metadata();
    let part_name = part.name().to_string();
    let compression_method = match metadata.compression_method {
        CompressionMethod::Stored => zip::CompressionMethod::Stored,
        CompressionMethod::Deflated => zip::CompressionMethod::Deflated,
        CompressionMethod::Other(method) => {
            return Err(OoxmlError::UnsupportedCompression {
                part: part_name,
                method,
            });
        }
    };
    let timestamp =
        DateTime::try_from_msdos(metadata.dos_date, metadata.dos_time).unwrap_or(DateTime::DEFAULT);

    let mut options = FullFileOptions::default()
        .compression_method(compression_method)
        .last_modified_time(timestamp)
        .system(zip::System::Unix)
        .unix_permissions(0o644);

    if let Some(comment) = &metadata.comment
        && !comment.is_empty()
        && let Ok(comment_text) = std::str::from_utf8(comment)
    {
        options = options.with_file_comment(comment_text);
    }

    if let Some(extra) = &metadata.extra
        && !extra.is_empty()
    {
        for (header_id, data) in parse_extra_fields(&part_name, extra)? {
            // ZIP64 fields are regenerated from actual sizes; AES encryption
            // metadata is never copied onto rewritten unencrypted entries.
            if header_id == 0x0001 || header_id == 0x9901 {
                continue;
            }
            options
                .add_extra_field(header_id, data, false)
                .map_err(|error| OoxmlError::InvalidEntryMetadata {
                    part: part_name.clone(),
                    detail: format!("cannot preserve extra field {header_id:#06x}: {error}"),
                })?;
        }
    }

    writer
        .start_file(part.name().as_str(), options)
        .map_err(map_write_error)?;
    writer
        .write_all(part.payload())
        .map_err(|error| OoxmlError::WriteFailed {
            detail: error.to_string(),
        })?;
    Ok(())
}

fn parse_extra_fields<'a>(part: &str, extra: &'a [u8]) -> OoxmlResult<Vec<(u16, &'a [u8])>> {
    let mut fields = Vec::new();
    let mut offset = 0usize;
    while offset < extra.len() {
        let remaining = extra.len() - offset;
        if remaining < 4 {
            return Err(OoxmlError::InvalidEntryMetadata {
                part: part.to_owned(),
                detail: format!("truncated extra field header at offset {offset}"),
            });
        }
        let header_id = u16::from_le_bytes([extra[offset], extra[offset + 1]]);
        let size = usize::from(u16::from_le_bytes([extra[offset + 2], extra[offset + 3]]));
        offset += 4;
        if extra.len() - offset < size {
            return Err(OoxmlError::InvalidEntryMetadata {
                part: part.to_owned(),
                detail: format!("truncated extra field {header_id:#06x}: declared {size} bytes"),
            });
        }
        fields.push((header_id, &extra[offset..offset + size]));
        offset += size;
    }
    Ok(fields)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
fn map_write_error(error: zip::result::ZipError) -> OoxmlError {
    OoxmlError::WriteFailed {
        detail: error.to_string(),
    }
}
