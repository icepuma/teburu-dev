//! Deterministic ZIP package builders for synthetic fixtures and adversarial
//! archives.

use std::io::{Cursor, Write};

use zip::write::FullFileOptions;
use zip::{DateTime, ZipWriter};

use crate::error::{OoxmlError, OoxmlResult};

/// Compression method used by [`ZipPackageBuilder`] entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FixtureCompression {
    /// ZIP stored (method 0).
    Stored,
    /// ZIP deflated (method 8).
    #[default]
    Deflated,
}

impl FixtureCompression {
    const fn to_zip(self) -> zip::CompressionMethod {
        match self {
            Self::Stored => zip::CompressionMethod::Stored,
            Self::Deflated => zip::CompressionMethod::Deflated,
        }
    }
}

/// Deterministic default DOS date for fixture entries (1980-01-01).
pub const DEFAULT_DOS_DATE: u16 = 0x0021;
/// Deterministic default DOS time for fixture entries (00:00:00).
pub const DEFAULT_DOS_TIME: u16 = 0;

/// Description of one regular ZIP entry for [`ZipPackageBuilder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipFixtureEntry {
    /// Archive entry name (may be intentionally odd for metadata fixtures).
    pub name: String,
    /// Raw payload bytes.
    pub payload: Vec<u8>,
    /// Compression method.
    pub compression: FixtureCompression,
    /// DOS date field.
    pub dos_date: u16,
    /// DOS time field.
    pub dos_time: u16,
    /// Optional per-entry UTF-8 comment.
    pub comment: Option<String>,
    /// Extra fields `(header_id, data)` written to both local and central
    /// headers.
    pub extra: Vec<(u16, Vec<u8>)>,
    /// Whether to emit ZIP64 fields for this entry even when small.
    pub zip64: bool,
}

impl ZipFixtureEntry {
    /// Creates a deflated entry with deterministic defaults.
    #[must_use]
    pub fn new(name: impl Into<String>, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            payload: payload.into(),
            compression: FixtureCompression::Deflated,
            dos_date: DEFAULT_DOS_DATE,
            dos_time: DEFAULT_DOS_TIME,
            comment: None,
            extra: Vec::new(),
            zip64: false,
        }
    }

    /// Creates a stored entry with deterministic defaults.
    #[must_use]
    pub fn stored(name: impl Into<String>, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            compression: FixtureCompression::Stored,
            ..Self::new(name, payload)
        }
    }

    /// Sets the compression method.
    #[must_use]
    pub const fn with_compression(mut self, compression: FixtureCompression) -> Self {
        self.compression = compression;
        self
    }

    /// Sets the DOS date/time fields.
    #[must_use]
    pub const fn with_dos_time(mut self, dos_date: u16, dos_time: u16) -> Self {
        self.dos_date = dos_date;
        self.dos_time = dos_time;
        self
    }

    /// Sets the per-entry comment.
    #[must_use]
    pub fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }

    /// Adds an extra field `(header_id, data)`.
    #[must_use]
    pub fn with_extra(mut self, header_id: u16, data: impl Into<Vec<u8>>) -> Self {
        self.extra.push((header_id, data.into()));
        self
    }

    /// Forces ZIP64 fields for this entry.
    #[must_use]
    pub const fn with_zip64(mut self, zip64: bool) -> Self {
        self.zip64 = zip64;
        self
    }
}

/// Deterministic builder for valid ZIP/OPC archives with configurable odd
/// metadata (timestamps, comments, extra fields, directory entries, ZIP64).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZipPackageBuilder {
    entries: Vec<ZipFixtureEntry>,
    directories: Vec<String>,
    archive_comment: Option<String>,
    dos_date: u16,
    dos_time: u16,
    zip64: bool,
    default_compression: FixtureCompression,
}

