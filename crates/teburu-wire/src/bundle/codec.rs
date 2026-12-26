//! Canonical JSON, streaming NDJSON, directory-map, and deterministic ZIP
//! container codecs for `WorkbookBundle`.

use std::io::{BufRead, Write};

use super::dto::{
    BlobDescriptorDto, DocumentStateDto, EdgeRecordDto, NodeRecordDto, PackageEntryDto,
};
use super::error::BundleError;
use super::migrate::deserialize_bundle_json_bytes;
use super::{BundleBlob, WorkbookBundle, validate_sha256_hex};
use crate::base64::decode_with_limits;
use crate::json::{JsonError, write_canonical_exact};
use crate::ndjson::NdjsonReader;
use serde::Serialize;
use serde::de::DeserializeOwned;
use teburu_core::sha256::{Sha256, sha256_hex};

mod canonical_dto;
mod container;

pub(crate) use self::container::{
    decode_directory_map, decode_directory_map_raw, decode_zip_bytes, decode_zip_bytes_raw,
    encode_directory_map, encode_zip_bytes,
};

/// Encodes a slice of serializable records as canonical NDJSON bytes (one
/// canonical JSON record per `\n`-terminated line).
///
/// # Errors
///
/// Returns a [`BundleError`] if canonical serialization fails.
pub fn encode_ndjson_records<T: Serialize>(records: &[T]) -> Result<Vec<u8>, BundleError> {
    let mut writer = BundleNdjsonWriter::new(Vec::new());
    for record in records {
        writer.write_record(record)?;
    }
    Ok(writer.into_inner())
}

/// Decodes typed records from a streaming NDJSON reader.
///
/// # Errors
///
/// Returns a [`BundleError`] on NDJSON framing, JSON syntax, limit, or DTO
/// shape errors.
pub fn decode_ndjson_records<T: DeserializeOwned, R: BufRead>(
    reader: R,
    limits: &crate::ndjson::NdjsonLimits,
    context: &'static str,
) -> Result<Vec<T>, BundleError> {
    let mut reader = BundleNdjsonReader::with_limits(reader, *limits, context);
    let mut records = Vec::new();
    while let Some(record) = reader.read_record()? {
        records.push(record);
    }
    Ok(records)
}

/// Streaming canonical NDJSON writer for bundle records.
#[derive(Debug)]
pub struct BundleNdjsonWriter<W: Write> {
    writer: W,
}

impl<W: Write> BundleNdjsonWriter<W> {
    /// Creates a writer around `writer`.
    pub fn new(writer: W) -> Self {
        Self { writer }
    }

    /// Writes one canonical JSON record followed by `\n`.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_record<T: Serialize + ?Sized>(&mut self, record: &T) -> Result<(), BundleError> {
        write_canonical_exact(record, &mut self.writer).map_err(|source| BundleError::Json {
            context: "write bundle ndjson",
            source,
        })?;
        self.writer
            .write_all(b"\n")
            .map_err(|source| BundleError::Io {
                context: "write bundle ndjson",
                source,
            })
    }

    /// Writes one node record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_node(&mut self, node: &NodeRecordDto) -> Result<(), BundleError> {
        let mut line = Vec::with_capacity(256);
        canonical_dto::push_node_record_canonical(node, &mut line).map_err(|source| {
            BundleError::Json {
                context: "write bundle ndjson",
                source,
            }
        })?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .map_err(|source| BundleError::Io {
                context: "write bundle ndjson",
                source,
            })
    }

    /// Writes one edge record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_edge(&mut self, edge: &EdgeRecordDto) -> Result<(), BundleError> {
        let mut line = Vec::with_capacity(256);
        canonical_dto::push_edge_record_canonical(edge, &mut line).map_err(|source| {
            BundleError::Json {
                context: "write bundle ndjson",
                source,
            }
        })?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .map_err(|source| BundleError::Io {
                context: "write bundle ndjson",
                source,
            })
    }

    /// Writes one package entry record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_package_entry(&mut self, entry: &PackageEntryDto) -> Result<(), BundleError> {
        let mut line = Vec::with_capacity(256);
        canonical_dto::push_package_entry_canonical(entry, &mut line);
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .map_err(|source| BundleError::Io {
                context: "write bundle ndjson",
                source,
            })
    }

    /// Flushes the underlying writer.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if flushing fails.
    pub fn flush(&mut self) -> Result<(), BundleError> {
        self.writer.flush().map_err(|source| BundleError::Io {
            context: "flush bundle ndjson",
            source,
        })
    }

    /// Returns a shared reference to the underlying writer.
    pub fn get_ref(&self) -> &W {
        &self.writer
    }

    /// Returns a mutable reference to the underlying writer.
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// Consumes the writer and returns the underlying writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

