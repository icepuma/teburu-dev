//! Hardened OPC/ZIP reader: bounded extraction, CRC validation, metadata
//! preservation, and OPC metadata resolution.
//!
//! Directory entries are validated as part-name-like paths (rejecting
//! traversal/backslashes) and skipped; they are not package parts and are not
//! stored in the core [`Package`] model. All real parts are read eagerly into
//! bounded in-memory payloads (the core package model owns `Vec<u8>` payloads)
//! and the original archive bytes are retained for F0 pass-through, including
//! any skipped directory entries.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use teburu_core::{CompressionMethod, Limits, Package, PackagePart, PartName, ZipEntryMetadata};
use zip::ZipArchive;
use zip::read::ZipFile;

use crate::crc32::crc32;
use crate::detect::{
    CONTENT_TYPE_WORKBOOK_XLSB, FormatDetection, NamespaceFlavor, OoxmlWorkbookKind, detect_format,
};
use crate::error::{OoxmlError, OoxmlResult};
use crate::info::{OoxmlInfo, detect_capabilities};
use crate::opc::{
    CONTENT_TYPES_STREAM, OoxmlMetadata, OoxmlPartInfo, ROOT_RELATIONSHIPS_STREAM,
    RelationshipSource, RelationshipTarget, Relationships, classify_part, parse_content_types,
    parse_relationships, parse_workbook_namespace, source_for_relationships_part,
};
use crate::package::OoxmlPackage;

struct RawEntry {
    name: PartName,
    payload: Vec<u8>,
    metadata: ZipEntryMetadata,
}

struct RawArchive {
    entries: Vec<RawEntry>,
    archive_comment: Option<Vec<u8>>,
}

/// Reads and validates an OOXML/OPC package from borrowed bytes.
///
/// The input archive bytes are copied into the resulting core
/// [`Package`]'s original-archive slot for exact F0 pass-through. Prefer
/// [`read_package_owned`] when you already own a `Vec<u8>` to avoid that copy.
///
/// # Errors
///
/// Returns a typed [`OoxmlError`] for non-ZIP input, OLE/encrypted wrappers,
/// malformed ZIPs, invalid part names, encryption, unsupported compression,
/// CRC/size mismatches, resource-limit violations, malformed metadata XML, or
/// invalid content-type/relationship graphs.
///
/// # Examples
///
/// ```no_run
/// use teburu_core::Limits;
/// use teburu_ooxml::read_package;
///
/// # fn load() -> Vec<u8> { Vec::new() }
/// let bytes = load();
/// let package = read_package(&bytes, &Limits::default())?;
/// assert_eq!(package.emit()?, bytes);
/// # Ok::<(), teburu_ooxml::OoxmlError>(())
/// ```
pub fn read_package(bytes: &[u8], limits: &Limits) -> OoxmlResult<OoxmlPackage> {
    let raw = parse_archive(bytes, limits)?;
    build_package(raw, bytes.to_vec(), limits)
}

/// Reads and validates an OOXML/OPC package, taking ownership of the original
/// archive bytes without an extra whole-archive copy.
///
/// # Errors
///
/// Returns a typed [`OoxmlError`] under the same conditions as
/// [`read_package`].
pub fn read_package_owned(bytes: Vec<u8>, limits: &Limits) -> OoxmlResult<OoxmlPackage> {
    let raw = parse_archive(&bytes, limits)?;
    build_package(raw, bytes, limits)
}

fn validate_limits(limits: &Limits) -> OoxmlResult<()> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })
}

