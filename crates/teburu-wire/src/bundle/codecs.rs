use super::{
    BTreeMap, BundleError, BundleLimits, Limits, Read, RestoredBundle, WorkbookBundle, Write,
    codec, read_limited,
};

impl WorkbookBundle {
    /// Decodes a bundle from JSON text with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any validation or limit failure.
    pub fn from_json_str_with_limits(
        input: &str,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_json_bytes(input.as_bytes(), limits)
    }

    /// Decodes a bundle from single-file JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any validation or limit failure.
    pub fn from_json_bytes(input: &[u8]) -> Result<Self, BundleError> {
        Self::from_json_bytes_with_limits(input, &BundleLimits::default())
    }

    /// Decodes a bundle from single-file JSON bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any validation or limit failure.
    pub fn from_json_bytes_with_limits(
        input: &[u8],
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_json_bytes(input, limits)
    }

    /// Reads a JSON bundle from a caller-provided reader with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on I/O, limit, or validation failure.
    pub fn read_json<R: Read>(reader: R) -> Result<Self, BundleError> {
        Self::read_json_with_limits(reader, &BundleLimits::default())
    }

    /// Reads a JSON bundle from a caller-provided reader with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on I/O, limit, or validation failure.
    pub fn read_json_with_limits<R: Read>(
        reader: R,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        limits.validate()?;
        let bytes = read_limited(reader, limits.max_bundle_bytes)?;
        Self::from_json_bytes_with_limits(&bytes, limits)
    }