impl ZipPackageBuilder {
    /// Creates an empty builder with deterministic 1980-01-01 timestamps and
    /// deflated entries.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            directories: Vec::new(),
            archive_comment: None,
            dos_date: DEFAULT_DOS_DATE,
            dos_time: DEFAULT_DOS_TIME,
            zip64: false,
            default_compression: FixtureCompression::Deflated,
        }
    }

    /// Adds one entry with builder-default compression/timestamp/ZIP64.
    pub fn add_entry(&mut self, name: impl Into<String>, payload: impl Into<Vec<u8>>) -> &mut Self {
        let entry = ZipFixtureEntry {
            name: name.into(),
            payload: payload.into(),
            compression: self.default_compression,
            dos_date: self.dos_date,
            dos_time: self.dos_time,
            comment: None,
            extra: Vec::new(),
            zip64: self.zip64,
        };
        self.entries.push(entry);
        self
    }

    /// Adds a stored entry with builder-default timestamp/zip64.
    pub fn add_stored_entry(
        &mut self,
        name: impl Into<String>,
        payload: impl Into<Vec<u8>>,
    ) -> &mut Self {
        let entry = ZipFixtureEntry {
            name: name.into(),
            payload: payload.into(),
            compression: FixtureCompression::Stored,
            dos_date: self.dos_date,
            dos_time: self.dos_time,
            comment: None,
            extra: Vec::new(),
            zip64: self.zip64,
        };
        self.entries.push(entry);
        self
    }

    /// Adds a fully specified entry.
    pub fn add_fixture_entry(&mut self, entry: ZipFixtureEntry) -> &mut Self {
        self.entries.push(entry);
        self
    }

    /// Adds multiple `(name, payload)` deflated entries in order.
    pub fn add_entries<I, N, P>(&mut self, entries: I) -> &mut Self
    where
        I: IntoIterator<Item = (N, P)>,
        N: Into<String>,
        P: Into<Vec<u8>>,
    {
        for (name, payload) in entries {
            self.add_entry(name, payload);
        }
        self
    }

    /// Adds a directory entry (trailing slash appended if absent).
    pub fn add_directory(&mut self, name: impl Into<String>) -> &mut Self {
        self.directories.push(name.into());
        self
    }

    /// Sets the raw archive comment.
    pub fn archive_comment(&mut self, comment: impl Into<String>) -> &mut Self {
        self.archive_comment = Some(comment.into());
        self
    }

    /// Sets the default DOS date/time applied to subsequently added entries and
    /// directories.
    pub const fn default_dos_time(&mut self, dos_date: u16, dos_time: u16) -> &mut Self {
        self.dos_date = dos_date;
        self.dos_time = dos_time;
        self
    }

    /// Enables ZIP64 fields for subsequently added entries.
    pub const fn zip64(&mut self, zip64: bool) -> &mut Self {
        self.zip64 = zip64;
        self
    }

    /// Sets the default compression for subsequently added entries.
    pub const fn default_compression(&mut self, compression: FixtureCompression) -> &mut Self {
        self.default_compression = compression;
        self
    }

    /// Returns the number of regular entries queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether no entries are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Builds the ZIP archive deterministically.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError`] when ZIP metadata is invalid or the writer fails.
    pub fn build(&self) -> OoxmlResult<Vec<u8>> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        if let Some(comment) = &self.archive_comment {
            writer
                .set_raw_comment(comment.clone().into_bytes().into_boxed_slice())
                .map_err(map_write_error)?;
        }
        for directory in &self.directories {
            let timestamp =
                DateTime::try_from_msdos(self.dos_date, self.dos_time).unwrap_or(DateTime::DEFAULT);
            let options = FullFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .last_modified_time(timestamp);
            writer
                .add_directory(directory.clone(), options)
                .map_err(map_write_error)?;
        }
        for entry in &self.entries {
            let timestamp = DateTime::try_from_msdos(entry.dos_date, entry.dos_time)
                .unwrap_or(DateTime::DEFAULT);
            let mut options = FullFileOptions::default()
                .compression_method(entry.compression.to_zip())
                .last_modified_time(timestamp)
                .large_file(entry.zip64);
            if let Some(comment) = &entry.comment
                && !comment.is_empty()
            {
                options = options.with_file_comment(comment.clone());
            }
            for (header_id, data) in &entry.extra {
                options
                    .add_extra_field(*header_id, data.clone(), false)
                    .map_err(|error| OoxmlError::WriteFailed {
                        detail: format!(
                            "cannot encode extra field {header_id:#06x} for '{}': {error}",
                            entry.name
                        ),
                    })?;
            }
            writer
                .start_file(entry.name.as_str(), options)
                .map_err(map_write_error)?;
            writer
                .write_all(&entry.payload)
                .map_err(|error| OoxmlError::WriteFailed {
                    detail: format!("writing entry '{}': {error}", entry.name),
                })?;
        }
        let cursor = writer.finish().map_err(map_write_error)?;
        Ok(cursor.into_inner())
    }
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