/// Streaming NDJSON reader producing typed bundle records.
#[derive(Debug)]
pub struct BundleNdjsonReader<R: BufRead> {
    reader: NdjsonReader<R>,
    context: &'static str,
}

impl<R: BufRead> BundleNdjsonReader<R> {
    /// Creates a reader with default NDJSON limits and a default context.
    pub fn new(reader: R) -> Self {
        Self::with_limits(
            reader,
            crate::ndjson::NdjsonLimits::DEFAULT,
            "bundle.ndjson",
        )
    }

    /// Creates a reader with explicit limits and error context.
    pub fn with_limits(
        reader: R,
        limits: crate::ndjson::NdjsonLimits,
        context: &'static str,
    ) -> Self {
        Self {
            reader: NdjsonReader::with_limits(reader, limits),
            context,
        }
    }

    /// Reads the next typed record, or `Ok(None)` at end of input.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on NDJSON framing, JSON syntax, limit, or DTO
    /// shape errors.
    pub fn read_record<T: DeserializeOwned>(&mut self) -> Result<Option<T>, BundleError> {
        self.reader.read_typed().map_err(|source| match source {
            crate::ndjson::NdjsonError::InvalidJson {
                source: JsonError::Serde(error),
                ..
            } if error.is_data() => BundleError::Json {
                context: self.context,
                source: JsonError::Serde(error),
            },
            other => BundleError::Ndjson {
                context: self.context,
                source: other,
            },
        })
    }

    /// Reads the next node record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on framing, JSON, limit, or DTO shape errors.
    pub fn read_node(&mut self) -> Result<Option<NodeRecordDto>, BundleError> {
        self.read_record()
    }

    /// Reads the next edge record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on framing, JSON, limit, or DTO shape errors.
    pub fn read_edge(&mut self) -> Result<Option<EdgeRecordDto>, BundleError> {
        self.read_record()
    }

    /// Reads the next package entry record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on framing, JSON, limit, or DTO shape errors.
    pub fn read_package_entry(&mut self) -> Result<Option<PackageEntryDto>, BundleError> {
        self.read_record()
    }

    /// Returns a shared reference to the underlying reader.
    pub fn get_ref(&self) -> &NdjsonReader<R> {
        &self.reader
    }

    /// Returns a mutable reference to the underlying reader.
    pub fn get_mut(&mut self) -> &mut NdjsonReader<R> {
        &mut self.reader
    }

    /// Consumes the reader and returns the underlying NDJSON reader.
    pub fn into_inner(self) -> NdjsonReader<R> {
        self.reader
    }
}

fn decode_ndjson_records_limited<T: DeserializeOwned, R: BufRead>(
    reader: R,
    limits: &crate::ndjson::NdjsonLimits,
    max_records: usize,
    limit_name: &'static str,
    context: &'static str,
) -> Result<Vec<T>, BundleError> {
    let mut reader = BundleNdjsonReader::with_limits(reader, *limits, context);
    let mut records = Vec::new();
    while let Some(record) = reader.read_record()? {
        if records.len() >= max_records {
            return Err(BundleError::LimitExceeded {
                limit: limit_name,
                actual: (records.len() as u64).saturating_add(1),
                maximum: max_records as u64,
            });
        }
        records.push(record);
    }
    Ok(records)
}

