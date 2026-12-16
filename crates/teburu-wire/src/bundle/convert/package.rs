use super::{
    Base64Limits, BundleError, CompressionMethod, FidelityReport, FidelityReportDto, PackagePart,
    PartName, PartRole, WorkbookCapabilities, WorkbookCapabilitiesDto, ZipEntryMetadata,
    ZipEntryMetadataDto, decode_with_limits, encode,
};

/// Parses a wire role string into a [`PartRole`].
pub(crate) fn part_role_from_wire(role: &str) -> Result<PartRole, BundleError> {
    if let Some(other) = role.strip_prefix("other:") {
        return Ok(PartRole::Other(other.to_owned()));
    }
    match role {
        "content_types" => Ok(PartRole::ContentTypes),
        "relationships" => Ok(PartRole::Relationships),
        "workbook" => Ok(PartRole::Workbook),
        "worksheet" => Ok(PartRole::Worksheet),
        "shared_strings" => Ok(PartRole::SharedStrings),
        "styles" => Ok(PartRole::Styles),
        "theme" => Ok(PartRole::Theme),
        "table" => Ok(PartRole::Table),
        "vba_project" => Ok(PartRole::VbaProject),
        "calc_chain" => Ok(PartRole::CalcChain),
        "metadata" => Ok(PartRole::Metadata),
        "drawing" => Ok(PartRole::Drawing),
        "chart" => Ok(PartRole::Chart),
        "custom_xml" => Ok(PartRole::CustomXml),
        other => Err(BundleError::invalid_field(
            "package_entry",
            "role",
            format!("unknown part role {other:?}"),
        )),
    }
}

/// Converts core ZIP entry metadata into its DTO.
pub(crate) fn zip_metadata_to_dto(metadata: &ZipEntryMetadata) -> ZipEntryMetadataDto {
    ZipEntryMetadataDto {
        crc32: metadata.crc32,
        compressed_size: metadata.compressed_size,
        uncompressed_size: metadata.uncompressed_size,
        compression_method: metadata.compression_method.to_u16(),
        dos_time: metadata.dos_time,
        dos_date: metadata.dos_date,
        flags: metadata.flags,
        comment_base64: metadata.comment.as_deref().map(encode),
        extra_base64: metadata.extra.as_deref().map(encode),
    }
}

/// Converts a ZIP metadata DTO into core metadata, decoding optional raw bytes.
pub(crate) fn zip_metadata_from_dto(
    dto: &ZipEntryMetadataDto,
    limits: &Base64Limits,
    context: &str,
) -> Result<ZipEntryMetadata, BundleError> {
    let comment = dto
        .comment_base64
        .as_deref()
        .map(|text| {
            decode_with_limits(text, limits).map_err(|source| BundleError::Base64 {
                context: format!("{context}.comment_base64"),
                source,
            })
        })
        .transpose()?;
    let extra = dto
        .extra_base64
        .as_deref()
        .map(|text| {
            decode_with_limits(text, limits).map_err(|source| BundleError::Base64 {
                context: format!("{context}.extra_base64"),
                source,
            })
        })
        .transpose()?;
    Ok(ZipEntryMetadata {
        crc32: dto.crc32,
        compressed_size: dto.compressed_size,
        uncompressed_size: dto.uncompressed_size,
        compression_method: CompressionMethod::from_u16(dto.compression_method),
        dos_time: dto.dos_time,
        dos_date: dto.dos_date,
        flags: dto.flags,
        comment,
        extra,
    })
}

/// Converts a package entry DTO and payload into a [`PackagePart`].
pub(crate) fn package_part_from_dto(
    entry: &super::super::dto::PackageEntryDto,
    payload: Vec<u8>,
    limits: &Base64Limits,
) -> Result<PackagePart, BundleError> {
    let name = PartName::new(&entry.name).map_err(|error| BundleError::InvalidPartName {
        name: entry.name.clone(),
        reason: error.to_string(),
    })?;
    if name.as_str() != entry.name {
        return Err(BundleError::InvalidPartName {
            name: entry.name.clone(),
            reason: "part name must be stored in canonical package-relative form".to_owned(),
        });
    }
    let role = entry.role.as_deref().map(part_role_from_wire).transpose()?;
    let metadata = zip_metadata_from_dto(&entry.metadata, limits, &entry.name)?;
    let mut part = PackagePart::new(name, payload).with_metadata(metadata);
    if let Some(content_type) = &entry.content_type {
        part = part.with_content_type(content_type.clone());
    }
    if let Some(role) = role {
        part = part.with_role(role);
    }
    if entry.dirty {
        part.mark_dirty();
    }
    Ok(part)
}

