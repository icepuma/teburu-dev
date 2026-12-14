//! Canonical JSON, streaming NDJSON, directory-map, and deterministic ZIP
//! container codecs for `WorkbookBundle`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Cursor, Read, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;
use teburu_core::sha256::sha256_hex;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System, ZipArchive, ZipWriter};

use self::codec_support::validate_zip_entry_limit;
use super::dto::{
    BlobRecordDto, BundleJsonDto, BundleManifestDto, EdgeRecordDto, NodeRecordDto, PackageEntryDto,
};
use super::error::BundleError;
use super::migrate::migrate_manifest_to_current;
use super::{BundleBlob, WorkbookBundle, validate_sha256_hex};
use crate::base64::{decode_with_limits, encode};
use crate::json::{JsonError, parse_bytes, to_canonical_string_exact, write_canonical_exact};
use crate::ndjson::NdjsonReader;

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
        self.write_record(node)
    }

    /// Writes one edge record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_edge(&mut self, edge: &EdgeRecordDto) -> Result<(), BundleError> {
        self.write_record(edge)
    }

    /// Writes one package entry record.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_package_entry(&mut self, entry: &PackageEntryDto) -> Result<(), BundleError> {
        self.write_record(entry)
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
        let value = self
            .reader
            .read_value()
            .map_err(|source| BundleError::Ndjson {
                context: self.context,
                source,
            })?;
        match value {
            None => Ok(None),
            Some(value) => {
                serde_json::from_value(value)
                    .map(Some)
                    .map_err(|error| BundleError::Json {
                        context: self.context,
                        source: JsonError::Serde(error),
                    })
            }
        }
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

pub(crate) fn json_section_hash<T: Serialize + ?Sized>(value: &T) -> Result<String, BundleError> {
    let mut bytes = Vec::new();
    write_canonical_exact(value, &mut bytes).map_err(|source| BundleError::Json {
        context: "hash bundle json section",
        source,
    })?;
    Ok(sha256_hex(&bytes))
}

pub(crate) fn ndjson_section_hash<T: Serialize>(records: &[T]) -> Result<String, BundleError> {
    let bytes = encode_ndjson_records(records)?;
    Ok(sha256_hex(&bytes))
}

fn bundle_to_json_dto(bundle: &WorkbookBundle) -> BundleJsonDto {
    let blobs = bundle
        .blobs
        .iter()
        .map(|blob| BlobRecordDto {
            sha256: blob.sha256.clone(),
            size: blob.size,
            media_type: blob.media_type.clone(),
            data_base64: encode(&blob.bytes),
        })
        .collect();
    BundleJsonDto {
        manifest: bundle.manifest.clone(),
        package_entries: bundle.package_entries.clone(),
        nodes: bundle.nodes.clone(),
        edges: bundle.edges.clone(),
        blobs,
    }
}

pub(crate) fn encode_json_string(
    bundle: &WorkbookBundle,
    limits: &super::BundleLimits,
) -> Result<String, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
    let dto = bundle_to_json_dto(bundle);
    let text = to_canonical_string_exact(&dto).map_err(|source| BundleError::Json {
        context: "encode bundle json",
        source,
    })?;
    if text.len() > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: text.len() as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    Ok(text)
}

