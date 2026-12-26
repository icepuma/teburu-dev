use teburu_core::package::{PackagePart, ZipEntryMetadata};

use super::validation::{ValidatedBundle, ValidatedFullBundle};
use super::{
    BundleError, CellContent, CellValue, DocumentEdit, Limits, Package, PackageError, PartName,
    RestoredBundle, Revision, WorkbookBundle, WorkbookDocument, part_role_from_wire,
};

impl WorkbookBundle {
    pub(super) fn restore_validated(
        &self,
        validated: ValidatedBundle,
        limit_override: Option<&Limits>,
    ) -> Result<RestoredBundle, BundleError> {
        self.restore_validated_parts(
            validated,
            limit_override,
            self.manifest.clone(),
            self.blobs.clone(),
        )
    }

    pub(super) fn into_restore_validated(
        self,
        mut validated: ValidatedBundle,
        limit_override: Option<&Limits>,
    ) -> Result<RestoredBundle, BundleError> {
        let package = if let Some(full) = validated.full.as_mut() {
            let part_metadata = std::mem::take(&mut full.part_metadata);
            Some(self.build_package_with_metadata(part_metadata)?)
        } else {
            None
        };
        let Self {
            manifest, blobs, ..
        } = self;
        finish_restore_validated(validated, limit_override, manifest, blobs, package)
    }

    fn restore_validated_parts(
        &self,
        mut validated: ValidatedBundle,
        limit_override: Option<&Limits>,
        manifest: super::BundleManifestDto,
        blobs: Vec<super::BundleBlob>,
    ) -> Result<RestoredBundle, BundleError> {
        let package = if let Some(full) = validated.full.as_mut() {
            let part_metadata = std::mem::take(&mut full.part_metadata);
            Some(self.build_package_with_metadata(part_metadata)?)
        } else {
            None
        };
        finish_restore_validated(validated, limit_override, manifest, blobs, package)
    }

    fn build_package_with_metadata(
        &self,
        part_metadata: Vec<ZipEntryMetadata>,
    ) -> Result<Package, BundleError> {
        let mut parts = Vec::with_capacity(self.package_entries.len());
        for (entry, metadata) in self.package_entries.iter().zip(part_metadata) {
            let Some(blob) = self.blob(&entry.blob) else {
                return Err(BundleError::MissingBlob {
                    sha256: entry.blob.clone(),
                    referenced_by: format!("package_entry {}", entry.name),
                });
            };
            let name =
                PartName::new(&entry.name).map_err(|error| BundleError::InvalidPartName {
                    name: entry.name.clone(),
                    reason: error.to_string(),
                })?;
            let role = entry.role.as_deref().map(part_role_from_wire).transpose()?;
            let mut part = PackagePart::new(name, blob.bytes.clone()).with_metadata(metadata);
            if let Some(content_type) = &entry.content_type {
                part = part.with_content_type(content_type.clone());
            }
            if let Some(role) = role {
                part = part.with_role(role);
            }
            if entry.dirty {
                part.mark_dirty();
            }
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

fn finish_restore_validated(
    validated: ValidatedBundle,
    limit_override: Option<&Limits>,
    manifest: super::BundleManifestDto,
    blobs: Vec<super::BundleBlob>,
    package: Option<Package>,
) -> Result<RestoredBundle, BundleError> {
    let ValidatedBundle {
        nodes,
        edges,
        capabilities,
        fidelity,
        diagnostics,
        full,
    } = validated;
    let Some(ValidatedFullBundle {
        workbook,
        stored_limits,
        parsed_changes,
        parsed_overlays,
        part_metadata: _,
        computation,
    }) = full
    else {
        return Ok(RestoredBundle {
            manifest,
            package: None,
            workbook: None,
            document: None,
            nodes,
            edges,
            blobs,
            read_only: true,
            capabilities,
            fidelity,
            diagnostics,
            computation: None,
        });
    };
    let Some(document_dto) = &manifest.document else {
        return Err(BundleError::invalid_field(
            "manifest",
            "document",
            "full bundle requires document state",
        ));
    };
    let Some(package) = package else {
        return Err(BundleError::invalid_field(
            "manifest",
            "package",
            "full bundle requires package state",
        ));
    };
    let effective_limits = match limit_override {
        Some(limits) => limits.clone(),
        None => stored_limits,
    };

    let mut document = if parsed_changes.is_empty() {
        WorkbookDocument::new_with_revision(
            package,
            workbook,
            effective_limits,
            Revision::new(document_dto.baseline_revision),
        )?
    } else {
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
            let edit = current.as_ref().map(|cell| {
                match cell.content() {
                    // Clear keeps the baseline style. The comparison below
                    // rejects a blank with any other style or metadata.
                    CellContent::Value(CellValue::Empty) => {
                        DocumentEdit::clear(sheet.clone(), *addr)
                    }
                    CellContent::Value(value) => {
                        DocumentEdit::set_value(sheet.clone(), *addr, value.clone())
                    }
                    CellContent::Formula(formula) => {
                        DocumentEdit::set_formula(sheet.clone(), *addr, (**formula).clone())
                    }
                }
            });
            match edit {
                Some(edit) => document.apply_edit(edit),
                None => document.remove_cell(sheet, *addr),
            }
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
        document
    };

    if document.revision().get() != manifest.revision {
        document = document.with_revision_preserving_baseline(Revision::new(manifest.revision));
    }
    for (sheet, addr, value, kind) in parsed_overlays {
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
    Ok(RestoredBundle {
        manifest,
        package: Some(package_out),
        workbook: Some(workbook_out),
        document: Some(document),
        nodes,
        edges,
        blobs,
        read_only: false,
        capabilities,
        fidelity,
        diagnostics,
        computation,
    })
}