/// One raw stored ZIP entry for [`RawZipBuilder`], allowing names and header
/// fields that a safe archive writer would normalize or reject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawZipEntry {
    /// Raw entry name bytes as UTF-8 text (may contain traversal/backslashes).
    pub name: String,
    /// Raw payload bytes written into the local entry payload.
    pub data: Vec<u8>,
    /// Raw ZIP compression method code (data is always stored raw).
    pub method: u16,
    /// General-purpose bit flags.
    pub flags: u16,
    /// Optional CRC override; computed from `data` when `None`.
    pub crc32: Option<u32>,
    /// Optional compressed-size override; defaults to `data.len()`.
    pub compressed_size: Option<u32>,
    /// Optional uncompressed-size override; defaults to `data.len()`.
    pub uncompressed_size: Option<u32>,
    /// DOS date field.
    pub dos_date: u16,
    /// DOS time field.
    pub dos_time: u16,
    /// Extra field bytes (raw).
    pub extra: Vec<u8>,
    /// File comment bytes (raw).
    pub comment: Vec<u8>,
}

impl RawZipEntry {
    /// Creates a raw stored entry with computed CRC and sizes.
    #[must_use]
    pub fn stored(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            data: data.into(),
            method: 0,
            flags: 0,
            crc32: None,
            compressed_size: None,
            uncompressed_size: None,
            dos_date: DEFAULT_DOS_DATE,
            dos_time: DEFAULT_DOS_TIME,
            extra: Vec::new(),
            comment: Vec::new(),
        }
    }

    /// Sets the raw method code.
    #[must_use]
    pub const fn with_method(mut self, method: u16) -> Self {
        self.method = method;
        self
    }

    /// Sets the raw general-purpose flags.
    #[must_use]
    pub const fn with_flags(mut self, flags: u16) -> Self {
        self.flags = flags;
        self
    }

    /// Overrides the CRC-32 field.
    #[must_use]
    pub const fn with_crc32(mut self, crc32: u32) -> Self {
        self.crc32 = Some(crc32);
        self
    }

    /// Overrides the uncompressed-size field.
    #[must_use]
    pub const fn with_uncompressed_size(mut self, size: u32) -> Self {
        self.uncompressed_size = Some(size);
        self
    }

    /// Overrides the compressed-size field.
    #[must_use]
    pub const fn with_compressed_size(mut self, size: u32) -> Self {
        self.compressed_size = Some(size);
        self
    }
}

/// Minimal raw ZIP writer that does not validate duplicate names, paths, CRC,
/// or compression methods. Intended only for adversarial fixtures.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawZipBuilder {
    entries: Vec<RawZipEntry>,
    archive_comment: Vec<u8>,
    eocd_entry_count: Option<u16>,
}

impl RawZipBuilder {
    /// Creates an empty raw ZIP builder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a stored entry with computed CRC and sizes.
    pub fn entry(&mut self, name: impl Into<String>, data: impl Into<Vec<u8>>) -> &mut Self {
        self.entries.push(RawZipEntry::stored(name, data));
        self
    }

    /// Adds a fully specified raw entry.
    pub fn add_raw_entry(&mut self, entry: RawZipEntry) -> &mut Self {
        self.entries.push(entry);
        self
    }

    /// Sets the raw archive comment bytes.
    pub fn archive_comment(&mut self, comment: impl Into<Vec<u8>>) -> &mut Self {
        self.archive_comment = comment.into();
        self
    }

    /// Overrides the entry count written into the EOCD record.
    pub const fn override_eocd_entry_count(&mut self, count: u16) -> &mut Self {
        self.eocd_entry_count = Some(count);
        self
    }

