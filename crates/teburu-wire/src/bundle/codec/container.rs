//! Directory-map and deterministic ZIP container codecs for `WorkbookBundle`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};

use teburu_core::sha256::sha256_hex;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System, ZipArchive, ZipWriter};

use super::super::dto::{EdgeRecordDto, NodeRecordDto, PackageEntryDto};
use super::super::error::BundleError;
use super::super::migrate::deserialize_manifest_bytes;
use super::super::{BundleBlob, BundleKindDto, BundleLimits, WorkbookBundle, validate_sha256_hex};
use super::{BundleNdjsonWriter, decode_ndjson_records_limited, encode_ndjson_records};
use crate::json::{to_canonical_string_exact, write_canonical_exact};

pub(crate) fn encode_directory_map(
    bundle: &WorkbookBundle,
    limits: &BundleLimits,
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

fn decode_directory_entries_inner(
    entries: &BTreeMap<String, Vec<u8>>,
    mut owned_entries: Option<&mut BTreeMap<String, Vec<u8>>>,
    limits: &BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    limits.validate()?;
    let active_entries = owned_entries.as_deref().unwrap_or(entries);
    if active_entries.len() > limits.max_zip_entries {
        return Err(BundleError::LimitExceeded {
            limit: "max_zip_entries",
            actual: active_entries.len() as u64,
            maximum: limits.max_zip_entries as u64,
        });
    }
    let mut blob_keys: BTreeSet<String> = BTreeSet::new();
    for name in active_entries.keys() {
        if let EntryName::Blob(sha) = classify_entry_name(name)? {
            blob_keys.insert(sha);
        }
    }
    let check_entry_size = |name: &str, bytes: &[u8]| -> Result<(), BundleError> {
        if bytes.len() > limits.max_bundle_bytes {
            let _ = name;
            return Err(BundleError::LimitExceeded {
                limit: "max_bundle_bytes",
                actual: bytes.len() as u64,
                maximum: limits.max_bundle_bytes as u64,
            });
        }
        Ok(())
    };
    let manifest_bytes =
        active_entries
            .get("manifest.json")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "manifest.json".to_owned(),
            })?;
    check_entry_size("manifest.json", manifest_bytes)?;
    let manifest = deserialize_manifest_bytes(manifest_bytes, &limits.json)?;

    let nodes_bytes =
        active_entries
            .get("nodes.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "nodes.ndjson".to_owned(),
            })?;
    check_entry_size("nodes.ndjson", nodes_bytes)?;
    let edges_bytes =
        active_entries
            .get("edges.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "edges.ndjson".to_owned(),
            })?;
    check_entry_size("edges.ndjson", edges_bytes)?;
    let package_entries_bytes = active_entries
        .get("package_entries.ndjson")
        .ok_or_else(|| BundleError::MissingEntry {
            entry: "package_entries.ndjson".to_owned(),
        })?;
    check_entry_size("package_entries.ndjson", package_entries_bytes)?;
    let nodes: Vec<NodeRecordDto> = decode_ndjson_records_limited(
        Cursor::new(nodes_bytes.as_slice()),
        &limits.ndjson,
        limits.max_nodes,
        "max_nodes",
        "nodes.ndjson",
    )?;
    let edges: Vec<EdgeRecordDto> = decode_ndjson_records_limited(
        Cursor::new(edges_bytes.as_slice()),
        &limits.ndjson,
        limits.max_edges,
        "max_edges",
        "edges.ndjson",
    )?;
    let package_entries: Vec<PackageEntryDto> = decode_ndjson_records_limited(
        Cursor::new(package_entries_bytes.as_slice()),
        &limits.ndjson,
        limits.max_package_entries,
        "max_package_entries",
        "package_entries.ndjson",
    )?;

    let mut blobs = Vec::new();
    if matches!(manifest.kind, BundleKindDto::GraphOnly) {
        if let Some(extra) = blob_keys.iter().next() {
            return Err(BundleError::UnexpectedEntry {
                entry: format!("blobs/{extra}"),
            });
        }
    } else {
        if blob_keys.len() > limits.max_blobs {
            return Err(BundleError::LimitExceeded {
                limit: "max_blobs",
                actual: blob_keys.len() as u64,
                maximum: limits.max_blobs as u64,
            });
        }
        if manifest.blob_descriptors.len() > limits.max_blobs {
            return Err(BundleError::LimitExceeded {
                limit: "max_blobs",
                actual: manifest.blob_descriptors.len() as u64,
                maximum: limits.max_blobs as u64,
            });
        }
        let mut expected = BTreeSet::new();
        let mut previous_sha: Option<&str> = None;
        let mut total_blob_bytes: u64 = 0;
        blobs.reserve(manifest.blob_descriptors.len());
        for descriptor in &manifest.blob_descriptors {
            validate_sha256_hex("manifest.blob_descriptors.sha256", &descriptor.sha256)?;
            if let Some(previous) = previous_sha {
                if previous == descriptor.sha256.as_str() {
                    return Err(BundleError::DuplicateBlob {
                        sha256: descriptor.sha256.clone(),
                    });
                }
                if previous > descriptor.sha256.as_str() {
                    return Err(BundleError::BlobMetadataMismatch {
                        sha256: descriptor.sha256.clone(),
                        reason: "blob descriptors must be sorted strictly ascending by sha256"
                            .to_owned(),
                    });
                }
            }
            previous_sha = Some(&descriptor.sha256);
            expected.insert(descriptor.sha256.clone());
            let path = format!("blobs/{}", descriptor.sha256);
            let bytes = if let Some(map) = owned_entries.as_deref_mut() {
                map.remove(&path)
                    .ok_or(BundleError::MissingEntry { entry: path })?
            } else {
                entries
                    .get(&path)
                    .cloned()
                    .ok_or(BundleError::MissingEntry { entry: path })?
            };
            if bytes.len() > limits.max_blob_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_blob_bytes",
                    actual: bytes.len() as u64,
                    maximum: limits.max_blob_bytes as u64,
                });
            }
            if bytes.len() as u64 != descriptor.size {
                return Err(BundleError::BlobSizeMismatch {
                    sha256: descriptor.sha256.clone(),
                    expected: descriptor.size,
                    actual: bytes.len() as u64,
                });
            }
            total_blob_bytes = total_blob_bytes.saturating_add(bytes.len() as u64);
            if total_blob_bytes > limits.max_total_blob_bytes as u64 {
                return Err(BundleError::LimitExceeded {
                    limit: "max_total_blob_bytes",
                    actual: total_blob_bytes,
                    maximum: limits.max_total_blob_bytes as u64,
                });
            }
            let actual = sha256_hex(&bytes);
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
                bytes,
            });
        }
        if let Some(extra) = blob_keys.difference(&expected).next() {
            return Err(BundleError::UnexpectedEntry {
                entry: format!("blobs/{extra}"),
            });
        }
    }

    Ok(WorkbookBundle {
        manifest,
        package_entries,
        nodes,
        edges,
        blobs,
    })
}

