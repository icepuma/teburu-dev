use super::{
    BundleError, BundleKindDto, CellContent, CellValue, DocumentEdit, Limits, Package,
    PackageError, RestoredBundle, Revision, SheetId, WorkbookBundle, WorkbookDocument, WorkbookId,
    capabilities_from_dto, change_from_dto, computation_from_dto, decode_graph_records,
    diagnostic_from_dto, fidelity_from_dto, limits_from_dto, overlay_from_dto,
    package_part_from_dto, validate_graph_domain, validate_graph_errors, workbook_from_dto,
};

impl WorkbookBundle {
    pub(super) fn restore_unchecked(
        &self,
        limit_override: Option<&Limits>,
    ) -> Result<RestoredBundle, BundleError> {
        let (nodes, edges) = decode_graph_records(&self.nodes, &self.edges)?;
        validate_graph_errors(validate_graph_domain(&nodes, &edges))?;
        let capabilities = capabilities_from_dto(&self.manifest.capabilities);
        let fidelity = fidelity_from_dto(&self.manifest.fidelity)?;
        let diagnostics = self
            .manifest
            .diagnostics
            .iter()
            .map(diagnostic_from_dto)
            .collect::<Result<Vec<_>, BundleError>>()?;
        if matches!(self.manifest.kind, BundleKindDto::GraphOnly) {
            return Ok(RestoredBundle {
                manifest: self.manifest.clone(),
                package: None,
                workbook: None,
                document: None,
                nodes,
                edges,
                blobs: self.blobs.clone(),
                read_only: true,
                capabilities,
                fidelity,
                diagnostics,
                computation: None,
            });
        }
        let Some(document_dto) = &self.manifest.document else {
            return Err(BundleError::invalid_field(
                "manifest",
                "document",
                "full bundle requires document state",
            ));
        };
        let workbook = workbook_from_dto(&document_dto.workbook)?;
        let manifest_workbook_id =
            WorkbookId::parse(&self.manifest.workbook_id).map_err(|error| {
                BundleError::InvalidId {
                    kind: "workbook_id",
                    value: self.manifest.workbook_id.clone(),
                    reason: error.to_string(),
                }
            })?;
        if workbook.id() != &manifest_workbook_id {
            return Err(BundleError::InvalidDocument {
                reason: "document workbook id does not match manifest workbook_id".to_owned(),
            });
        }
        let package = self.build_package()?;
        let effective_limits = match limit_override {
            Some(limits) => limits.clone(),
            None => limits_from_dto(&document_dto.limits)?,
        };

        let mut parsed_changes = Vec::with_capacity(document_dto.changes.len());
        for change in &document_dto.changes {
            parsed_changes.push(change_from_dto(change)?);
        }

        let mut baseline_workbook = workbook.clone();
        for (sheet, addr, baseline, _current) in &parsed_changes {
            let Some(sheet_ref) = baseline_workbook.sheet_mut(sheet) else {
                return Err(BundleError::InvalidDocument {
                    reason: format!("change references unknown sheet {sheet}"),
                });
            };
            match baseline {
                Some(cell) => {
                    let _ = sheet_ref.data_mut().insert(*addr, cell.clone());
                }
                None => {
                    let _ = sheet_ref.data_mut().remove(*addr);
                }
            }
        }

        let mut document = WorkbookDocument::new_with_revision(
            package,
            baseline_workbook,
            effective_limits,
            Revision::new(document_dto.baseline_revision),
        )?;
        for (sheet, addr, _baseline, current) in &parsed_changes {
            let edit = match current {
                None => DocumentEdit::clear(sheet.clone(), *addr),
                Some(cell) => match cell.content() {
                    CellContent::Value(CellValue::Empty) => {
                        return Err(BundleError::InvalidDocument {
                            reason: format!(
                                "cannot replay a documented edit to styled/blank cell {addr} on {sheet}"
                            ),
                        });
                    }
                    CellContent::Value(value) => {
                        DocumentEdit::set_value(sheet.clone(), *addr, value.clone())
                    }
                    CellContent::Formula(formula) => {
                        DocumentEdit::set_formula(sheet.clone(), *addr, (**formula).clone())
                    }
                },
            };
            document
                .apply_edit(edit)
                .map_err(|source| BundleError::InvalidDocument {
                    reason: format!("failed to replay documented edit: {source}"),
                })?;
        }
        if document.workbook() != &workbook {
            return Err(BundleError::InvalidDocument {
                reason: "replayed documented edits do not reproduce the canonical workbook"
                    .to_owned(),
            });
        }
        if document.changes().len() != parsed_changes.len() {
            return Err(BundleError::InvalidDocument {
                reason: "replayed change set size differs from documented changes".to_owned(),
            });
        }
        for (actual, (sheet, addr, baseline, current)) in
            document.changes().iter().zip(parsed_changes.iter())
        {
            if actual.sheet() != sheet
                || actual.addr() != *addr
                || actual.baseline() != baseline.as_ref()
                || actual.current() != current.as_ref()
            {
                return Err(BundleError::InvalidDocument {
                    reason: "replayed change set differs from documented changes".to_owned(),
                });
            }
        }
        if document.revision().get() != self.manifest.revision {
            document =
                document.with_revision_preserving_baseline(Revision::new(self.manifest.revision));
        }
        let mut previous_overlay: Option<(SheetId, teburu_core::address::CellAddr)> = None;
        for overlay_dto in &document_dto.overlays {
            let (sheet, addr, value, kind) = overlay_from_dto(overlay_dto)?;
            let key = (sheet.clone(), addr);
            if let Some(previous) = &previous_overlay
                && previous >= &key
            {
                return Err(BundleError::InvalidDocument {
                    reason: "document overlays must be sorted and unique by (sheet_id, address)"
                        .to_owned(),
                });
            }
            previous_overlay = Some(key);
            if document.workbook().sheet(&sheet).is_none() {
                return Err(BundleError::InvalidDocument {
                    reason: format!("overlay references unknown sheet {sheet}"),
                });
            }
            let changed = document
                .set_overlay(&sheet, addr, value, kind)
                .map_err(|source| BundleError::Document { source })?;
            if !changed {
                return Err(BundleError::InvalidDocument {
                    reason: "duplicate or no-op overlay could not be restored".to_owned(),
                });
            }
        }
        document.set_capabilities(capabilities.clone());
        document.set_fidelity(fidelity.clone());
        document = document.with_diagnostics(diagnostics.clone());
        let package_out = document.package().clone();
        let workbook_out = document.workbook().clone();
        let computation = document_dto
            .computation
            .as_ref()
            .map(computation_from_dto)
            .transpose()?;
        Ok(RestoredBundle {
            manifest: self.manifest.clone(),
            package: Some(package_out),
            workbook: Some(workbook_out),
            document: Some(document),
            nodes,
            edges,
            blobs: self.blobs.clone(),
            read_only: false,
            capabilities,
            fidelity,
            diagnostics,
            computation,
        })
    }

