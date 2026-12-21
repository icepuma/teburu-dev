use super::{
    BTreeMap, BTreeSet, BundleError, BundleKindDto, GraphValue, Node, NodeKind, PartName,
    SCHEMA_VERSION, SheetId, WorkbookBundle, WorkbookId, change_from_dto, compare_hash,
    computation_from_dto, compute_hashes, decode_graph_records, diagnostic_from_dto,
    fidelity_from_dto, limits_from_dto, overlay_from_dto, part_role_from_wire, schema_id_for,
    validate_blobs, validate_counts, validate_graph_domain, validate_graph_errors,
    validate_sha256_hex, workbook_from_dto, zip_metadata_from_dto,
};

impl WorkbookBundle {
    pub(crate) fn validate_structure(&self) -> Result<(), BundleError> {
        let Some(expected) = schema_id_for(self.manifest.schema_version) else {
            return Err(BundleError::UnsupportedSchemaVersion {
                found: u64::from(self.manifest.schema_version),
                supported: SCHEMA_VERSION,
            });
        };
        if self.manifest.schema != expected {
            return Err(BundleError::UnsupportedSchema {
                found: self.manifest.schema.clone(),
                expected,
            });
        }
        let workbook_id = WorkbookId::parse(&self.manifest.workbook_id).map_err(|error| {
            BundleError::InvalidId {
                kind: "workbook_id",
                value: self.manifest.workbook_id.clone(),
                reason: error.to_string(),
            }
        })?;
        validate_counts(
            "package_entries",
            self.manifest.counts.package_entries,
            self.package_entries.len(),
        )?;
        validate_counts("nodes", self.manifest.counts.nodes, self.nodes.len())?;
        validate_counts("edges", self.manifest.counts.edges, self.edges.len())?;
        validate_counts("blobs", self.manifest.counts.blobs, self.blobs.len())?;

        validate_blobs(&self.blobs, &self.manifest.blob_descriptors)?;
        let expected_hashes = compute_hashes(
            self.manifest.document.as_ref(),
            &self.package_entries,
            &self.nodes,
            &self.edges,
            &self.manifest.blob_descriptors,
        )?;
        compare_hash("nodes", &self.manifest.hashes.nodes, &expected_hashes.nodes)?;
        compare_hash("edges", &self.manifest.hashes.edges, &expected_hashes.edges)?;
        compare_hash(
            "package_entries",
            &self.manifest.hashes.package_entries,
            &expected_hashes.package_entries,
        )?;
        compare_hash("blobs", &self.manifest.hashes.blobs, &expected_hashes.blobs)?;
        match (&self.manifest.hashes.document, &expected_hashes.document) {
            (Some(actual), Some(expected)) => compare_hash("document", actual, expected)?,
            (None, None) => {}
            (None, Some(_)) => {
                return Err(BundleError::invalid_field(
                    "manifest.hashes",
                    "document",
                    "missing document section hash",
                ));
            }
            (Some(_), None) => {
                return Err(BundleError::invalid_field(
                    "manifest.hashes",
                    "document",
                    "document hash present for graph-only bundle",
                ));
            }
        }

        fidelity_from_dto(&self.manifest.fidelity)?;
        for diagnostic in &self.manifest.diagnostics {
            let _ = diagnostic_from_dto(diagnostic)?;
        }

        match self.manifest.kind {
            BundleKindDto::GraphOnly => {
                if self.manifest.document.is_some() {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "document",
                        "graph-only bundle must not contain document state",
                    ));
                }
                if !self.package_entries.is_empty() || !self.blobs.is_empty() {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "kind",
                        "graph-only bundle must not contain package entries or blobs",
                    ));
                }
                if !self.manifest.blob_descriptors.is_empty() {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "blob_descriptors",
                        "graph-only bundle must not contain blob descriptors",
                    ));
                }
                if self.manifest.original_archive_blob.is_some()
                    || self.manifest.source_sha256.is_some()
                {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "original_archive_blob",
                        "graph-only bundle must not reference source archive blobs",
                    ));
                }
                if let Some(value) = &self.manifest.source_format
                    && value.is_empty()
                {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "source_format",
                        "source_format cannot be empty",
                    ));
                }
                let (nodes, edges) = decode_graph_records(&self.nodes, &self.edges)?;
                validate_graph_errors(validate_graph_domain(&nodes, &edges))?;
                let workbook_nodes: Vec<&Node> = nodes
                    .iter()
                    .filter(|node| node.kind == NodeKind::Workbook)
                    .collect();
                if workbook_nodes.len() != 1 {
                    return Err(BundleError::InvalidGraphValue {
                        property: "workbook".to_owned(),
                        reason: format!(
                            "graph-only bundle must contain exactly one Workbook node (found {})",
                            workbook_nodes.len()
                        ),
                    });
                }
                if let Some(node) = workbook_nodes.first()
                    && node.property("workbook_id").and_then(GraphValue::as_str)
                        != Some(workbook_id.to_text().as_str())
                {
                    return Err(BundleError::InvalidGraphValue {
                        property: "workbook_id".to_owned(),
                        reason: "graph Workbook node workbook_id does not match manifest"
                            .to_owned(),
                    });
                }
            }
            BundleKindDto::Full => {
                let Some(document) = &self.manifest.document else {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "document",
                        "full bundle requires document state",
                    ));
                };
                if let Some(value) = &self.manifest.source_format
                    && value.is_empty()
                {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "source_format",
                        "source_format cannot be empty",
                    ));
                }
                match (&document.computation, self.manifest.persist_computed_values) {
                    (Some(computation), Some(persist)) => {
                        let overlay = computation_from_dto(computation)?;
                        if overlay.computed_values_persisted != persist {
                            return Err(BundleError::invalid_field(
                                "document.computation",
                                "computed_values_persisted",
                                "computed_values_persisted must match manifest.persist_computed_values",
                            ));
                        }
                        let check_workbook = workbook_from_dto(&document.workbook)?;
                        for (sheet_id, _) in overlay.cells.keys() {
                            if check_workbook.sheet(sheet_id).is_none() {
                                return Err(BundleError::InvalidDocument {
                                    reason: format!(
                                        "computation cell references unknown sheet {sheet_id}"
                                    ),
                                });
                            }
                        }
                        for edge in &overlay.dynamic_edges {
                            if check_workbook.sheet(&edge.dependent_sheet_id).is_none()
                                || check_workbook.sheet(&edge.target_sheet_id).is_none()
                            {
                                return Err(BundleError::InvalidDocument {
                                    reason: "computation dynamic edge references unknown sheet"
                                        .to_owned(),
                                });
                            }
                        }
                        for spill in &overlay.spills {
                            if check_workbook.sheet(&spill.sheet_id).is_none() {
                                return Err(BundleError::InvalidDocument {
                                    reason: "computation spill references unknown sheet".to_owned(),
                                });
                            }
                        }
                    }
                    (None, None) => {}
                    (Some(_), None) => {
                        return Err(BundleError::invalid_field(
                            "manifest",
                            "persist_computed_values",
                            "persist_computed_values is required when document.computation is present",
                        ));
                    }
                    (None, Some(_)) => {
                        return Err(BundleError::invalid_field(
                            "manifest",
                            "persist_computed_values",
                            "document.computation is required when persist_computed_values is present",
                        ));
                    }
                }
                match (
                    &self.manifest.original_archive_blob,
                    &self.manifest.source_sha256,
                ) {
                    (Some(archive), Some(source)) => {
                        validate_sha256_hex("manifest.original_archive_blob", archive)?;
                        validate_sha256_hex("manifest.source_sha256", source)?;
                        if archive != source {
                            return Err(BundleError::invalid_field(
                                "manifest",
                                "source_sha256",
                                "source_sha256 must equal the original archive blob digest",
                            ));
                        }
                    }
                    (None, None) => {}
                    _ => {
                        return Err(BundleError::invalid_field(
                            "manifest",
                            "source_sha256",
                            "original_archive_blob and source_sha256 must both be present or both null",
                        ));
                    }
                }
                let workbook = workbook_from_dto(&document.workbook)?;
                if workbook.id() != &workbook_id {
                    return Err(BundleError::InvalidDocument {
                        reason: format!(
                            "document workbook id {} does not match manifest workbook_id {}",
                            workbook.id(),
                            workbook_id
                        ),
                    });
                }
                let stored_limits = limits_from_dto(&document.limits)?;
                let _ = stored_limits;
                if document.baseline_revision > self.manifest.revision {
                    return Err(BundleError::InvalidDocument {
                        reason: "baseline_revision exceeds manifest revision".to_owned(),
                    });
                }
                let minimum_revision = document
                    .baseline_revision
                    .checked_add(document.changes.len() as u64)
                    .ok_or(BundleError::InvalidDocument {
                        reason: "revision arithmetic overflow".to_owned(),
                    })?;
                if self.manifest.revision < minimum_revision {
                    return Err(BundleError::InvalidDocument {
                        reason:
                            "manifest revision is smaller than baseline plus documented changes"
                                .to_owned(),
                    });
                }
                let mut previous_change: Option<(SheetId, teburu_core::address::CellAddr)> = None;
                for change in &document.changes {
                    let (sheet, addr, _baseline, _current) = change_from_dto(change)?;
                    if workbook.sheet(&sheet).is_none() {
                        return Err(BundleError::InvalidDocument {
                            reason: format!("change references unknown sheet {sheet}"),
                        });
                    }
                    let key = (sheet, addr);
                    if let Some(previous) = &previous_change
                        && previous >= &key
                    {
                        return Err(BundleError::InvalidDocument {
                            reason:
                                "document changes must be sorted and unique by (sheet_id, address)"
                                    .to_owned(),
                        });
                    }
                    previous_change = Some(key);
                }
                let mut previous_overlay: Option<(SheetId, teburu_core::address::CellAddr)> = None;
                for overlay in &document.overlays {
                    let (sheet, addr, _value, _kind) = overlay_from_dto(overlay)?;
                    if workbook.sheet(&sheet).is_none() {
                        return Err(BundleError::InvalidDocument {
                            reason: format!("overlay references unknown sheet {sheet}"),
                        });
                    }
                    let key = (sheet, addr);
                    if let Some(previous) = &previous_overlay
                        && previous >= &key
                    {
                        return Err(BundleError::InvalidDocument {
                            reason:
                                "document overlays must be sorted and unique by (sheet_id, address)"
                                    .to_owned(),
                        });
                    }
                    previous_overlay = Some(key);
                }

                let (nodes, edges) = decode_graph_records(&self.nodes, &self.edges)?;
                validate_graph_errors(validate_graph_domain(&nodes, &edges))?;
                if let Some(node) = nodes.iter().find(|node| node.kind == NodeKind::Workbook)
                    && node.property("workbook_id").and_then(GraphValue::as_str)
                        != Some(workbook_id.to_text().as_str())
                {
                    return Err(BundleError::InvalidGraphValue {
                        property: "workbook_id".to_owned(),
                        reason: "graph Workbook node workbook_id does not match manifest"
                            .to_owned(),
                    });
                }

                let mut referenced_blobs: BTreeSet<String> = BTreeSet::new();
                let mut seen_names: BTreeMap<String, ()> = BTreeMap::new();
                for (index, entry) in self.package_entries.iter().enumerate() {
                    if entry.order != index as u64 {
                        return Err(BundleError::PackageEntryOrderMismatch {
                            index,
                            declared: entry.order,
                        });
                    }
                    let name = PartName::new(&entry.name).map_err(|error| {
                        BundleError::InvalidPartName {
                            name: entry.name.clone(),
                            reason: error.to_string(),
                        }
                    })?;
                    if name.as_str() != entry.name {
                        return Err(BundleError::InvalidPartName {
                            name: entry.name.clone(),
                            reason: "part name must be stored in canonical package-relative form"
                                .to_owned(),
                        });
                    }
                    let folded = entry.name.to_ascii_lowercase();
                    if seen_names.insert(folded, ()).is_some() {
                        return Err(BundleError::DuplicatePackageEntry {
                            name: entry.name.clone(),
                        });
                    }
                    if let Some(role) = &entry.role {
                        let _ = part_role_from_wire(role)?;
                    }
                    let _ = zip_metadata_from_dto(
                        &entry.metadata,
                        &crate::base64::Base64Limits::DEFAULT,
                        &entry.name,
                    )?;
                    validate_sha256_hex("package_entry.blob", &entry.blob)?;
                    referenced_blobs.insert(entry.blob.clone());
                    if self.blob(&entry.blob).is_none() {
                        return Err(BundleError::MissingBlob {
                            sha256: entry.blob.clone(),
                            referenced_by: format!("package_entry {}", entry.name),
                        });
                    }
                }
                if let Some(archive) = &self.manifest.original_archive_blob {
                    referenced_blobs.insert(archive.clone());
                    if self.blob(archive).is_none() {
                        return Err(BundleError::MissingBlob {
                            sha256: archive.clone(),
                            referenced_by: "manifest.original_archive_blob".to_owned(),
                        });
                    }
                }
                for blob in &self.blobs {
                    if !referenced_blobs.contains(&blob.sha256) {
                        return Err(BundleError::UnreferencedBlob {
                            sha256: blob.sha256.clone(),
                        });
                    }
                }
            }
        }
        Ok(())
    }
}
