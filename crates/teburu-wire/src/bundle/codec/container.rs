//! Directory-map and deterministic ZIP container codecs for `WorkbookBundle`.

mod zip_reader;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write};

use teburu_core::sha256::sha256_hex;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System, ZipArchive, ZipWriter};

use self::zip_reader::{ZipReadBudget, decode_zip_ndjson_entry, read_zip_entry_exact};
use super::super::dto::{EdgeRecordDto, NodeRecordDto, PackageEntryDto};
use super::super::error::BundleError;
use super::super::migrate::deserialize_manifest_bytes;
use super::super::{BundleBlob, BundleKindDto, BundleLimits, WorkbookBundle, validate_sha256_hex};
use super::canonical_dto::{
    push_edge_record_canonical, push_manifest_canonical, push_node_record_canonical,
    push_package_entry_canonical,
};
use super::decode_ndjson_records_limited;

fn encode_nodes_ndjson(nodes: &[NodeRecordDto], out: &mut Vec<u8>) -> Result<(), BundleError> {
    out.reserve(nodes.len().saturating_mul(240));
    for node in nodes {
        push_node_record_canonical(node, out).map_err(|source| BundleError::Json {
            context: "write bundle ndjson",
            source,
        })?;
        out.push(b'\n');
    }
    Ok(())
}

fn encode_edges_ndjson(edges: &[EdgeRecordDto], out: &mut Vec<u8>) -> Result<(), BundleError> {
    out.reserve(edges.len().saturating_mul(220));
    for edge in edges {
        push_edge_record_canonical(edge, out).map_err(|source| BundleError::Json {
            context: "write bundle ndjson",
            source,
        })?;
        out.push(b'\n');
    }
    Ok(())
}

fn encode_package_entries_ndjson(entries: &[PackageEntryDto], out: &mut Vec<u8>) {
    out.reserve(entries.len().saturating_mul(256));
    for entry in entries {
        push_package_entry_canonical(entry, out);
        out.push(b'\n');
    }
}

pub(crate) fn encode_directory_map(
    bundle: &WorkbookBundle,
    limits: &BundleLimits,
) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
    limits.validate()?;
    bundle.check_bundle_limits(limits)?;
    let mut manifest_bytes = Vec::new();
    push_manifest_canonical(&bundle.manifest, &mut manifest_bytes).map_err(|source| {
        BundleError::Json {
            context: "encode manifest.json",
            source,
        }
    })?;
    let mut nodes_bytes = Vec::new();
    encode_nodes_ndjson(&bundle.nodes, &mut nodes_bytes)?;
    let mut edges_bytes = Vec::new();
    encode_edges_ndjson(&bundle.edges, &mut edges_bytes)?;
    let mut package_entries_bytes = Vec::new();
    encode_package_entries_ndjson(&bundle.package_entries, &mut package_entries_bytes);
    let mut map = BTreeMap::new();
    map.insert("manifest.json".to_owned(), manifest_bytes);
    map.insert("nodes.ndjson".to_owned(), nodes_bytes);
    map.insert("edges.ndjson".to_owned(), edges_bytes);
    map.insert("package_entries.ndjson".to_owned(), package_entries_bytes);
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