    /// Builds the raw ZIP archive bytes.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidEntryMetadata`] when an entry name is too
    /// long or sizes/offsets do not fit the 32-bit ZIP fields.
    pub fn build(&self) -> OoxmlResult<Vec<u8>> {
        let mut output = Vec::new();
        let mut central = Vec::new();
        let mut local_offsets: Vec<u32> = Vec::with_capacity(self.entries.len());

        for entry in &self.entries {
            let name_bytes = entry.name.as_bytes();
            let name_len =
                u16::try_from(name_bytes.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "entry name exceeds u16 length".to_owned(),
                })?;
            let extra_len =
                u16::try_from(entry.extra.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "extra field exceeds u16 length".to_owned(),
                })?;
            let data_len =
                u32::try_from(entry.data.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "entry payload exceeds u32 length".to_owned(),
                })?;
            let compressed_size = entry.compressed_size.unwrap_or(data_len);
            let uncompressed_size = entry.uncompressed_size.unwrap_or(data_len);
            let crc = entry.crc32.unwrap_or_else(|| crc32fast::hash(&entry.data));
            let offset =
                u32::try_from(output.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "local header offset exceeds u32".to_owned(),
                })?;
            local_offsets.push(offset);

            output.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            output.extend_from_slice(&20u16.to_le_bytes());
            output.extend_from_slice(&entry.flags.to_le_bytes());
            output.extend_from_slice(&entry.method.to_le_bytes());
            output.extend_from_slice(&entry.dos_time.to_le_bytes());
            output.extend_from_slice(&entry.dos_date.to_le_bytes());
            output.extend_from_slice(&crc.to_le_bytes());
            output.extend_from_slice(&compressed_size.to_le_bytes());
            output.extend_from_slice(&uncompressed_size.to_le_bytes());
            output.extend_from_slice(&name_len.to_le_bytes());
            output.extend_from_slice(&extra_len.to_le_bytes());
            output.extend_from_slice(name_bytes);
            output.extend_from_slice(&entry.extra);
            output.extend_from_slice(&entry.data);
        }

        let central_offset =
            u32::try_from(output.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                part: "<central-directory>".to_owned(),
                detail: "central directory offset exceeds u32".to_owned(),
            })?;

        for (entry, offset) in self.entries.iter().zip(&local_offsets) {
            let name_bytes = entry.name.as_bytes();
            let name_len =
                u16::try_from(name_bytes.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "entry name exceeds u16 length".to_owned(),
                })?;
            let extra_len =
                u16::try_from(entry.extra.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "extra field exceeds u16 length".to_owned(),
                })?;
            let comment_len = u16::try_from(entry.comment.len()).map_err(|_| {
                OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "entry comment exceeds u16 length".to_owned(),
                }
            })?;
            let data_len =
                u32::try_from(entry.data.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                    part: entry.name.clone(),
                    detail: "entry payload exceeds u32 length".to_owned(),
                })?;
            let compressed_size = entry.compressed_size.unwrap_or(data_len);
            let uncompressed_size = entry.uncompressed_size.unwrap_or(data_len);
            let crc = entry.crc32.unwrap_or_else(|| crc32fast::hash(&entry.data));

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&entry.flags.to_le_bytes());
            central.extend_from_slice(&entry.method.to_le_bytes());
            central.extend_from_slice(&entry.dos_time.to_le_bytes());
            central.extend_from_slice(&entry.dos_date.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&compressed_size.to_le_bytes());
            central.extend_from_slice(&uncompressed_size.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&extra_len.to_le_bytes());
            central.extend_from_slice(&comment_len.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
            central.extend_from_slice(&entry.extra);
            central.extend_from_slice(&entry.comment);
        }

        let central_size =
            u32::try_from(central.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                part: "<central-directory>".to_owned(),
                detail: "central directory size exceeds u32".to_owned(),
            })?;
        let actual_count =
            u16::try_from(self.entries.len()).map_err(|_| OoxmlError::InvalidEntryMetadata {
                part: "<eocd>".to_owned(),
                detail: "entry count exceeds u16".to_owned(),
            })?;
        let count = self.eocd_entry_count.unwrap_or(actual_count);
        let comment_len = u16::try_from(self.archive_comment.len()).map_err(|_| {
            OoxmlError::InvalidEntryMetadata {
                part: "<eocd>".to_owned(),
                detail: "archive comment exceeds u16 length".to_owned(),
            }
        })?;
        output.extend_from_slice(&central);
        output.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&count.to_le_bytes());
        output.extend_from_slice(&count.to_le_bytes());
        output.extend_from_slice(&central_size.to_le_bytes());
        output.extend_from_slice(&central_offset.to_le_bytes());
        output.extend_from_slice(&comment_len.to_le_bytes());
        output.extend_from_slice(&self.archive_comment);
        Ok(output)
    }
}
