use super::{
    BTreeMap, BTreeSet, CONTENT_TYPE_WORKBOOK_XLSB, CONTENT_TYPES_STREAM, Limits, Meter,
    NamespaceFlavor, OoxmlError, OoxmlInfo, OoxmlMetadata, OoxmlPackage, OoxmlPartInfo,
    OoxmlResult, OoxmlWorkbookKind, Package, PartName, ROOT_RELATIONSHIPS_STREAM, RawArchive,
    RawEntry, Read, RelationshipSource, RelationshipTarget, Relationships, ZipFile, classify_part,
    crc32, detect_capabilities, parse_content_types, parse_relationships, parse_workbook_namespace,
    source_for_relationships_part,
};

#[expect(deprecated, reason = "required for this code shape")]
pub(super) fn zip_method_code(method: zip::CompressionMethod) -> u16 {
    match method {
        zip::CompressionMethod::Stored => 0,
        zip::CompressionMethod::Deflated => 8,
        zip::CompressionMethod::Unsupported(code) => code,
        _ => u16::MAX,
    }
}

pub(super) fn read_entry_payload<R: Read + ?Sized>(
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

pub(super) fn build_package(
    raw: RawArchive,
    limits: &Limits,
    mut pending: Option<&mut BTreeMap<PartName, RawEntry>>,
    meter: &mut Meter<'_>,
) -> OoxmlResult<OoxmlPackage> {
    let RawArchive {
        archive,
        bytes,
        mut entries,
        archive_comment,
    } = raw;
    let entry_names: BTreeSet<PartName> = entries.iter().map(|entry| entry.name.clone()).collect();

    let content_types_entry = entries
        .iter_mut()
        .find(|entry| entry.name.as_str() == CONTENT_TYPES_STREAM)
        .ok_or(OoxmlError::MissingContentTypes)?;
    let content_types = parse_content_types(
        CONTENT_TYPES_STREAM,
        content_types_entry.load(&archive, limits, meter)?,
        limits,
    )?;
    for part in content_types.overrides().keys() {
        if !entry_names.contains(part) {
            return Err(OoxmlError::ContentTypeOverrideMissingPart {
                part: part.to_string(),
            });
        }
    }

    let mut relationships_map: BTreeMap<RelationshipSource, Relationships> = BTreeMap::new();
    for entry in &mut entries {
        let Some(source) = source_for_relationships_part(&entry.name) else {
            continue;
        };
        let name = entry.name.clone();
        let parsed = parse_relationships(
            &name,
            source.clone(),
            entry.load(&archive, limits, meter)?,
            limits,
        )?;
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
        .iter_mut()
        .find(|entry| entry.name == workbook_part)
        .ok_or(OoxmlError::MissingWorkbookPart)?;
    let (root_name, namespace) = parse_workbook_namespace(
        workbook_part.as_str(),
        workbook_entry.load(&archive, limits, meter)?,
        limits,
    )?;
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
        let info = OoxmlPartInfo::new(entry.name.clone(), content_type, role);
        if matches!(info.role(), Some(teburu_core::PartRole::Worksheet))
            && let Some(sheets) = pending.as_deref_mut()
        {
            sheets.insert(entry.name.clone(), entry);
        } else {
            package_parts.push(entry.into_part(&archive, &info, limits, meter)?);
        }
        part_infos.push(info);
    }

    let package = Package::from_parts(package_parts, None)?.with_shared_original_archive(bytes);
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
pub(super) fn map_zip_error(context: &str, error: zip::result::ZipError) -> OoxmlError {
    OoxmlError::InvalidArchive {
        detail: format!("{context}: {error}"),
    }
}
