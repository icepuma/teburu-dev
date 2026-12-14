//! Resource limits for bundle decoding, validation, and restoration.

use teburu_core::limits::{LimitError, Limits};

use super::error::BundleError;
use crate::base64::Base64Limits;
use crate::json::JsonLimits;
use crate::ndjson::NdjsonLimits;

const MIB: usize = 1024 * 1024;

/// Configurable resource limits for bundle import/export.
///
/// The defaults align with the wire codec defaults and `teburu-core`'s
/// [`Limits::default`] so that package parts, blobs, graph records, and the
/// restored workbook are bounded before allocation or expensive conversion.
/// Tests and hosts may lower any limit through the builder methods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleLimits {
    /// Maximum size in bytes of the encoded single-file JSON or ZIP container.
    pub max_bundle_bytes: usize,
    /// Maximum number of entries in a ZIP container.
    pub max_zip_entries: usize,
    /// Maximum total uncompressed bytes read from a ZIP container.
    pub max_zip_uncompressed_bytes: u64,
    /// Maximum number of graph node records.
    pub max_nodes: usize,
    /// Maximum number of graph edge records.
    pub max_edges: usize,
    /// Maximum number of `package_entries` records.
    pub max_package_entries: usize,
    /// Maximum number of unique blobs.
    pub max_blobs: usize,
    /// Maximum byte length of one blob.
    pub max_blob_bytes: usize,
    /// Maximum total byte length of all unique blobs.
    pub max_total_blob_bytes: usize,
    /// Limits for JSON parsing per document/line.
    pub json: JsonLimits,
    /// Limits for NDJSON line/table parsing.
    pub ndjson: NdjsonLimits,
    /// Limits for Base64 decoding (embedded blobs and metadata bytes).
    pub base64: Base64Limits,
    /// Core limits applied to archives, package parts, cells, and the restored
    /// document.
    pub core: Limits,
}

impl BundleLimits {
    /// Returns the default bundle limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates that every configured limit is greater than zero.
    ///
    /// # Errors
    ///
    /// Returns [`BundleError::InvalidLimit`] for the first zero-valued limit.
    pub fn validate(&self) -> Result<(), BundleError> {
        let checks: [(&'static str, u64); 13] = [
            ("max_bundle_bytes", self.max_bundle_bytes as u64),
            ("max_zip_entries", self.max_zip_entries as u64),
            (
                "max_zip_uncompressed_bytes",
                self.max_zip_uncompressed_bytes,
            ),
            ("max_nodes", self.max_nodes as u64),
            ("max_edges", self.max_edges as u64),
            ("max_package_entries", self.max_package_entries as u64),
            ("max_blobs", self.max_blobs as u64),
            ("max_blob_bytes", self.max_blob_bytes as u64),
            ("max_total_blob_bytes", self.max_total_blob_bytes as u64),
            ("json.max_input_bytes", self.json.max_input_bytes as u64),
            ("json.max_depth", self.json.max_depth as u64),
            ("ndjson.max_line_bytes", self.ndjson.max_line_bytes as u64),
            (
                "base64.max_decoded_bytes",
                self.base64.max_decoded_bytes as u64,
            ),
        ];
        for (field, value) in checks {
            if value == 0 {
                return Err(BundleError::InvalidLimit { field });
            }
        }
        if self.base64.max_encoded_bytes == 0 {
            return Err(BundleError::InvalidLimit {
                field: "base64.max_encoded_bytes",
            });
        }
        if self.ndjson.json.max_input_bytes == 0 {
            return Err(BundleError::InvalidLimit {
                field: "ndjson.json.max_input_bytes",
            });
        }
        if self.ndjson.json.max_depth == 0 {
            return Err(BundleError::InvalidLimit {
                field: "ndjson.json.max_depth",
            });
        }
        self.core
            .validate()
            .map_err(|LimitError::Zero { field }| BundleError::InvalidLimit { field })?;
        Ok(())
    }

    /// Sets [`Self::max_bundle_bytes`].
    #[must_use]
    pub const fn with_max_bundle_bytes(mut self, value: usize) -> Self {
        self.max_bundle_bytes = value;
        self
    }

    /// Sets [`Self::max_zip_entries`].
    #[must_use]
    pub const fn with_max_zip_entries(mut self, value: usize) -> Self {
        self.max_zip_entries = value;
        self
    }

    /// Sets [`Self::max_zip_uncompressed_bytes`].
    #[must_use]
    pub const fn with_max_zip_uncompressed_bytes(mut self, value: u64) -> Self {
        self.max_zip_uncompressed_bytes = value;
        self
    }

    /// Sets [`Self::max_nodes`].
    #[must_use]
    pub const fn with_max_nodes(mut self, value: usize) -> Self {
        self.max_nodes = value;
        self
    }

    /// Sets [`Self::max_edges`].
    #[must_use]
    pub const fn with_max_edges(mut self, value: usize) -> Self {
        self.max_edges = value;
        self
    }

    /// Sets [`Self::max_package_entries`].
    #[must_use]
    pub const fn with_max_package_entries(mut self, value: usize) -> Self {
        self.max_package_entries = value;
        self
    }

    /// Sets [`Self::max_blobs`].
    #[must_use]
    pub const fn with_max_blobs(mut self, value: usize) -> Self {
        self.max_blobs = value;
        self
    }

    /// Sets [`Self::max_blob_bytes`].
    #[must_use]
    pub const fn with_max_blob_bytes(mut self, value: usize) -> Self {
        self.max_blob_bytes = value;
        self
    }

    /// Sets [`Self::max_total_blob_bytes`].
    #[must_use]
    pub const fn with_max_total_blob_bytes(mut self, value: usize) -> Self {
        self.max_total_blob_bytes = value;
        self
    }

    /// Sets [`Self::json`].
    #[must_use]
    pub const fn with_json_limits(mut self, limits: JsonLimits) -> Self {
        self.json = limits;
        self
    }

    /// Sets [`Self::ndjson`].
    #[must_use]
    pub const fn with_ndjson_limits(mut self, limits: NdjsonLimits) -> Self {
        self.ndjson = limits;
        self
    }

    /// Sets [`Self::base64`].
    #[must_use]
    pub const fn with_base64_limits(mut self, limits: Base64Limits) -> Self {
        self.base64 = limits;
        self
    }

    /// Sets [`Self::core`].
    #[must_use]
    pub fn with_core_limits(mut self, limits: Limits) -> Self {
        self.core = limits;
        self
    }
}

impl Default for BundleLimits {
    fn default() -> Self {
        Self {
            max_bundle_bytes: 256 * MIB,
            max_zip_entries: 65_536,
            max_zip_uncompressed_bytes: 512 * MIB as u64,
            max_nodes: 4_000_000,
            max_edges: 8_000_000,
            max_package_entries: 16_384,
            max_blobs: 16_385,
            max_blob_bytes: 256 * MIB,
            max_total_blob_bytes: 768 * MIB,
            json: JsonLimits::DEFAULT,
            ndjson: NdjsonLimits::DEFAULT,
            base64: Base64Limits::DEFAULT,
            core: Limits::default(),
        }
    }
}