/// Converts core capability flags into their DTO.
pub(crate) fn capabilities_to_dto(capabilities: &WorkbookCapabilities) -> WorkbookCapabilitiesDto {
    WorkbookCapabilitiesDto {
        has_vba_project: capabilities.has_vba_project,
        has_external_links: capabilities.has_external_links,
        has_tables: capabilities.has_tables,
        has_defined_names: capabilities.has_defined_names,
        has_shared_formulas: capabilities.has_shared_formulas,
        has_array_formulas: capabilities.has_array_formulas,
        has_dynamic_array_formulas: capabilities.has_dynamic_array_formulas,
        has_data_table_formulas: capabilities.has_data_table_formulas,
        has_non_worksheet_sheets: capabilities.has_non_worksheet_sheets,
        has_hidden_sheets: capabilities.has_hidden_sheets,
    }
}

/// Converts a capabilities DTO into core flags.
pub(crate) fn capabilities_from_dto(dto: &WorkbookCapabilitiesDto) -> WorkbookCapabilities {
    WorkbookCapabilities {
        has_vba_project: dto.has_vba_project,
        has_external_links: dto.has_external_links,
        has_tables: dto.has_tables,
        has_defined_names: dto.has_defined_names,
        has_shared_formulas: dto.has_shared_formulas,
        has_array_formulas: dto.has_array_formulas,
        has_dynamic_array_formulas: dto.has_dynamic_array_formulas,
        has_data_table_formulas: dto.has_data_table_formulas,
        has_non_worksheet_sheets: dto.has_non_worksheet_sheets,
        has_hidden_sheets: dto.has_hidden_sheets,
    }
}

/// Converts a core fidelity report into its DTO.
pub(crate) fn fidelity_to_dto(fidelity: &FidelityReport) -> FidelityReportDto {
    FidelityReportDto {
        opaque_features: fidelity.opaque_features().to_vec(),
        edit_blockers: fidelity.edit_blockers().to_vec(),
        notes: fidelity.notes().to_vec(),
    }
}

/// Converts a fidelity DTO into a core report.
pub(crate) fn fidelity_from_dto(dto: &FidelityReportDto) -> Result<FidelityReport, BundleError> {
    let mut seen_features = std::collections::BTreeSet::new();
    for feature in &dto.opaque_features {
        if !seen_features.insert(feature) {
            return Err(BundleError::invalid_field(
                "fidelity",
                "opaque_features",
                format!("duplicate opaque feature {feature:?}"),
            ));
        }
    }
    let mut seen_blockers = std::collections::BTreeSet::new();
    for blocker in &dto.edit_blockers {
        if !seen_blockers.insert(blocker) {
            return Err(BundleError::invalid_field(
                "fidelity",
                "edit_blockers",
                format!("duplicate edit blocker {blocker:?}"),
            ));
        }
    }
    let mut report = FidelityReport::new();
    for feature in &dto.opaque_features {
        report.add_opaque_feature(feature.clone());
    }
    for blocker in &dto.edit_blockers {
        report.add_edit_blocker(blocker.clone());
    }
    for note in &dto.notes {
        report.add_note(note.clone());
    }
    Ok(report)
}

/// Converts role enum into its stable wire string.
pub(crate) fn part_role_to_wire(role: &PartRole) -> String {
    match role {
        PartRole::ContentTypes
        | PartRole::Relationships
        | PartRole::Workbook
        | PartRole::Worksheet
        | PartRole::SharedStrings
        | PartRole::Styles
        | PartRole::Theme
        | PartRole::Table
        | PartRole::VbaProject
        | PartRole::CalcChain
        | PartRole::Metadata
        | PartRole::Drawing
        | PartRole::Chart
        | PartRole::CustomXml => role.as_str().to_owned(),
        PartRole::Other(name) => format!("other:{name}"),
    }
}