    fn build_package(&self) -> Result<Package, BundleError> {
        let mut parts = Vec::with_capacity(self.package_entries.len());
        for entry in &self.package_entries {
            let Some(blob) = self.blob(&entry.blob) else {
                return Err(BundleError::MissingBlob {
                    sha256: entry.blob.clone(),
                    referenced_by: format!("package_entry {}", entry.name),
                });
            };
            let part = package_part_from_dto(
                entry,
                blob.bytes.clone(),
                &crate::base64::Base64Limits::DEFAULT,
            )?;
            parts.push(part);
        }
        let archive = match &self.manifest.original_archive_blob {
            Some(sha) => {
                let Some(blob) = self.blob(sha) else {
                    return Err(BundleError::MissingBlob {
                        sha256: sha.clone(),
                        referenced_by: "manifest.original_archive_blob".to_owned(),
                    });
                };
                Some(blob.bytes.clone())
            }
            None => None,
        };
        Package::from_parts(parts, archive).map_err(|error| match error {
            PackageError::DuplicatePart { name }
            | PackageError::CaseConflict { existing: name, .. } => {
                BundleError::DuplicatePackageEntry {
                    name: name.as_str().to_owned(),
                }
            }
            PackageError::PartNotFound { name } => BundleError::InvalidField {
                context: "package",
                field: "entries",
                reason: format!("part {name} disappeared during restore"),
            },
        })
    }
}