fn parse_archive(bytes: &[u8], limits: &Limits) -> OoxmlResult<RawArchive> {
    validate_limits(limits)?;
    let size = bytes.len() as u64;
    if size > limits.max_archive_bytes {
        return Err(OoxmlError::ArchiveTooLarge {
            size,
            limit: limits.max_archive_bytes,
        });
    }

    match detect_format(bytes) {
        FormatDetection::Ooxml => {}
        FormatDetection::OleOrEncrypted => return Err(OoxmlError::OleOrEncryptedContainer),
        FormatDetection::NotZip => return Err(OoxmlError::NotZip),
    }

    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|error| OoxmlError::InvalidArchive {
            detail: format!("opening ZIP central directory: {error}"),
        })?;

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
    let overlaps =
        archive
            .has_overlapping_entries()
            .map_err(|error| OoxmlError::InvalidArchive {
                detail: format!("checking ZIP entry overlap: {error}"),
            })?;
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
    let mut total_uncompressed: u64 = 0;
    let mut seen_names: BTreeMap<String, PartName> = BTreeMap::new();

    for index in 0..archive.len() {
        let (
            raw_name,
            is_dir,
            is_symlink,
            encrypted,
            compression,
            declared_size,
            compressed_size,
            expected_crc,
            modified_time,
            flags,
            comment_raw,
        ) = {
            let entry = archive
                .by_index_data(index)
                .map_err(|error| map_zip_error("archive entry", error))?;
            let raw_name = entry
                .name()
                .map_err(|error| OoxmlError::InvalidArchive {
                    detail: format!("entry {index} name could not be decoded: {error}"),
                })?
                .into_owned();
            let modified = entry.last_modified();
            (
                raw_name,
                entry.is_dir(),
                entry.is_symlink(),
                entry.encrypted() || entry.flags().is_encrypted(),
                entry.compression(),
                entry.size(),
                entry.compressed_size(),
                entry.crc32(),
                modified.map(|value| (value.timepart(), value.datepart())),
                entry.flags().as_u16(),
                entry.comment_raw().to_vec(),
            )
        };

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

        let (extra, payload) = {
            let mut file = archive
                .by_index(index)
                .map_err(|error| map_zip_error(part_name.as_str(), error))?;
            let extra = file.extra_data();
            let payload = read_entry_payload(
                &part_name,
                &mut file,
                declared_size,
                expected_crc,
                limits,
                total_uncompressed,
            )?;
            (extra, payload)
        };

        total_uncompressed = total_uncompressed.saturating_add(payload.len() as u64);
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
        entries.push(RawEntry {
            name: part_name,
            payload,
            metadata,
        });
    }

    if entries.is_empty() {
        return Err(OoxmlError::EmptyArchive);
    }

    Ok(RawArchive {
        entries,
        archive_comment,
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

fn read_entry_payload<R: Read + ?Sized>(
    part: &PartName,
    file: &mut ZipFile<'_, R>,
    declared_size: u64,
    expected_crc: u32,
    limits: &Limits,
    already_total: u64,
) -> OoxmlResult<Vec<u8>> {
    let remaining_total = limits.max_uncompressed_bytes.saturating_sub(already_total);
    let max_allowed = limits.max_entry_bytes.min(remaining_total);
    let part_text = part.to_string();
    let mut limited = (&mut *file).take(max_allowed.saturating_add(1));
    let mut payload = Vec::new();
    let mut buffer = [0u8; 64 * 1024];

    loop {
        match limited.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let new_len = (payload.len() as u64).saturating_add(read as u64);
                if new_len > max_allowed {
                    if new_len > limits.max_entry_bytes {
                        return Err(OoxmlError::PartTooLarge {
                            part: part_text,
                            size: new_len,
                            limit: limits.max_entry_bytes,
                        });
                    }
                    return Err(OoxmlError::TotalUncompressedTooLarge {
                        size: already_total.saturating_add(new_len),
                        limit: limits.max_uncompressed_bytes,
                    });
                }
                payload
                    .try_reserve(read)
                    .map_err(|_| OoxmlError::AllocationFailed {
                        part: part_text.clone(),
                        size: read as u64,
                    })?;
                payload.extend_from_slice(&buffer[..read]);
            }
            Err(error) => {
                let detail = error.to_string();
                if detail.to_ascii_lowercase().contains("checksum") {
                    let actual = crc32(&payload);
                    return Err(OoxmlError::CrcMismatch {
                        part: part_text,
                        expected: expected_crc,
                        actual,
                    });
                }
                return Err(OoxmlError::InvalidArchive {
                    detail: format!("reading part '{part_text}': {detail}"),
                });
            }
        }
    }

    let actual_len = payload.len() as u64;
    if actual_len > limits.max_entry_bytes {
        return Err(OoxmlError::PartTooLarge {
            part: part_text,
            size: actual_len,
            limit: limits.max_entry_bytes,
        });
    }
    if already_total.saturating_add(actual_len) > limits.max_uncompressed_bytes {
        return Err(OoxmlError::TotalUncompressedTooLarge {
            size: already_total.saturating_add(actual_len),
            limit: limits.max_uncompressed_bytes,
        });
    }
    if actual_len != declared_size {
        return Err(OoxmlError::SizeMismatch {
            part: part_text,
            declared: declared_size,
            actual: actual_len,
        });
    }
    let actual_crc = crc32(&payload);
    if actual_crc != expected_crc {
        return Err(OoxmlError::CrcMismatch {
            part: part_text,
            expected: expected_crc,
            actual: actual_crc,
        });
    }
    Ok(payload)
}