const HASH_CHUNK_BYTES: usize = 64 * 1024;

pub(crate) fn hash_document_state(document: &DocumentStateDto) -> Result<String, BundleError> {
    let mut hasher = Sha256::new();
    let mut buf = Vec::with_capacity(HASH_CHUNK_BYTES);
    canonical_dto::push_document_state_canonical_chunked(document, &mut buf, |chunk| {
        if !chunk.is_empty() {
            hasher.update(chunk);
            chunk.clear();
        }
    })
    .map_err(|source| BundleError::Json {
        context: "hash bundle json section",
        source,
    })?;
    if !buf.is_empty() {
        hasher.update(&buf);
    }
    Ok(hasher.finalize_hex())
}

pub(crate) fn hash_nodes(records: &[NodeRecordDto]) -> Result<String, BundleError> {
    let mut hasher = Sha256::new();
    let mut buf = Vec::with_capacity(HASH_CHUNK_BYTES);
    for record in records {
        canonical_dto::push_node_record_canonical(record, &mut buf).map_err(|source| {
            BundleError::Json {
                context: "write bundle ndjson",
                source,
            }
        })?;
        buf.push(b'\n');
        if buf.len() >= HASH_CHUNK_BYTES - 1024 {
            hasher.update(&buf);
            buf.clear();
        }
    }
    if !buf.is_empty() {
        hasher.update(&buf);
    }
    Ok(hasher.finalize_hex())
}

pub(crate) fn hash_edges(records: &[EdgeRecordDto]) -> Result<String, BundleError> {
    let mut hasher = Sha256::new();
    let mut buf = Vec::with_capacity(HASH_CHUNK_BYTES);
    for record in records {
        canonical_dto::push_edge_record_canonical(record, &mut buf).map_err(|source| {
            BundleError::Json {
                context: "write bundle ndjson",
                source,
            }
        })?;
        buf.push(b'\n');
        if buf.len() >= HASH_CHUNK_BYTES - 1024 {
            hasher.update(&buf);
            buf.clear();
        }
    }
    if !buf.is_empty() {
        hasher.update(&buf);
    }
    Ok(hasher.finalize_hex())
}

pub(crate) fn hash_package_entries(records: &[PackageEntryDto]) -> Result<String, BundleError> {
    let mut hasher = Sha256::new();
    let mut buf = Vec::with_capacity(HASH_CHUNK_BYTES);
    for record in records {
        canonical_dto::push_package_entry_canonical(record, &mut buf);
        buf.push(b'\n');
        if buf.len() >= HASH_CHUNK_BYTES - 1024 {
            hasher.update(&buf);
            buf.clear();
        }
    }
    if !buf.is_empty() {
        hasher.update(&buf);
    }
    Ok(hasher.finalize_hex())
}

pub(crate) fn hash_blob_descriptors(records: &[BlobDescriptorDto]) -> Result<String, BundleError> {
    let mut hasher = Sha256::new();
    let mut buf = Vec::with_capacity(4096);
    for record in records {
        canonical_dto::push_blob_descriptor_canonical(record, &mut buf);
        buf.push(b'\n');
        if buf.len() >= 3072 {
            hasher.update(&buf);
            buf.clear();
        }
    }
    if !buf.is_empty() {
        hasher.update(&buf);
    }
    Ok(hasher.finalize_hex())
}

pub(crate) fn encode_json_string(
    bundle: &WorkbookBundle,
    limits: &super::BundleLimits,
) -> Result<String, BundleError> {
    let bytes = encode_json_bytes(bundle, limits)?;
    String::from_utf8(bytes).map_err(|error| BundleError::Json {
        context: "encode bundle json",
        source: JsonError::Serialization(format!("non-utf8 canonical JSON: {error}")),
    })
}