pub(crate) fn decode_directory_map_raw(
    entries: &BTreeMap<String, Vec<u8>>,
    limits: &BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    decode_directory_entries_inner(entries, None, limits)
}

pub(crate) fn decode_directory_map(
    entries: &BTreeMap<String, Vec<u8>>,
    limits: &BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    decode_directory_map_raw(entries, limits)?.finish_decode(limits)
}

pub(crate) fn encode_zip_bytes(
    bundle: &WorkbookBundle,
    limits: &BundleLimits,
) -> Result<Vec<u8>, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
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
    let mut scratch = Vec::new();
    writer
        .start_file("manifest.json", text_options)
        .map_err(|error| BundleError::Zip {
            context: "write bundle zip header",
            reason: error.to_string(),
        })?;
    write_canonical_exact(&bundle.manifest, &mut scratch).map_err(|source| BundleError::Json {
        context: "encode manifest.json",
        source,
    })?;
    writer
        .write_all(&scratch)
        .map_err(|source| BundleError::Io {
            context: "write bundle zip text entry",
            source,
        })?;
    writer
        .start_file("nodes.ndjson", text_options)
        .map_err(|error| BundleError::Zip {
            context: "write bundle zip header",
            reason: error.to_string(),
        })?;
    scratch.clear();
    {
        let mut ndjson = BundleNdjsonWriter::new(&mut scratch);
        for node in &bundle.nodes {
            ndjson.write_record(node)?;
        }
    }
    writer
        .write_all(&scratch)
        .map_err(|source| BundleError::Io {
            context: "write bundle zip text entry",
            source,
        })?;
    writer
        .start_file("edges.ndjson", text_options)
        .map_err(|error| BundleError::Zip {
            context: "write bundle zip header",
            reason: error.to_string(),
        })?;
    scratch.clear();
    {
        let mut ndjson = BundleNdjsonWriter::new(&mut scratch);
        for edge in &bundle.edges {
            ndjson.write_record(edge)?;
        }
    }
    writer
        .write_all(&scratch)
        .map_err(|source| BundleError::Io {
            context: "write bundle zip text entry",
            source,
        })?;
    writer
        .start_file("package_entries.ndjson", text_options)
        .map_err(|error| BundleError::Zip {
            context: "write bundle zip header",
            reason: error.to_string(),
        })?;
    scratch.clear();
    {
        let mut ndjson = BundleNdjsonWriter::new(&mut scratch);
        for entry in &bundle.package_entries {
            ndjson.write_record(entry)?;
        }
    }
    writer
        .write_all(&scratch)
        .map_err(|source| BundleError::Io {
            context: "write bundle zip text entry",
            source,
        })?;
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

pub(crate) fn decode_zip_bytes_raw(
    input: &[u8],
    limits: &BundleLimits,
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
    let mut blob_count: usize = 0;
    let mut total_blob_bytes: u64 = 0;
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
        if is_blob {
            blob_count = blob_count.saturating_add(1);
            if blob_count > limits.max_blobs {
                return Err(BundleError::LimitExceeded {
                    limit: "max_blobs",
                    actual: blob_count as u64,
                    maximum: limits.max_blobs as u64,
                });
            }
        }
        codec_support::validate_zip_entry_limit(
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
        if is_blob {
            total_blob_bytes = total_blob_bytes.saturating_add(declared);
            if total_blob_bytes > limits.max_total_blob_bytes as u64 {
                return Err(BundleError::LimitExceeded {
                    limit: "max_total_blob_bytes",
                    actual: total_blob_bytes,
                    maximum: limits.max_total_blob_bytes as u64,
                });
            }
        }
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
    let empty = BTreeMap::new();
    decode_directory_entries_inner(&empty, Some(&mut entries), limits)
}

pub(crate) fn decode_zip_bytes(
    input: &[u8],
    limits: &BundleLimits,
) -> Result<WorkbookBundle, BundleError> {
    decode_zip_bytes_raw(input, limits)?.finish_decode(limits)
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