fn build_package(
    raw: RawArchive,
    original_bytes: Vec<u8>,
    limits: &Limits,
) -> OoxmlResult<OoxmlPackage> {
    let RawArchive {
        entries,
        archive_comment,
    } = raw;
    let entry_names: BTreeSet<PartName> = entries.iter().map(|entry| entry.name.clone()).collect();

    let content_types_entry = entries
        .iter()
        .find(|entry| entry.name.as_str() == CONTENT_TYPES_STREAM)
        .ok_or(OoxmlError::MissingContentTypes)?;
    let content_types =
        parse_content_types(CONTENT_TYPES_STREAM, &content_types_entry.payload, limits)?;
    for part in content_types.overrides().keys() {
        if !entry_names.contains(part) {
            return Err(OoxmlError::ContentTypeOverrideMissingPart {
                part: part.to_string(),
            });
        }
    }

    let mut relationships_map: BTreeMap<RelationshipSource, Relationships> = BTreeMap::new();
    for entry in &entries {
        let Some(source) = source_for_relationships_part(&entry.name) else {
            continue;
        };
        let parsed = parse_relationships(&entry.name, source.clone(), &entry.payload, limits)?;
        for relationship in parsed.items() {
            if let RelationshipTarget::Internal(target) = relationship.target()
                && !entry_names.contains(target)
            {
                return Err(OoxmlError::MissingRelationshipTarget {
                    part: entry.name.to_string(),
                    id: relationship.id().to_owned(),
                    target: target.to_string(),
                });
            }
        }
        if relationships_map.insert(source, parsed).is_some() {
            return Err(OoxmlError::InvalidRelationships {
                part: entry.name.to_string(),
                detail: "duplicate relationships stream for source".to_owned(),
            });
        }
    }

    let root_relationships = relationships_map.get(&RelationshipSource::Package);
    let office_document_relationships: Vec<_> = root_relationships
        .map(|relationships| {
            relationships
                .items()
                .iter()
                .filter(|relationship| relationship.type_ends_with("/officeDocument"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let workbook_part = if office_document_relationships.len() > 1 {
        return Err(OoxmlError::AmbiguousWorkbookRelationship {
            count: office_document_relationships.len(),
        });
    } else if let Some(relationship) = office_document_relationships.first() {
        match relationship.target() {
            RelationshipTarget::Internal(part) => part.clone(),
            RelationshipTarget::External(_) => {
                return Err(OoxmlError::InvalidRelationshipTarget {
                    part: ROOT_RELATIONSHIPS_STREAM.to_owned(),
                    id: relationship.id().to_owned(),
                    target: relationship.raw_target().to_owned(),
                    detail: "officeDocument relationship must target an internal part".to_owned(),
                });
            }
        }
    } else {
        let mut overrides: Vec<PartName> = content_types
            .overrides()
            .iter()
            .filter_map(|(part, content_type)| {
                if OoxmlWorkbookKind::from_content_type(content_type).is_some()
                    || content_type == CONTENT_TYPE_WORKBOOK_XLSB
                {
                    Some(part.clone())
                } else {
                    None
                }
            })
            .collect();
        if overrides.is_empty() {
            for part in &entry_names {
                if let Some(content_type) = content_types.content_type_for(part)
                    && (OoxmlWorkbookKind::from_content_type(content_type).is_some()
                        || content_type == CONTENT_TYPE_WORKBOOK_XLSB)
                {
                    overrides.push(part.clone());
                }
            }
        }
        if overrides.len() > 1 {
            return Err(OoxmlError::AmbiguousWorkbookRelationship {
                count: overrides.len(),
            });
        }
        if let Some(part) = overrides.pop() {
            part
        } else {
            if root_relationships.is_none() {
                return Err(OoxmlError::MissingRootRelationships);
            }
            return Err(OoxmlError::MissingWorkbookPart);
        }
    };

    let workbook_content_type = content_types
        .content_type_for(&workbook_part)
        .map(str::to_owned)
        .ok_or_else(|| OoxmlError::MissingWorkbookContentType {
            part: workbook_part.to_string(),
        })?;
    if workbook_content_type == CONTENT_TYPE_WORKBOOK_XLSB {
        return Err(OoxmlError::BinaryWorkbookUnsupported);
    }
    let kind = OoxmlWorkbookKind::from_content_type(&workbook_content_type).ok_or_else(|| {
        OoxmlError::UnsupportedWorkbookContentType {
            content_type: workbook_content_type.clone(),
        }
    })?;

    let workbook_entry = entries
        .iter()
        .find(|entry| entry.name == workbook_part)
        .ok_or(OoxmlError::MissingWorkbookPart)?;
    let (root_name, namespace) =
        parse_workbook_namespace(workbook_part.as_str(), &workbook_entry.payload, limits)?;
    if root_name != "workbook" {
        return Err(OoxmlError::Xml {
            part: workbook_part.to_string(),
            offset: 0,
            detail: format!("expected <workbook> root element, found <{root_name}>"),
        });
    }
    let mut namespace_flavor = NamespaceFlavor::from_namespace(namespace.as_deref());
    if namespace_flavor == NamespaceFlavor::Unknown
        && let Some(relationships) = root_relationships
        && let Some(relationship) = relationships
            .items()
            .iter()
            .find(|relationship| relationship.type_ends_with("/officeDocument"))
    {
        if relationship
            .rel_type()
            .starts_with("http://purl.oclc.org/ooxml/")
        {
            namespace_flavor = NamespaceFlavor::Strict;
        } else if relationship
            .rel_type()
            .starts_with("http://schemas.openxmlformats.org/")
        {
            namespace_flavor = NamespaceFlavor::Transitional;
        }
    }

    let mut package_parts = Vec::with_capacity(entries.len());
    let mut part_infos = Vec::with_capacity(entries.len());
    for entry in entries {
        let content_type = content_types
            .content_type_for(&entry.name)
            .map(str::to_owned);
        let is_relationships = source_for_relationships_part(&entry.name).is_some();
        let role = classify_part(
            &entry.name,
            content_type.as_deref(),
            &workbook_part,
            is_relationships,
        );
        let mut part =
            PackagePart::new(entry.name.clone(), entry.payload).with_metadata(entry.metadata);
        if let Some(content_type) = &content_type {
            part = part.with_content_type(content_type.clone());
        }
        if let Some(role) = &role {
            part = part.with_role(role.clone());
        }
        package_parts.push(part);
        part_infos.push(OoxmlPartInfo::new(entry.name, content_type, role));
    }

    let package = Package::from_parts(package_parts, Some(original_bytes))?;
    let metadata = OoxmlMetadata::new(content_types, relationships_map, part_infos);
    let capabilities = detect_capabilities(&package, &metadata);
    let info = OoxmlInfo::new(
        kind,
        namespace_flavor,
        workbook_part,
        workbook_content_type,
        capabilities,
    );
    Ok(OoxmlPackage::from_validated_parts(
        package,
        metadata,
        info,
        archive_comment,
        limits.clone(),
    ))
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