fn check_entry_size(bytes_len: usize, limits: &BundleLimits) -> Result<(), BundleError> {
    if bytes_len > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: bytes_len as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    Ok(())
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
    for required in [
        "manifest.json",
        "nodes.ndjson",
        "edges.ndjson",
        "package_entries.ndjson",
    ] {
        let Some(bytes) = active_entries.get(required) else {
            return Err(BundleError::MissingEntry {
                entry: required.to_owned(),
            });
        };
        check_entry_size(bytes.len(), limits)?;
    }

    let manifest = if let Some(map) = owned_entries.as_deref_mut() {
        let bytes = map
            .remove("manifest.json")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "manifest.json".to_owned(),
            })?;
        deserialize_manifest_bytes(&bytes, &limits.json)?
    } else {
        let bytes = entries
            .get("manifest.json")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "manifest.json".to_owned(),
            })?;
        deserialize_manifest_bytes(bytes, &limits.json)?
    };

    let nodes: Vec<NodeRecordDto> = if let Some(map) = owned_entries.as_deref_mut() {
        let bytes = map
            .remove("nodes.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "nodes.ndjson".to_owned(),
            })?;
        decode_ndjson_records_limited(
            Cursor::new(bytes.as_slice()),
            &limits.ndjson,
            limits.max_nodes,
            "max_nodes",
            "nodes.ndjson",
        )?
    } else {
        let bytes = entries
            .get("nodes.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "nodes.ndjson".to_owned(),
            })?;
        decode_ndjson_records_limited(
            Cursor::new(bytes.as_slice()),
            &limits.ndjson,
            limits.max_nodes,
            "max_nodes",
            "nodes.ndjson",
        )?
    };

    let edges: Vec<EdgeRecordDto> = if let Some(map) = owned_entries.as_deref_mut() {
        let bytes = map
            .remove("edges.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "edges.ndjson".to_owned(),
            })?;
        decode_ndjson_records_limited(
            Cursor::new(bytes.as_slice()),
            &limits.ndjson,
            limits.max_edges,
            "max_edges",
            "edges.ndjson",
        )?
    } else {
        let bytes = entries
            .get("edges.ndjson")
            .ok_or_else(|| BundleError::MissingEntry {
                entry: "edges.ndjson".to_owned(),
            })?;
        decode_ndjson_records_limited(
            Cursor::new(bytes.as_slice()),
            &limits.ndjson,
            limits.max_edges,
            "max_edges",
            "edges.ndjson",
        )?
    };

    let package_entries: Vec<PackageEntryDto> = if let Some(map) = owned_entries.as_deref_mut() {
        let bytes =
            map.remove("package_entries.ndjson")
                .ok_or_else(|| BundleError::MissingEntry {
                    entry: "package_entries.ndjson".to_owned(),
                })?;
        decode_ndjson_records_limited(
            Cursor::new(bytes.as_slice()),
            &limits.ndjson,
            limits.max_package_entries,
            "max_package_entries",
            "package_entries.ndjson",
        )?
    } else {
        let bytes =
            entries
                .get("package_entries.ndjson")
                .ok_or_else(|| BundleError::MissingEntry {
                    entry: "package_entries.ndjson".to_owned(),
                })?;
        decode_ndjson_records_limited(
            Cursor::new(bytes.as_slice()),
            &limits.ndjson,
            limits.max_package_entries,
            "max_package_entries",
            "package_entries.ndjson",
        )?
    };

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
    let estimated_cells: usize = bundle.manifest.document.as_ref().map_or(0, |doc| {
        doc.workbook.sheets.iter().map(|s| s.cells.len()).sum()
    });
    let mut scratch = Vec::with_capacity(
        estimated_cells
            .saturating_mul(160)
            .max(bundle.nodes.len().saturating_mul(240))
            .max(4096),
    );
    writer
        .start_file("manifest.json", text_options)
        .map_err(|error| BundleError::Zip {
            context: "write bundle zip header",
            reason: error.to_string(),
        })?;
    push_manifest_canonical(&bundle.manifest, &mut scratch).map_err(|source| {
        BundleError::Json {
            context: "encode manifest.json",
            source,
        }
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
    encode_nodes_ndjson(&bundle.nodes, &mut scratch)?;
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
    encode_edges_ndjson(&bundle.edges, &mut scratch)?;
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
    encode_package_entries_ndjson(&bundle.package_entries, &mut scratch);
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

    let mut manifest_entry: Option<(usize, u64)> = None;
    let mut nodes_entry: Option<(usize, u64)> = None;
    let mut edges_entry: Option<(usize, u64)> = None;
    let mut package_entries_entry: Option<(usize, u64)> = None;
    let mut blob_entries: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut total_uncompressed: u64 = 0;
    let mut blob_count: usize = 0;
    let mut total_blob_bytes: u64 = 0;

    for index in 0..len {
        let file = archive.by_index(index).map_err(|error| BundleError::Zip {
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
        match kind {
            EntryName::Manifest => {
                if manifest_entry.replace((index, declared)).is_some() {
                    return Err(BundleError::DuplicateEntry { entry: name });
                }
            }
            EntryName::Nodes => {
                if nodes_entry.replace((index, declared)).is_some() {
                    return Err(BundleError::DuplicateEntry { entry: name });
                }
            }
            EntryName::Edges => {
                if edges_entry.replace((index, declared)).is_some() {
                    return Err(BundleError::DuplicateEntry { entry: name });
                }
            }
            EntryName::PackageEntries => {
                if package_entries_entry.replace((index, declared)).is_some() {
                    return Err(BundleError::DuplicateEntry { entry: name });
                }
            }
            EntryName::Blob(sha) => {
                if blob_entries.insert(sha, (index, declared)).is_some() {
                    return Err(BundleError::DuplicateEntry { entry: name });
                }
            }
        }
    }

    let (manifest_idx, manifest_declared) =
        manifest_entry.ok_or_else(|| BundleError::MissingEntry {
            entry: "manifest.json".to_owned(),
        })?;
    let (nodes_idx, nodes_declared) = nodes_entry.ok_or_else(|| BundleError::MissingEntry {
        entry: "nodes.ndjson".to_owned(),
    })?;
    let (edges_idx, edges_declared) = edges_entry.ok_or_else(|| BundleError::MissingEntry {
        entry: "edges.ndjson".to_owned(),
    })?;
    let (pkg_idx, pkg_declared) =
        package_entries_entry.ok_or_else(|| BundleError::MissingEntry {
            entry: "package_entries.ndjson".to_owned(),
        })?;

    let mut budget = ZipReadBudget::new(limits.max_zip_uncompressed_bytes);
    let manifest = {
        let manifest_bytes = read_zip_entry_exact(
            &mut archive,
            manifest_idx,
            manifest_declared,
            limits.max_bundle_bytes as u64,
            "max_bundle_bytes",
            "manifest.json",
            &mut budget,
        )?;
        deserialize_manifest_bytes(&manifest_bytes, &limits.json)?
    };
    let nodes: Vec<NodeRecordDto> = decode_zip_ndjson_entry(
        &mut archive,
        nodes_idx,
        nodes_declared,
        limits,
        limits.max_nodes,
        "max_nodes",
        "nodes.ndjson",
        &mut budget,
    )?;
    let edges: Vec<EdgeRecordDto> = decode_zip_ndjson_entry(
        &mut archive,
        edges_idx,
        edges_declared,
        limits,
        limits.max_edges,
        "max_edges",
        "edges.ndjson",
        &mut budget,
    )?;
    let package_entries: Vec<PackageEntryDto> = decode_zip_ndjson_entry(
        &mut archive,
        pkg_idx,
        pkg_declared,
        limits,
        limits.max_package_entries,
        "max_package_entries",
        "package_entries.ndjson",
        &mut budget,
    )?;

    let mut blobs = Vec::new();
    if matches!(manifest.kind, BundleKindDto::GraphOnly) {
        if let Some((extra, _)) = blob_entries.iter().next() {
            return Err(BundleError::UnexpectedEntry {
                entry: format!("blobs/{extra}"),
            });
        }
    } else {
        if manifest.blob_descriptors.len() > limits.max_blobs {
            return Err(BundleError::LimitExceeded {
                limit: "max_blobs",
                actual: manifest.blob_descriptors.len() as u64,
                maximum: limits.max_blobs as u64,
            });
        }
        let mut previous_sha: Option<&str> = None;
        let mut actual_blob_bytes: u64 = 0;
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
            let path = format!("blobs/{}", descriptor.sha256);
            let (blob_idx, blob_declared) =
                blob_entries
                    .remove(&descriptor.sha256)
                    .ok_or(BundleError::MissingEntry {
                        entry: path.clone(),
                    })?;
            let bytes = read_zip_entry_exact(
                &mut archive,
                blob_idx,
                blob_declared,
                limits.max_blob_bytes as u64,
                "max_blob_bytes",
                &path,
                &mut budget,
            )?;
            if bytes.len() as u64 != descriptor.size {
                return Err(BundleError::BlobSizeMismatch {
                    sha256: descriptor.sha256.clone(),
                    expected: descriptor.size,
                    actual: bytes.len() as u64,
                });
            }
            actual_blob_bytes = actual_blob_bytes.saturating_add(bytes.len() as u64);
            if actual_blob_bytes > limits.max_total_blob_bytes as u64 {
                return Err(BundleError::LimitExceeded {
                    limit: "max_total_blob_bytes",
                    actual: actual_blob_bytes,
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
        if let Some((extra, _)) = blob_entries.iter().next() {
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