pub(crate) fn encode_json_bytes(
    bundle: &WorkbookBundle,
    limits: &super::BundleLimits,
) -> Result<Vec<u8>, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
    let dto = bundle_to_json_dto(bundle);
    let mut bytes = Vec::new();
    write_canonical_exact(&dto, &mut bytes).map_err(|source| BundleError::Json {
        context: "encode bundle json",
        source,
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

pub(crate) fn decode_json_bytes(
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
    let mut value = parse_bytes(input, &limits.json).map_err(|source| BundleError::Json {
        context: "parse bundle json",
        source,
    })?;
    let Some(object) = value.as_object_mut() else {
        return Err(BundleError::invalid_field(
            "bundle_json",
            "root",
            "bundle JSON root must be an object",
        ));
    };
    let Some(manifest_value) = object.remove("manifest") else {
        return Err(BundleError::MalformedManifest {
            reason: "bundle JSON is missing manifest".to_owned(),
        });
    };
    let manifest_value = migrate_manifest_to_current(manifest_value)?;
    object.insert("manifest".to_owned(), manifest_value);
    let dto: BundleJsonDto = serde_json::from_value(value).map_err(|error| BundleError::Json {
        context: "deserialize bundle json",
        source: JsonError::Serde(error),
    })?;
    let blobs = decode_embedded_blobs(&dto.blobs, limits)?;
    let bundle = WorkbookBundle {
        manifest: dto.manifest,
        package_entries: dto.package_entries,
        nodes: dto.nodes,
        edges: dto.edges,
        blobs,
    };
    bundle.finish_decode(limits)
}

fn decode_embedded_blobs(
    records: &[BlobRecordDto],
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
        let actual = sha256_hex(&decoded);
        if actual != record.sha256 {
            return Err(BundleError::BlobHashMismatch {
                expected: record.sha256.clone(),
                actual,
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
        blobs.push(BundleBlob {
            sha256: record.sha256.clone(),
            media_type: record.media_type.clone(),
            size: record.size,
            bytes: decoded,
        });
    }
    Ok(blobs)
}

pub(crate) fn encode_directory_map(
    bundle: &WorkbookBundle,
    limits: &super::BundleLimits,
) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
    let manifest_json =
        to_canonical_string_exact(&bundle.manifest).map_err(|source| BundleError::Json {
            context: "encode manifest.json",
            source,
        })?;
    let mut map = BTreeMap::new();
    map.insert("manifest.json".to_owned(), manifest_json.into_bytes());
    map.insert(
        "nodes.ndjson".to_owned(),
        encode_ndjson_records(&bundle.nodes)?,
    );
    map.insert(
        "edges.ndjson".to_owned(),
        encode_ndjson_records(&bundle.edges)?,
    );
    map.insert(
        "package_entries.ndjson".to_owned(),
        encode_ndjson_records(&bundle.package_entries)?,
    );
    for blob in &bundle.blobs {
        map.insert(format!("blobs/{}", blob.sha256), blob.bytes.clone());
    }
    Ok(map)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EntryName {
    Manifest,
    Nodes,
    Edges,
    PackageEntries,
    Blob(String),
}

fn validate_safe_entry_name(name: &str) -> Result<(), BundleError> {
    let unsafe_name = name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(char::is_control)
        || name
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if unsafe_name {
        Err(BundleError::InvalidEntryPath {
            entry: name.to_owned(),
        })
    } else {
        Ok(())
    }
}

fn classify_entry_name(name: &str) -> Result<EntryName, BundleError> {
    validate_safe_entry_name(name)?;
    match name {
        "manifest.json" => Ok(EntryName::Manifest),
        "nodes.ndjson" => Ok(EntryName::Nodes),
        "edges.ndjson" => Ok(EntryName::Edges),
        "package_entries.ndjson" => Ok(EntryName::PackageEntries),
        _ => {
            if let Some(rest) = name.strip_prefix("blobs/") {
                if rest.contains('/') || rest.len() != 64 {
                    return Err(BundleError::InvalidEntryPath {
                        entry: name.to_owned(),
                    });
                }
                validate_sha256_hex("blobs entry", rest)?;
                Ok(EntryName::Blob(rest.to_owned()))
            } else {
                Err(BundleError::UnexpectedEntry {
                    entry: name.to_owned(),
                })
            }
        }
    }
}

fn decode_directory_entries(
    entries: &BTreeMap<String, Vec<u8>>,
    limits: &super::BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    limits.validate()?;
    if entries.len() > limits.max_zip_entries {
        return Err(BundleError::LimitExceeded {
            limit: "max_zip_entries",
            actual: entries.len() as u64,
            maximum: limits.max_zip_entries as u64,
        });
    }
    let mut blob_keys: BTreeSet<String> = BTreeSet::new();
    for name in entries.keys() {
        if let EntryName::Blob(sha) = classify_entry_name(name)? {
            blob_keys.insert(sha);
        }
    }
    let manifest_bytes = entries
        .get("manifest.json")
        .ok_or_else(|| BundleError::MissingEntry {
            entry: "manifest.json".to_owned(),
        })?;
    if manifest_bytes.len() > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: manifest_bytes.len() as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    let manifest_value =
        parse_bytes(manifest_bytes, &limits.json).map_err(|source| BundleError::Json {
            context: "parse manifest.json",
            source,
        })?;
    let manifest_value = migrate_manifest_to_current(manifest_value)?;
    let manifest: BundleManifestDto =
        serde_json::from_value(manifest_value).map_err(|error| BundleError::Json {
            context: "deserialize manifest.json",
            source: JsonError::Serde(error),
        })?;

    let nodes_bytes = entries
        .get("nodes.ndjson")
        .ok_or_else(|| BundleError::MissingEntry {
            entry: "nodes.ndjson".to_owned(),
        })?;
    let edges_bytes = entries
        .get("edges.ndjson")
        .ok_or_else(|| BundleError::MissingEntry {
            entry: "edges.ndjson".to_owned(),
        })?;
    let package_entries_bytes =
        entries
            .get("package_entries.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "package_entries.ndjson".to_owned(),
            })?;
    let nodes: Vec<NodeRecordDto> = decode_ndjson_records(
        Cursor::new(nodes_bytes.as_slice()),
        &limits.ndjson,
        "nodes.ndjson",
    )?;
    let edges: Vec<EdgeRecordDto> = decode_ndjson_records(
        Cursor::new(edges_bytes.as_slice()),
        &limits.ndjson,
        "edges.ndjson",
    )?;
    let package_entries: Vec<PackageEntryDto> = decode_ndjson_records(
        Cursor::new(package_entries_bytes.as_slice()),
        &limits.ndjson,
        "package_entries.ndjson",
    )?;

    let mut blobs = Vec::new();
    if matches!(manifest.kind, super::BundleKindDto::GraphOnly) {
        if let Some(extra) = blob_keys.iter().next() {
            return Err(BundleError::UnexpectedEntry {
                entry: format!("blobs/{extra}"),
            });
        }
    } else {
        let mut expected = BTreeSet::new();
        for descriptor in &manifest.blob_descriptors {
            validate_sha256_hex("manifest.blob_descriptors.sha256", &descriptor.sha256)?;
            if !expected.insert(descriptor.sha256.clone()) {
                return Err(BundleError::DuplicateBlob {
                    sha256: descriptor.sha256.clone(),
                });
            }
            let path = format!("blobs/{}", descriptor.sha256);
            let Some(bytes) = entries.get(&path) else {
                return Err(BundleError::MissingEntry { entry: path });
            };
            if bytes.len() as u64 != descriptor.size {
                return Err(BundleError::BlobSizeMismatch {
                    sha256: descriptor.sha256.clone(),
                    expected: descriptor.size,
                    actual: bytes.len() as u64,
                });
            }
            let actual = sha256_hex(bytes);
            if actual != descriptor.sha256 {
                return Err(BundleError::BlobHashMismatch {
                    expected: descriptor.sha256.clone(),
                    actual,
                });
            }
            blobs.push(BundleBlob {
                sha256: descriptor.sha256.clone(),
                media_type: descriptor.media_type.clone(),
                size: descriptor.size,
                bytes: bytes.clone(),
            });
        }
        if let Some(extra) = blob_keys.difference(&expected).next() {
            return Err(BundleError::UnexpectedEntry {
                entry: format!("blobs/{extra}"),
            });
        }
    }

    let bundle = WorkbookBundle {
        manifest,
        package_entries,
        nodes,
        edges,
        blobs,
    };
    bundle.finish_decode(limits)
}

pub(crate) fn decode_directory_map(
    entries: &BTreeMap<String, Vec<u8>>,
    limits: &super::BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    decode_directory_entries(entries, limits)
}

pub(crate) fn encode_zip_bytes(
    bundle: &WorkbookBundle,
    limits: &super::BundleLimits,
) -> Result<Vec<u8>, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
    let map = encode_directory_map(bundle, limits)?;
    let fixed_time =
        DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).map_err(|error| BundleError::Zip {
            context: "fixed zip timestamp",
            reason: error.to_string(),
        })?;
    let text_options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(fixed_time)
        .unix_permissions(0o644)
        .system(System::Unix);
    let blob_options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(fixed_time)
        .unix_permissions(0o644)
        .system(System::Unix);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for name in [
        "manifest.json",
        "nodes.ndjson",
        "edges.ndjson",
        "package_entries.ndjson",
    ] {
        let bytes = map.get(name).ok_or_else(|| BundleError::CorruptContainer {
            reason: format!("internal error: missing encoded entry {name}"),
        })?;
        writer
            .start_file(name, text_options)
            .map_err(|error| BundleError::Zip {
                context: "write bundle zip header",
                reason: error.to_string(),
            })?;
        writer.write_all(bytes).map_err(|source| BundleError::Io {
            context: "write bundle zip text entry",
            source,
        })?;
    }
    for blob in &bundle.blobs {
        let name = format!("blobs/{}", blob.sha256);
        writer
            .start_file(name, blob_options)
            .map_err(|error| BundleError::Zip {
                context: "write bundle zip blob header",
                reason: error.to_string(),
            })?;
        writer
            .write_all(&blob.bytes)
            .map_err(|source| BundleError::Io {
                context: "write bundle zip blob entry",
                source,
            })?;
    }
    let cursor = writer.finish().map_err(|error| BundleError::Zip {
        context: "finish bundle zip",
        reason: error.to_string(),
    })?;
    let bytes = cursor.into_inner();
    if bytes.len() > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: bytes.len() as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    Ok(bytes)
}

pub(crate) fn decode_zip_bytes(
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
    let mut archive = ZipArchive::new(Cursor::new(input)).map_err(|error| BundleError::Zip {
        context: "open bundle zip",
        reason: error.to_string(),
    })?;
    if archive.has_duplicate_names() {
        return Err(BundleError::DuplicateEntry {
            entry: "<duplicate zip entry>".to_owned(),
        });
    }
    let len = archive.len();
    if len > limits.max_zip_entries {
        return Err(BundleError::LimitExceeded {
            limit: "max_zip_entries",
            actual: len as u64,
            maximum: limits.max_zip_entries as u64,
        });
    }
    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total_uncompressed: u64 = 0;
    for index in 0..len {
        let mut file = archive.by_index(index).map_err(|error| BundleError::Zip {
            context: "read bundle zip entry",
            reason: error.to_string(),
        })?;
        let raw_name = file.name_raw().to_vec();
        let name = String::from_utf8(raw_name).map_err(|_| BundleError::InvalidEntryPath {
            entry: "<non-utf8>".to_owned(),
        })?;
        let kind = classify_entry_name(&name)?;
        if file.encrypted() {
            return Err(BundleError::Zip {
                context: "read bundle zip entry",
                reason: format!("encrypted entry {name:?} is not supported"),
            });
        }
        if file.is_dir() {
            return Err(BundleError::UnexpectedEntry { entry: name });
        }
        let declared = file.size();
        let is_blob = matches!(kind, EntryName::Blob(_));
        validate_zip_entry_limit(
            declared,
            if is_blob {
                "max_blob_bytes"
            } else {
                "max_bundle_bytes"
            },
            if is_blob {
                limits.max_blob_bytes as u64
            } else {
                limits.max_bundle_bytes as u64
            },
        )?;
        total_uncompressed = total_uncompressed.saturating_add(declared);
        if total_uncompressed > limits.max_zip_uncompressed_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_zip_uncompressed_bytes",
                actual: total_uncompressed,
                maximum: limits.max_zip_uncompressed_bytes,
            });
        }
        let max_read = if is_blob {
            limits.max_blob_bytes as u64
        } else {
            limits.max_bundle_bytes as u64
        };
        let mut bytes = Vec::new();
        file.by_ref()
            .take(max_read.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|source| BundleError::Zip {
                context: "read bundle zip entry",
                reason: source.to_string(),
            })?;
        if bytes.len() as u64 > max_read {
            return Err(BundleError::LimitExceeded {
                limit: if is_blob {
                    "max_blob_bytes"
                } else {
                    "max_bundle_bytes"
                },
                actual: max_read.saturating_add(1),
                maximum: max_read,
            });
        }
        if bytes.len() as u64 != declared {
            return Err(BundleError::CorruptContainer {
                reason: format!(
                    "entry {name:?} size mismatch: declared {declared}, read {}",
                    bytes.len()
                ),
            });
        }
        if entries.insert(name.clone(), bytes).is_some() {
            return Err(BundleError::DuplicateEntry { entry: name });
        }
    }
    decode_directory_entries(&entries, limits)
}

/// Internal helper module kept private to codec.
mod codec_support {
    use super::BundleError;

    pub(super) fn validate_zip_entry_limit(
        declared: u64,
        limit: &'static str,
        maximum: u64,
    ) -> Result<(), BundleError> {
        if declared > maximum {
            Err(BundleError::LimitExceeded {
                limit,
                actual: declared,
                maximum,
            })
        } else {
            Ok(())
        }
    }
}
