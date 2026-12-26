//! Semantic import of OOXML SpreadsheetML packages into the core model.
//!
//! The import layer never mutates the package: parsed parts stay untouched in
//! the package for F0/F1 lossless emission, while the semantic [`Workbook`]
//! captures the modeled subset (sheets, cells, formulas, shared strings,
//! defined names, calculation settings, tables, and external-link references).
//!
//! Unmodeled constructs (drawings, charts, pivots, extensions, styles,
//! unknown parts, and cached external-link data) remain raw in the package and
//! are reported through [`teburu_core::FidelityReport`].

mod external_links;
mod metadata;
mod rich_text;
mod shared_strings;
mod sheet;
mod tables;
mod workbook;

pub(crate) use metadata::parse_dynamic_array_metadata;
pub(crate) use workbook::parse_workbook_model;

use std::borrow::Cow;

use teburu_core::LimitError;
use teburu_core::{
    FidelityReport, Limits, Package, PartName, PartRole, Workbook, WorkbookDocument, WorkbookId,
};

use crate::error::{OoxmlError, OoxmlResult};
use crate::opc::RelationshipTarget;
use crate::package::OoxmlPackage;

/// Imports the semantic workbook model from a validated OOXML package.
///
/// The package is not modified; every raw part remains available for lossless
/// emission. Parsing is parse-only: VBA projects are never read or executed and
/// external links are never followed.
///
/// # Errors
///
/// Returns a typed [`OoxmlError`] for invalid limits, malformed workbook,
/// shared-strings, worksheet, table, or external-link XML, missing or invalid
/// relationships, cell-limit violations, unsupported cell types/error literals,
/// or core workbook validation failures (for example duplicate sheet names or
/// no visible sheet).
///
/// # Examples
///
/// ```no_run
/// use teburu_core::Limits;
/// use teburu_ooxml::{OoxmlPackage, import_workbook};
///
/// # fn run(package: &OoxmlPackage) -> Result<(), teburu_ooxml::OoxmlError> {
/// let workbook = import_workbook(package, &Limits::default())?;
/// assert!(!workbook.sheets().is_empty());
/// # Ok(())
/// # }
/// ```
pub fn import_workbook(package: &OoxmlPackage, limits: &Limits) -> OoxmlResult<Workbook> {
    validate_limits(limits)?;
    validate_package_limits(package, limits)?;
    parse_workbook_model(&mut Cow::Borrowed(package), limits, None)
}

/// Imports a workbook and wraps it with the untouched package in a
/// [`WorkbookDocument`].
///
/// The document package is a clone of the borrowed package, preserving its
/// pristine/dirty state and original archive bytes. Fidelity and capability
/// reports are populated from the package and semantic model; a pristine
/// package yields an F0-eligible document.
///
/// # Errors
///
/// Returns any error from [`import_workbook`] or core document construction.
pub fn import_document(package: &OoxmlPackage, limits: &Limits) -> OoxmlResult<WorkbookDocument> {
    import_document_owned(package.clone(), limits)
}

/// Consuming variant used by [`OoxmlPackage::into_document`], avoiding a
/// package clone.
pub(crate) fn import_document_owned(
    package: OoxmlPackage,
    limits: &Limits,
) -> OoxmlResult<WorkbookDocument> {
    validate_limits(limits)?;
    validate_package_limits(&package, limits)?;
    let mut source = Cow::Owned(package);
    let workbook = parse_workbook_model(&mut source, limits, None)?;
    finish_document(source.into_owned(), workbook, limits)
}

pub(crate) fn finish_document(
    package: OoxmlPackage,
    workbook: Workbook,
    limits: &Limits,
) -> OoxmlResult<WorkbookDocument> {
    let fidelity = build_fidelity_report(&package);
    let protection = edit_protection(&package);
    let core_package = package.into_package();
    build_document(core_package, workbook, fidelity, protection, limits)
}

fn build_document(
    package: Package,
    workbook: Workbook,
    fidelity: FidelityReport,
    protection: teburu_core::EditProtection,
    limits: &Limits,
) -> OoxmlResult<WorkbookDocument> {
    validate_limits(limits)?;
    let mut document = WorkbookDocument::new(package, workbook, limits.clone())
        .map_err(|error| OoxmlError::Document { error })?;
    document.set_fidelity(fidelity);
    document.set_edit_protection(protection);
    Ok(document)
}

fn edit_protection(package: &OoxmlPackage) -> teburu_core::EditProtection {
    let capabilities = package.capabilities();
    if capabilities.has_irm_protection {
        teburu_core::EditProtection::Irm
    } else if capabilities.has_signatures {
        teburu_core::EditProtection::DigitalSignature
    } else {
        teburu_core::EditProtection::None
    }
}