pub(crate) fn encode_json_bytes(
    bundle: &WorkbookBundle,
    limits: &super::BundleLimits,
) -> Result<Vec<u8>, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
    let mut bytes = Vec::new();
    canonical_dto::push_bundle_json_canonical(bundle, &mut bytes).map_err(|source| {
        BundleError::Json {
            context: "encode bundle json",
            source,
        }
    })?;
    if bytes.len() > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: bytes.len() as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    Ok(bytes)
}

pub(crate) fn write_json<W: Write + ?Sized>(
    bundle: &WorkbookBundle,
    writer: &mut W,
    limits: &super::BundleLimits,
) -> Result<(), BundleError> {
    let bytes = encode_json_bytes(bundle, limits)?;
    writer.write_all(&bytes).map_err(|source| BundleError::Io {
        context: "write bundle json",
        source,
    })
}

pub(crate) fn decode_json_bytes_raw(
    input: &[u8],
    limits: &super::BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    limits.validate()?;
    if input.len() > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: input.len() as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    let dto = deserialize_bundle_json_bytes(input, &limits.json)?;
    let blobs = decode_embedded_blobs(&dto.blobs, limits)?;
    Ok(WorkbookBundle {
        manifest: dto.manifest,
        package_entries: dto.package_entries,
        nodes: dto.nodes,
        edges: dto.edges,
        blobs,
    })
}

pub(crate) fn decode_json_bytes(
    input: &[u8],
    limits: &super::BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    decode_json_bytes_raw(input, limits)?.finish_decode(limits)
}

fn decode_embedded_blobs(
    records: &[super::dto::BlobRecordDto],
    limits: &super::BundleLimits,
) -> Result<Vec<BundleBlob>, BundleError> {
    if records.len() > limits.max_blobs {
        return Err(BundleError::LimitExceeded {
            limit: "max_blobs",
            actual: records.len() as u64,
            maximum: limits.max_blobs as u64,
        });
    }
    let mut blobs = Vec::with_capacity(records.len());
    let mut previous_sha: Option<&str> = None;
    let mut total: u64 = 0;
    for record in records {
        validate_sha256_hex("blob.sha256", &record.sha256)?;
        if let Some(previous) = previous_sha {
            if previous == record.sha256.as_str() {
                return Err(BundleError::DuplicateBlob {
                    sha256: record.sha256.clone(),
                });
            }
            if previous > record.sha256.as_str() {
                return Err(BundleError::BlobMetadataMismatch {
                    sha256: record.sha256.clone(),
                    reason: "blobs must be sorted strictly ascending by sha256".to_owned(),
                });
            }
        }
        previous_sha = Some(&record.sha256);
        let decoded =
            decode_with_limits(&record.data_base64, &limits.base64).map_err(|source| {
                BundleError::Base64 {
                    context: format!("blob {}", record.sha256),
                    source,
                }
            })?;
        if decoded.len() > limits.max_blob_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_blob_bytes",
                actual: decoded.len() as u64,
                maximum: limits.max_blob_bytes as u64,
            });
        }
        if decoded.len() as u64 != record.size {
            return Err(BundleError::BlobSizeMismatch {
                sha256: record.sha256.clone(),
                expected: record.size,
                actual: decoded.len() as u64,
            });
        }
        total = total.saturating_add(decoded.len() as u64);
        if total > limits.max_total_blob_bytes as u64 {
            return Err(BundleError::LimitExceeded {
                limit: "max_total_blob_bytes",
                actual: total,
                maximum: limits.max_total_blob_bytes as u64,
            });
        }
        let actual = sha256_hex(&decoded);
        if actual != record.sha256 {
            return Err(BundleError::BlobHashMismatch {
                expected: record.sha256.clone(),
                actual,
            });
        }
        blobs.push(BundleBlob {
            sha256: record.sha256.clone(),
            media_type: record.media_type.clone(),
            size: record.size,
            bytes: decoded,
        });
    }
    Ok(blobs)
}