    /// Encodes the bundle as the in-memory NDJSON directory layout
    /// (`manifest.json`, `nodes.ndjson`, `edges.ndjson`,
    /// `package_entries.ndjson`, and `blobs/<sha256>`).
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization fails or default limits are
    /// exceeded.
    pub fn to_directory_map(&self) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
        codec::encode_directory_map(self, &BundleLimits::default())
    }

    /// Encodes the NDJSON directory layout with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization fails or limits are exceeded.
    pub fn to_directory_map_with_limits(
        &self,
        limits: &BundleLimits,
    ) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::encode_directory_map(self, limits)
    }

    /// Decodes a bundle from an in-memory NDJSON directory map.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on unsafe/missing/unexpected entries, invalid
    /// tables, integrity failure, or any validation error.
    pub fn from_directory_map(entries: &BTreeMap<String, Vec<u8>>) -> Result<Self, BundleError> {
        Self::from_directory_map_with_limits(entries, &BundleLimits::default())
    }

    /// Decodes a bundle from an in-memory NDJSON directory map with explicit
    /// limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on entry, integrity, limit, or domain failure.
    pub fn from_directory_map_with_limits(
        entries: &BTreeMap<String, Vec<u8>>,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_directory_map(entries, limits)
    }

    /// Encodes the bundle as a deterministic ZIP container.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization/zip writing fails or default
    /// limits are exceeded.
    pub fn to_zip_bytes(&self) -> Result<Vec<u8>, BundleError> {
        codec::encode_zip_bytes(self, &BundleLimits::default())
    }

    /// Encodes the bundle as a deterministic ZIP container with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization/zip writing fails or limits
    /// are exceeded.
    pub fn to_zip_bytes_with_limits(&self, limits: &BundleLimits) -> Result<Vec<u8>, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::encode_zip_bytes(self, limits)
    }

    /// Writes a deterministic ZIP container to a caller-provided writer.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if zip encoding or writing fails.
    pub fn write_zip_bytes<W: Write + ?Sized>(&self, writer: &mut W) -> Result<(), BundleError> {
        let bytes = self.to_zip_bytes()?;
        writer.write_all(&bytes).map_err(|source| BundleError::Io {
            context: "write_zip_bytes",
            source,
        })
    }

    /// Decodes a bundle from deterministic ZIP container bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on malformed/truncated/unsafe archives,
    /// unsupported features (such as encryption), limits, or domain validation.
    pub fn from_zip_bytes(input: &[u8]) -> Result<Self, BundleError> {
        Self::from_zip_bytes_with_limits(input, &BundleLimits::default())
    }

    /// Decodes a bundle from ZIP container bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any archive, integrity, limit, or domain
    /// failure.
    pub fn from_zip_bytes_with_limits(
        input: &[u8],
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_zip_bytes(input, limits)
    }

    /// Restores the bundle into core domain objects.
    ///
    /// For full bundles this returns the restored `Package`, `Workbook`,
    /// `WorkbookDocument`, validated graph node/edge records, and blobs. For
    /// graph-only projections it returns graph records with
    /// `read_only = true` and `package`/`workbook`/`document` set to `None`.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the bundle is inconsistent or cannot be
    /// restored losslessly.
    pub fn restore(&self) -> Result<RestoredBundle, BundleError> {
        let validated =
            self.validate_structure_and_decode(&crate::base64::Base64Limits::DEFAULT, true)?;
        self.restore_validated(validated, None)
    }

    /// Restores the bundle using explicit core document limits instead of the
    /// limits stored in the bundle.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid or restoration fails.
    pub fn restore_with_limits(&self, limits: &Limits) -> Result<RestoredBundle, BundleError> {
        limits
            .validate()
            .map_err(|teburu_core::limits::LimitError::Zero { field }| {
                BundleError::InvalidLimit { field }
            })?;
        let validated =
            self.validate_structure_and_decode(&crate::base64::Base64Limits::DEFAULT, true)?;
        self.restore_validated(validated, Some(limits))
    }

    /// Decodes, validates, and restores a single-file bundle in one pass.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on decode, limit, integrity, or restore
    /// failure.
    pub fn restore_from_bytes(
        input: &[u8],
        format: super::BundleFormat,
        limits: &BundleLimits,
    ) -> Result<RestoredBundle, BundleError> {
        let bundle = match format {
            super::BundleFormat::Json => codec::decode_json_bytes_raw(input, limits)?,
            super::BundleFormat::ZipContainer => codec::decode_zip_bytes_raw(input, limits)?,
        };
        bundle.into_restored(limits)
    }

    /// Decodes, validates, and restores an NDJSON directory map bundle in one
    /// pass.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on entry, limit, integrity, or restore
    /// failure.
    pub fn restore_from_directory_map(
        entries: &BTreeMap<String, Vec<u8>>,
        limits: &BundleLimits,
    ) -> Result<RestoredBundle, BundleError> {
        let bundle = codec::decode_directory_map_raw(entries, limits)?;
        bundle.into_restored(limits)
    }

    pub(crate) fn finish_decode(self, limits: &BundleLimits) -> Result<Self, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        let validated = self.validate_structure_and_decode(&limits.base64, false)?;
        let _ = self.restore_validated(validated, None)?;
        Ok(self)
    }

    fn into_restored(self, limits: &BundleLimits) -> Result<RestoredBundle, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        let validated = self.validate_structure_and_decode(&limits.base64, false)?;
        self.into_restore_validated(validated, None)
    }

    pub(crate) fn check_bundle_limits(&self, limits: &BundleLimits) -> Result<(), BundleError> {
        let check = |limit: &'static str, actual: usize, maximum: usize| {
            if actual > maximum {
                Err(BundleError::LimitExceeded {
                    limit,
                    actual: actual as u64,
                    maximum: maximum as u64,
                })
            } else {
                Ok(())
            }
        };
        check("max_nodes", self.nodes.len(), limits.max_nodes)?;
        check("max_edges", self.edges.len(), limits.max_edges)?;
        check(
            "max_package_entries",
            self.package_entries.len(),
            limits.max_package_entries,
        )?;
        check("max_blobs", self.blobs.len(), limits.max_blobs)?;
        let mut total_blob_bytes: u64 = 0;
        for blob in &self.blobs {
            if blob.bytes.len() > limits.max_blob_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_blob_bytes",
                    actual: blob.bytes.len() as u64,
                    maximum: limits.max_blob_bytes as u64,
                });
            }
            total_blob_bytes = total_blob_bytes.saturating_add(blob.bytes.len() as u64);
            if total_blob_bytes > limits.max_total_blob_bytes as u64 {
                return Err(BundleError::LimitExceeded {
                    limit: "max_total_blob_bytes",
                    actual: total_blob_bytes,
                    maximum: limits.max_total_blob_bytes as u64,
                });
            }
        }
        if self.package_entries.len() > limits.core.max_archive_entries as usize {
            return Err(BundleError::LimitExceeded {
                limit: "max_archive_entries",
                actual: self.package_entries.len() as u64,
                maximum: u64::from(limits.core.max_archive_entries),
            });
        }
        let _ = &limits.max_total_blob_bytes;
        let mut total_part_bytes: u64 = 0;
        for entry in &self.package_entries {
            let Some(blob) = self.blob(&entry.blob) else {
                continue;
            };
            if blob.bytes.len() as u64 > limits.core.max_entry_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_entry_bytes",
                    actual: blob.bytes.len() as u64,
                    maximum: limits.core.max_entry_bytes,
                });
            }
            total_part_bytes = total_part_bytes.saturating_add(blob.bytes.len() as u64);
            if total_part_bytes > limits.core.max_uncompressed_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_uncompressed_bytes",
                    actual: total_part_bytes,
                    maximum: limits.core.max_uncompressed_bytes,
                });
            }
        }
        if let Some(archive_sha) = &self.manifest.original_archive_blob
            && let Some(blob) = self.blob(archive_sha)
            && blob.bytes.len() as u64 > limits.core.max_archive_bytes
        {
            return Err(BundleError::LimitExceeded {
                limit: "max_archive_bytes",
                actual: blob.bytes.len() as u64,
                maximum: limits.core.max_archive_bytes,
            });
        }
        if let Some(document) = &self.manifest.document {
            let mut cells: u64 = 0;
            for sheet in &document.workbook.sheets {
                cells = cells.saturating_add(sheet.cells.len() as u64);
                if cells > limits.core.max_cells {
                    return Err(BundleError::LimitExceeded {
                        limit: "max_cells",
                        actual: cells,
                        maximum: limits.core.max_cells,
                    });
                }
            }
        }
        Ok(())
    }
}