/// Builds the core fidelity report from the OOXML capability snapshot.
///
/// Preserved-only features are listed as opaque feature tags; opaque package
/// parts are reported by part name. Digital signatures block lossless edits
/// because any edit invalidates them.
pub(crate) fn build_fidelity_report(package: &OoxmlPackage) -> FidelityReport {
    let capabilities = package.capabilities();
    let mut report = FidelityReport::new();

    if capabilities.has_charts {
        report.add_opaque_feature("charts");
    }
    if capabilities.has_drawings {
        report.add_opaque_feature("drawings");
    }
    if capabilities.has_pivot_tables {
        report.add_opaque_feature("pivot_tables");
    }
    if capabilities.has_pivot_caches {
        report.add_opaque_feature("pivot_caches");
    }
    if capabilities.has_slicers {
        report.add_opaque_feature("slicers");
    }
    if capabilities.has_connections {
        report.add_opaque_feature("connections");
    }
    if capabilities.has_query_tables {
        report.add_opaque_feature("query_tables");
    }
    if capabilities.has_comments {
        report.add_opaque_feature("comments");
    }
    if capabilities.has_threaded_comments {
        report.add_opaque_feature("threaded_comments");
    }
    if capabilities.has_custom_xml {
        report.add_opaque_feature("custom_xml");
    }
    if capabilities.has_active_x {
        report.add_opaque_feature("active_x");
    }
    if capabilities.has_web_extensions {
        report.add_opaque_feature("web_extensions");
    }
    if capabilities.has_external_links {
        report.add_opaque_feature("external_link_cached_data");
        report.add_note("external links are modeled by reference only and are never followed");
    }
    if capabilities.has_vba_project {
        report.add_opaque_feature("vba_project");
        report.add_note(
            "VBA project bytes are preserved read-only and macros are never executed on import",
        );
    }
    if capabilities.has_signatures {
        report.add_opaque_feature("digital_signatures");
        report.add_edit_blocker(
            "digital signature present: edits would invalidate the package signature",
        );
    }
    if capabilities.has_irm_protection {
        report.add_opaque_feature("irm_protection");
        report.add_edit_blocker(
            "IRM protection present: edits are refused by default (pass-through only)",
        );
        report.add_note(
            "IRM-protected workbook: F0 pass-through only unless protection is cleared explicitly",
        );
    }
    if capabilities.has_metadata {
        report.add_opaque_feature("formula_metadata");
        report.add_note("metadata.xml/cm/vm preserved verbatim; metadata rewrites are fail-closed");
    }
    for part in &capabilities.opaque_parts {
        report.add_opaque_feature(format!("opaque_part:{part}"));
    }
    report
}

pub(crate) fn validate_limits(limits: &Limits) -> OoxmlResult<()> {
    limits.validate().map_err(|error| match error {
        LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })
}

fn validate_package_limits(package: &OoxmlPackage, limits: &Limits) -> OoxmlResult<()> {
    if let Some(archive) = package.original_archive() {
        let size = archive.len() as u64;
        if size > limits.max_archive_bytes {
            return Err(OoxmlError::ArchiveTooLarge {
                size,
                limit: limits.max_archive_bytes,
            });
        }
    }
    let entry_count = package.package().len();
    if entry_count > limits.max_archive_entries as usize {
        return Err(OoxmlError::TooManyEntries {
            count: entry_count,
            limit: limits.max_archive_entries,
        });
    }
    let mut total = 0u64;
    for part in package.package().parts() {
        let size = part.payload_len() as u64;
        if size > limits.max_entry_bytes {
            return Err(OoxmlError::PartTooLarge {
                part: part.name().to_string(),
                size,
                limit: limits.max_entry_bytes,
            });
        }
        total = total.saturating_add(size);
        if total > limits.max_uncompressed_bytes {
            return Err(OoxmlError::TotalUncompressedTooLarge {
                size: total,
                limit: limits.max_uncompressed_bytes,
            });
        }
    }
    Ok(())
}

pub(crate) fn parse_xsd_bool(value: &str) -> Option<bool> {
    match value {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

pub(crate) fn payload_for<'a>(package: &'a OoxmlPackage, part: &PartName) -> OoxmlResult<&'a [u8]> {
    package
        .package()
        .part(part)
        .map(teburu_core::PackagePart::payload)
        .ok_or_else(|| OoxmlError::PartNotFound {
            name: part.to_string(),
        })
}

pub(crate) fn workbook_id(package: &OoxmlPackage, workbook_xml: &[u8]) -> WorkbookId {
    WorkbookId::derive(&[
        b"teburu-ooxml-workbook-v1",
        package.workbook_part().as_str().as_bytes(),
        workbook_xml,
    ])
}

pub(crate) fn find_shared_strings_part(package: &OoxmlPackage) -> OoxmlResult<Option<PartName>> {
    if let Some(relationships) = package.relationships_for_part(package.workbook_part())
        && let Some(relationship) = relationships.by_type_suffix("/sharedStrings").next()
    {
        match relationship.target() {
            RelationshipTarget::Internal(part) => return Ok(Some(part.clone())),
            RelationshipTarget::External(_) => {
                return Err(OoxmlError::InvalidWorkbook {
                    part: package.workbook_part().to_string(),
                    detail: format!(
                        "sharedStrings relationship '{}' must target an internal part",
                        relationship.id()
                    ),
                });
            }
        }
    }
    if let Some(info) = package
        .metadata()
        .parts()
        .iter()
        .find(|part| matches!(part.role(), Some(PartRole::SharedStrings)))
    {
        return Ok(Some(info.name().clone()));
    }
    let fallback =
        PartName::new("xl/sharedStrings.xml").map_err(|error| OoxmlError::InvalidPartName {
            name: "xl/sharedStrings.xml".to_owned(),
            detail: error.to_string(),
        })?;
    if package.package().contains(&fallback) {
        Ok(Some(fallback))
    } else {
        Ok(None)
    }
}
