//! Edited-workbook emission (F0 pass-through and F1 lossless patching).
//!
//! [`emit_document`] consults a [`WorkbookDocument`]'s committed change set and
//! package. With no committed edits (including docs with runtime-only
//! overlays) the original archive bytes are returned exactly (F0). With
//! committed edits, only affected worksheet parts are patched surgically and
//! all other parts are copied raw by the package writer; calc-affecting edits
//! also patch `workbook.xml` `calcPr` and safely remove `calcChain.xml` plus
//! its relationship/content-type override. Every operation is transactional:
//! unsupported edits fail closed with typed errors and no bytes are emitted.

mod names;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use teburu_core::{
    CellAddr, CellChange, Limits, Package, PartName, PartRole, SheetId, WorkbookDocument,
    sha256_hex,
};

use crate::calc::{find_calc_chain_parts, patch_workbook_calc_pr, remove_calc_chain};
use crate::error::{OoxmlError, OoxmlResult};
use crate::lossless::replace_part_payload_preserving_metadata;
use crate::opc::{RelationshipTarget, parse_relationships, source_for_relationships_part};
use crate::options::{CachedValueMode, EmitOptions};
use crate::package::OoxmlPackage;
use crate::worksheet::{WorksheetChange, patch_worksheet_with_changes, resolve_worksheet_parts};
use crate::writer::emit_package;

/// One changed formula cell rejected by `WriteComputed` eligibility checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteComputedIssue {
    /// Sheet containing the cell.
    pub sheet: SheetId,
    /// Target cell address.
    pub addr: CellAddr,
    /// Stable rejection reason.
    pub reason: &'static str,
}

/// Result of checking whether `CachedValueMode::WriteComputed` is safe for a
/// document's changed formula cells.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteComputedEligibility {
    /// Whether every changed formula cell is eligible for computed-cache output.
    pub eligible: bool,
    /// Deterministic list of rejected cells/reasons.
    pub issues: Vec<WriteComputedIssue>,
}

/// Checks whether writing caller-supplied computed caches is safe for every
/// changed formula cell in `document`.
///
/// `WriteComputed` is fail-closed for changed formula cells carrying `cm`/`vm`
/// metadata, for conversions of shared/array/data-table/dynamic formula
/// forms, and for formulas/caches that violate formula or cell encoding
/// rules.
///
/// # Errors
///
/// Returns [`OoxmlError`] for invalid limits, formula parse/limit failures, or
/// cached-value encoding failures that are structural errors rather than
/// eligibility policy rejections.
pub fn check_write_computed_eligibility(
    document: &WorkbookDocument,
    limits: &Limits,
) -> OoxmlResult<WriteComputedEligibility> {
    validate_limits(limits)?;
    let mut issues = Vec::new();
    for change in document.changes().iter() {
        let Some(current) = change.current() else {
            continue;
        };
        let Some(formula) = current.formula() else {
            continue;
        };
        let mut rejected = false;
        if current.metadata_cm().is_some() || current.metadata_vm().is_some() {
            issues.push(WriteComputedIssue {
                sheet: change.sheet().clone(),
                addr: change.addr(),
                reason: "changed formula cell carries cm/vm metadata; cached computed writes are fail-closed",
            });
            rejected = true;
        }
        if !formula.kind().is_normal() {
            issues.push(WriteComputedIssue {
                sheet: change.sheet().clone(),
                addr: change.addr(),
                reason: "complex/shared/array/data-table/dynamic formula forms are not WriteComputed-safe",
            });
            rejected = true;
        }
        if let Some(baseline) = change.baseline().and_then(teburu_core::Cell::formula)
            && !baseline.kind().is_normal()
        {
            issues.push(WriteComputedIssue {
                sheet: change.sheet().clone(),
                addr: change.addr(),
                reason: "cell was converted from a shared/array/data-table/dynamic formula; cached computed writes are not enabled for conversions",
            });
            rejected = true;
        }
        if rejected {
            continue;
        }
        // Validate canonical formula parse and cached cache encoding now so
        // structural errors are returned as typed errors before any bytes are
        // produced.
        let _ = crate::lossless::plan_cell_write(
            Some(current),
            change.baseline(),
            CachedValueMode::WriteComputed,
            limits,
        )?;
    }
    let eligible = issues.is_empty();
    Ok(WriteComputedEligibility { eligible, issues })
}

/// Result of [`emit_document`]: emitted archive bytes plus a fidelity report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmittedWorkbook {
    /// Emitted OOXML archive bytes (exact original bytes for an F0 no-op).
    pub bytes: Vec<u8>,
    /// Structured fidelity/emission report.
    pub report: EmissionReport,
}

impl EmittedWorkbook {
    /// Returns the emitted archive bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Returns the emitted byte length.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Returns whether the emitted bytes are empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Consumes the result and returns the archive bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Returns the fidelity/emission report.
    #[must_use]
    pub const fn report(&self) -> &EmissionReport {
        &self.report
    }
}

/// Archive and report from [`emit_document_borrowed`]. Pass-through bytes
/// borrow the document's archive. Rebuilt archives own their bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmittedWorkbookView<'a> {
    /// Original or rebuilt OOXML archive.
    pub bytes: Cow<'a, [u8]>,
    /// Full fidelity report, including both archive hashes.
    pub report: EmissionReport,
}

impl EmittedWorkbookView<'_> {
    /// Detaches the result from the document. Copies only borrowed bytes.
    #[must_use]
    pub fn into_owned(self) -> EmittedWorkbook {
        EmittedWorkbook {
            bytes: self.bytes.into_owned(),
            report: self.report,
        }
    }
}

/// Kind of part-level change relative to the input package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartModificationKind {
    /// Existing part payload/metadata changed.
    Modified,
    /// New part inserted.
    Added,
    /// Existing part removed (for example a stale `calcChain.xml`).
    Removed,
}

impl PartModificationKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Removed => "removed",
        }
    }
}

impl std::fmt::Display for PartModificationKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One modified, added, or removed package part with before/after hashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifiedPart {
    /// Canonical part name.
    pub part: String,
    /// Modification kind.
    pub kind: PartModificationKind,
    /// Lowercase SHA-256 of the input payload, if the part existed.
    pub before_sha256: Option<String>,
    /// Lowercase SHA-256 of the emitted payload, if the part still exists.
    pub after_sha256: Option<String>,
}

/// Kind of committed cell change reported by emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangedCellKind {
    /// Cell inserted relative to the imported baseline.
    Added,
    /// Existing cell content changed.
    Updated,
    /// Baseline cell removed/cleared.
    Removed,
}

impl ChangedCellKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Updated => "updated",
            Self::Removed => "removed",
        }
    }
}

impl std::fmt::Display for ChangedCellKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A committed changed cell address included in the emission report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedCell {
    /// Stable sheet id.
    pub sheet: SheetId,
    /// Human-readable sheet name at import/emission time.
    pub sheet_name: String,
    /// Changed cell address.
    pub addr: CellAddr,
    /// Change kind relative to the imported baseline.
    pub kind: ChangedCellKind,
}

impl std::fmt::Display for ChangedCell {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}!{}", self.sheet_name, self.addr)
    }
}

/// Fidelity report returned with emitted workbook bytes.
///
/// `f0_byte_identical`/`output_equals_original` are true when the output bytes
/// equal the stored original archive exactly. `pass_through` is true when the
/// F0 no-op path returned the original bytes without any patching/re-packaging.
/// Desktop-Excel "opens without repair" validation remains a deferred manual
/// acceptance item (`excel_acceptance_verified` is always false).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmissionReport {
    /// Output equals the stored original archive bytes exactly (F0 guarantee).
    pub f0_byte_identical: bool,
    /// Alias of [`Self::f0_byte_identical`], phrased as output/original equality.
    pub output_equals_original: bool,
    /// True when the no-op F0 path returned the original archive unchanged.
    pub pass_through: bool,
    /// SHA-256 of the original archive bytes, if present.
    pub original_archive_sha256: Option<String>,
    /// SHA-256 of the emitted archive bytes.
    pub output_sha256: String,
    /// Modified/added/removed parts relative to the input package.
    pub modified_parts: Vec<ModifiedPart>,
    /// Names of removed parts in deterministic order.
    pub removed_parts: Vec<String>,
    /// Committed changed cells in deterministic workbook/address order.
    pub changed_cells: Vec<ChangedCell>,
    /// Opaque features/parts preserved verbatim (from the document fidelity report).
    pub preserved_opaque_features: Vec<String>,
    /// Preservation/emission notes.
    pub notes: Vec<String>,
    /// Warnings (currently informational; never hides a fail-closed error).
    pub warnings: Vec<String>,
    /// Whether a `vbaProject.bin` part was present and preserved byte-for-byte.
    pub vba_project_preserved: bool,
    /// SHA-256 of the preserved VBA project bytes, if present.
    pub vba_project_sha256: Option<String>,
    /// Whether `xl/workbook.xml` `calcPr` bytes were patched.
    pub calc_metadata_updated: bool,
    /// Whether a stale `calcChain.xml` part/relationships/override were removed.
    pub calc_chain_removed: bool,
    /// Whether the workbook was marked for recalculation (calc-affecting edits).
    pub recalc_marked: bool,
    /// Cached-value mode used for changed formula cells.
    pub cached_values: CachedValueMode,
    /// Always false in this milestone: desktop Excel acceptance is deferred.
    pub excel_acceptance_verified: bool,
}

impl EmissionReport {
    /// Returns canonical names of modified, added, and removed parts.
    #[must_use]
    pub fn modified_part_names(&self) -> Vec<&str> {
        self.modified_parts
            .iter()
            .map(|part| part.part.as_str())
            .collect()
    }

    /// Returns changed cell addresses formatted as `SheetName!A1`.
    #[must_use]
    pub fn changed_cell_addresses(&self) -> Vec<String> {
        self.changed_cells.iter().map(ToString::to_string).collect()
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ReportFlags {
    pass_through: bool,
    calc_metadata_updated: bool,
    calc_chain_removed: bool,
    recalc_marked: bool,
}

/// Emits a workbook document using explicit options and limits.
///
/// - No committed changes (including overlay-only documents) on a pristine
///   package: returns the original archive bytes exactly (F0), never
///   patching or repackaging.
/// - Committed edits: applies only affected cell changes to worksheet XML via
///   the surgical lossless patcher, updates `calcPr`/removes `calcChain.xml`
///   for calc-affecting edits, and raw-copies every other untouched part
///   (shared strings, styles, VBA, charts, pivots, drawings, unknown parts).
/// - Unsupported edits (complex/shared/array/data-table/dynamic formulas,
///   signed-document edit blockers, malformed/missing worksheets, unprovable
///   ordering layouts, or exceeded limits) fail closed with typed errors and
///   do not emit bytes or mutate the document.
///
/// # Errors
///
/// Returns typed [`OoxmlError`] values for invalid limits, blocked fidelity,
/// unsupported edits/layouts, malformed XML, missing sheet/workbook parts,
/// cell-value encoding failures, or package writer/limit failures.
pub fn emit_document(
    document: &WorkbookDocument,
    options: EmitOptions,
    limits: &Limits,
) -> OoxmlResult<EmittedWorkbook> {
    emit_document_borrowed(document, options, limits).map(EmittedWorkbookView::into_owned)
}

/// Emits the same bytes and report as [`emit_document`], borrowing the original
/// archive for pass-through. Edits and package rewrites produce owned bytes.
///
/// # Errors
///
/// Returns the same validation, patching and writer errors as [`emit_document`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "matches the owned emission API"
)]
pub fn emit_document_borrowed<'a>(
    document: &'a WorkbookDocument,
    options: EmitOptions,
    limits: &Limits,
) -> OoxmlResult<EmittedWorkbookView<'a>> {
    let baseline = document.package();

    // F0: no committed changes and pristine package -> exact original bytes.
    if !document.has_committed_edits()
        && baseline.is_pristine()
        && let Some(bytes) = baseline.original_archive()
    {
        validate_limits(limits)?;
        let report = build_report(
            document,
            baseline,
            baseline,
            bytes,
            &options,
            &[],
            ReportFlags {
                pass_through: true,
                ..ReportFlags::default()
            },
        );
        return Ok(EmittedWorkbookView {
            bytes: Cow::Borrowed(bytes),
            report,
        });
    }

    // No committed changes, but the package itself was mutated directly or has
    // no original archive. Package writer F1 path only; no cell patching.
    if !document.has_committed_edits() {
        validate_limits(limits)?;
        let bytes = emit_package(baseline, limits)?;
        let mut modified_parts = Vec::new();
        for part in baseline.dirty_parts() {
            modified_parts.push(ModifiedPart {
                part: part.name().to_string(),
                kind: PartModificationKind::Modified,
                before_sha256: None,
                after_sha256: Some(sha256_hex(part.payload())),
            });
        }
        for removed in baseline.removed_parts() {
            modified_parts.push(ModifiedPart {
                part: removed.to_string(),
                kind: PartModificationKind::Removed,
                before_sha256: None,
                after_sha256: None,
            });
        }
        let mut report = build_report(
            document,
            baseline,
            baseline,
            &bytes,
            &options,
            &modified_parts,
            ReportFlags::default(),
        );
        report.removed_parts = baseline
            .removed_parts()
            .iter()
            .map(ToString::to_string)
            .collect();
        return Ok(EmittedWorkbookView {
            bytes: Cow::Owned(bytes),
            report,
        });
    }

    validate_limits(limits)?;
    if let Some(blocker) = document.fidelity().edit_blockers().first() {
        return Err(OoxmlError::UnsupportedEdit {
            detail: format!("edits blocked by fidelity report: {blocker}"),
        });
    }
    if options.cached_values == CachedValueMode::WriteComputed {
        let eligibility = check_write_computed_eligibility(document, limits)?;
        if !eligibility.eligible {
            let first = &eligibility.issues[0];
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "write_computed eligibility failed for {} cell(s): {}!{}: {}",
                    eligibility.issues.len(),
                    first.sheet,
                    first.addr,
                    first.reason
                ),
            });
        }
    }

    let workbook_part = find_workbook_part(baseline)?;
    let sheet_parts = resolve_worksheet_parts(
        baseline,
        &workbook_part,
        document.workbook().sheets(),
        limits,
    )?;

    let mut grouped_changes: BTreeMap<SheetId, Vec<&CellChange>> = BTreeMap::new();
    for change in document.changes().iter() {
        grouped_changes
            .entry(change.sheet().clone())
            .or_default()
            .push(change);
    }

    let baseline_vba = baseline.vba_project_bytes().map(<[u8]>::to_vec);
    let mut working = baseline.clone();

    for sheet in document.workbook().sheets() {
        let Some(sheet_changes) = grouped_changes.get(sheet.id()) else {
            continue;
        };
        if !sheet.kind().is_worksheet() {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cannot apply cell edits to non-worksheet sheet {:?} ({})",
                    sheet.name().as_str(),
                    sheet.kind()
                ),
            });
        }
        let part_name = sheet_parts
            .get(sheet.id())
            .ok_or_else(|| OoxmlError::InvalidWorkbook {
                part: workbook_part.to_string(),
                detail: format!(
                    "sheet {:?} has no worksheet part relationship",
                    sheet.name().as_str()
                ),
            })?;
        let baseline_part = baseline
            .part(part_name)
            .ok_or_else(|| OoxmlError::PartNotFound {
                name: part_name.to_string(),
            })?;
        let mut worksheet_changes: Vec<WorksheetChange<'_>> = Vec::new();
        for change in sheet_changes {
            worksheet_changes.push(WorksheetChange {
                addr: change.addr(),
                baseline: change.baseline(),
                current: change.current(),
            });
        }
        worksheet_changes.sort_by_key(|change| change.addr);
        let patched = patch_worksheet_with_changes(
            part_name.as_str(),
            baseline_part.payload(),
            &worksheet_changes,
            &options,
            limits,
        )?;
        if patched != baseline_part.payload() {
            replace_part_payload_preserving_metadata(&mut working, part_name, patched)?;
        }
    }

    let names_changed = !document.changed_name_indices().is_empty();
    if names_changed {
        let original = working
            .part(&workbook_part)
            .ok_or_else(|| OoxmlError::PartNotFound {
                name: workbook_part.to_string(),
            })?;
        let patched =
            names::patch_names(document, workbook_part.as_str(), original.payload(), limits)?;
        replace_part_payload_preserving_metadata(&mut working, &workbook_part, patched)?;
    }
    let calc_chain_parts = find_calc_chain_parts(&working, limits)?;
    let calc_affecting = names_changed || changes_affect_calculation(document, &calc_chain_parts);
    let mut flags = ReportFlags::default();
    let mut notes = Vec::new();
    if calc_affecting {
        let workbook_payload = working
            .part(&workbook_part)
            .map(|part| part.payload().to_vec())
            .ok_or_else(|| OoxmlError::PartNotFound {
                name: workbook_part.to_string(),
            })?;
        if let Some(patched_calc_pr) =
            patch_workbook_calc_pr(workbook_part.as_str(), &workbook_payload, limits)?
        {
            replace_part_payload_preserving_metadata(
                &mut working,
                &workbook_part,
                patched_calc_pr,
            )?;
            flags.calc_metadata_updated = true;
            push_unique(
                &mut notes,
                "calcPr patched with fullCalcOnLoad=1 and forceFullCalc=1; calcMode/iterative settings and all other workbook XML bytes preserved".to_owned(),
            );
        } else {
            push_unique(
                &mut notes,
                "calcPr already marks full recalculation; no calcPr edit required".to_owned(),
            );
        }
        let removed = remove_calc_chain(&mut working, &calc_chain_parts, limits)?;
        if !removed.is_empty() {
            flags.calc_chain_removed = true;
            let names = removed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            push_unique(
                &mut notes,
                format!(
                    "removed stale calculation chain part(s) with relationships/content-type override: {names}"
                ),
            );
        }
        flags.recalc_marked = true;
    }
    if let Some(before) = &baseline_vba {
        match working.vba_project_bytes() {
            Some(after) if after == before.as_slice() => {}
            Some(_) => {
                return Err(OoxmlError::VbaProjectReadOnly {
                    detail: "internal emission attempted to modify vbaProject.bin bytes".to_owned(),
                });
            }
            None => {
                return Err(OoxmlError::VbaProjectReadOnly {
                    detail: "internal emission removed vbaProject.bin".to_owned(),
                });
            }
        }
    }
    let bytes = emit_package(&working, limits)?;
    let mut modified_parts = diff_packages(baseline, &working);
    modified_parts.sort_by(|left, right| {
        left.part
            .cmp(&right.part)
            .then_with(|| left.kind.as_str().cmp(right.kind.as_str()))
    });
    let mut report = build_report(
        document,
        baseline,
        &working,
        &bytes,
        &options,
        &modified_parts,
        flags,
    );
    for note in notes {
        push_unique(&mut report.notes, note);
    }
    if baseline.content_types_part().is_some()
        && baseline
            .parts()
            .iter()
            .any(|part| matches!(part.role(), Some(PartRole::SharedStrings)))
    {
        push_unique(
            &mut report.notes,
            "sharedStrings.xml preserved byte-for-byte; new/edited strings are written as inlineStr cells".to_owned(),
        );
    }
    Ok(EmittedWorkbookView {
        bytes: Cow::Owned(bytes),
        report,
    })
}

/// Convenience wrapper around [`emit_document`] using [`EmitOptions::default`].
///
/// # Errors
///
/// Returns the same typed errors as [`emit_document`].
pub fn emit_document_with_default_options(
    document: &WorkbookDocument,
    limits: &Limits,
) -> OoxmlResult<EmittedWorkbook> {
    emit_document(document, EmitOptions::default(), limits)
}

fn validate_limits(limits: &Limits) -> OoxmlResult<()> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })
}

fn push_unique(target: &mut Vec<String>, value: String) {
    if !target.contains(&value) {
        target.push(value);
    }
}

pub(crate) fn find_workbook_part(package: &Package) -> OoxmlResult<PartName> {
    let role_parts: Vec<PartName> = package
        .parts()
        .iter()
        .filter(|part| matches!(part.role(), Some(PartRole::Workbook)))
        .map(|part| part.name().clone())
        .collect();
    if role_parts.len() == 1 {
        return Ok(role_parts[0].clone());
    }
    if role_parts.len() > 1 {
        return Err(OoxmlError::InvalidWorkbook {
            part: role_parts[0].to_string(),
            detail: "multiple workbook main parts".to_owned(),
        });
    }
    if let Some(part) = package.part_by_name("xl/workbook.xml") {
        return Ok(part.name().clone());
    }
    if let Some(root_rels) = package.root_relationships_part() {
        let source = source_for_relationships_part(root_rels.name())
            .ok_or(OoxmlError::MissingWorkbookPart)?;
        let relationships = parse_relationships(
            root_rels.name(),
            source,
            root_rels.payload(),
            &Limits::default(),
        )?;
        let targets: Vec<PartName> = relationships
            .items()
            .iter()
            .filter(|relationship| relationship.type_ends_with("/officeDocument"))
            .filter_map(|relationship| match relationship.target() {
                RelationshipTarget::Internal(part) => Some(part.clone()),
                RelationshipTarget::External(_) => None,
            })
            .collect();
        if targets.len() == 1 {
            return Ok(targets[0].clone());
        }
        if targets.len() > 1 {
            return Err(OoxmlError::AmbiguousWorkbookRelationship {
                count: targets.len(),
            });
        }
    }
    Err(OoxmlError::MissingWorkbookPart)
}

fn workbook_has_formulas(document: &WorkbookDocument) -> bool {
    document.workbook().sheets().iter().any(|sheet| {
        sheet
            .data()
            .iter_compact()
            .any(|(_, cell)| cell.formula().is_some())
    })
}

fn changes_affect_calculation(
    document: &WorkbookDocument,
    calc_chain_parts: &BTreeSet<PartName>,
) -> bool {
    if !calc_chain_parts.is_empty() {
        return true;
    }
    if document.changes().iter().any(|change| {
        change
            .baseline()
            .is_some_and(|cell| cell.formula().is_some())
            || change
                .current()
                .is_some_and(|cell| cell.formula().is_some())
    }) {
        return true;
    }
    workbook_has_formulas(document)
}

fn diff_packages(baseline: &Package, working: &Package) -> Vec<ModifiedPart> {
    let mut result = Vec::new();
    for before in baseline.parts() {
        match working.part(before.name()) {
            None => result.push(ModifiedPart {
                part: before.name().to_string(),
                kind: PartModificationKind::Removed,
                before_sha256: Some(sha256_hex(before.payload())),
                after_sha256: None,
            }),
            Some(after) => {
                let payload_differs = before.payload() != after.payload();
                let metadata_differs = before.metadata() != after.metadata();
                let role_differs = before.role() != after.role();
                let content_type_differs = before.content_type() != after.content_type();
                if payload_differs || metadata_differs || role_differs || content_type_differs {
                    result.push(ModifiedPart {
                        part: before.name().to_string(),
                        kind: PartModificationKind::Modified,
                        before_sha256: Some(sha256_hex(before.payload())),
                        after_sha256: Some(sha256_hex(after.payload())),
                    });
                }
            }
        }
    }
    for after in working.parts() {
        if baseline.part(after.name()).is_none() {
            result.push(ModifiedPart {
                part: after.name().to_string(),
                kind: PartModificationKind::Added,
                before_sha256: None,
                after_sha256: Some(sha256_hex(after.payload())),
            });
        }
    }
    result
}

fn build_changed_cells(document: &WorkbookDocument) -> Vec<ChangedCell> {
    let mut changes: Vec<&CellChange> = document.changes().iter().collect();
    changes.sort_by_key(|change| {
        let tab = document
            .workbook()
            .sheet_index(change.sheet())
            .unwrap_or(usize::MAX);
        (
            tab,
            change.addr().row(),
            change.addr().col(),
            change.sheet().to_string(),
        )
    });
    changes
        .into_iter()
        .map(|change| {
            let sheet_name = document.workbook().sheet(change.sheet()).map_or_else(
                || change.sheet().to_string(),
                |sheet| sheet.name().as_str().to_owned(),
            );
            let kind = match (change.baseline(), change.current()) {
                (None, Some(_)) => ChangedCellKind::Added,
                (Some(_), None) => ChangedCellKind::Removed,
                _ => ChangedCellKind::Updated,
            };
            ChangedCell {
                sheet: change.sheet().clone(),
                sheet_name,
                addr: change.addr(),
                kind,
            }
        })
        .collect()
}

fn build_report(
    document: &WorkbookDocument,
    baseline: &Package,
    working: &Package,
    bytes: &[u8],
    options: &EmitOptions,
    modified_parts: &[ModifiedPart],
    flags: ReportFlags,
) -> EmissionReport {
    let original_archive = baseline.original_archive();
    let output_equals_original =
        original_archive.is_some_and(|original| std::ptr::eq(original, bytes) || original == bytes);
    let output_sha256 = sha256_hex(bytes);
    let original_archive_sha256 = if output_equals_original {
        Some(output_sha256.clone())
    } else {
        original_archive.map(sha256_hex)
    };

    let mut preserved_opaque_features = Vec::new();
    for feature in document.fidelity().opaque_features() {
        push_unique(&mut preserved_opaque_features, feature.clone());
    }
    let mut notes = Vec::new();
    for note in document.fidelity().notes() {
        push_unique(&mut notes, note.clone());
    }

    let baseline_vba = baseline.vba_project_bytes();
    let working_vba = working.vba_project_bytes();
    let vba_project_sha256 = baseline_vba.map(sha256_hex);
    let vba_project_preserved = match (baseline_vba, working_vba) {
        (Some(before), Some(after)) => before == after,
        _ => false,
    };

    let changed_cells = build_changed_cells(document);
    let removed_parts = modified_parts
        .iter()
        .filter(|part| part.kind == PartModificationKind::Removed)
        .map(|part| part.part.clone())
        .collect();

    if flags.pass_through {
        push_unique(
            &mut notes,
            "no committed edits: original archive returned byte-for-byte (F0 pass-through)"
                .to_owned(),
        );
    }
    match options.cached_values {
        CachedValueMode::PreserveCached => push_unique(
            &mut notes,
            "cached-values mode preserve_cached: untouched formula caches preserved; changed formulas do not fabricate caches".to_owned(),
        ),
        CachedValueMode::WriteComputed => push_unique(
            &mut notes,
            "cached-values mode write_computed: eligibility verified (normal formulas, no cm/vm metadata/conversions); caller-supplied Formula::cached_value results written for changed formulas".to_owned(),
        ),
        CachedValueMode::MarkRecalc => push_unique(
            &mut notes,
            "cached-values mode mark_recalc: changed formula cells written without cached <v> values".to_owned(),
        ),
    }
    if vba_project_preserved {
        push_unique(
            &mut notes,
            "vbaProject.bin bytes preserved verbatim; macros are never rewritten or executed"
                .to_owned(),
        );
    }
    push_unique(
        &mut notes,
        "own structural checks only; opens-in-Excel-without-repair acceptance remains deferred"
            .to_owned(),
    );

    EmissionReport {
        f0_byte_identical: output_equals_original,
        output_equals_original,
        pass_through: flags.pass_through,
        original_archive_sha256,
        output_sha256,
        modified_parts: modified_parts.to_vec(),
        removed_parts,
        changed_cells,
        preserved_opaque_features,
        notes,
        warnings: Vec::new(),
        vba_project_preserved,
        vba_project_sha256,
        calc_metadata_updated: flags.calc_metadata_updated,
        calc_chain_removed: flags.calc_chain_removed,
        recalc_marked: flags.recalc_marked,
        cached_values: options.cached_values,
        excel_acceptance_verified: false,
    }
}

/// Compatibility helper for callers that already hold an [`OoxmlPackage`]:
/// emits its underlying package with F0/F1 semantics when no document edits are
/// involved.
///
/// # Errors
///
/// Returns typed package emission errors.
pub fn emit_package_only(package: &OoxmlPackage, limits: &Limits) -> OoxmlResult<EmittedWorkbook> {
    let bytes = package.emit_with_limits(limits)?;
    let original_archive = package.original_archive();
    let original_sha = original_archive.map(sha256_hex);
    let output_sha = sha256_hex(&bytes);
    let output_equals_original =
        original_archive.is_some_and(|original| original == bytes.as_slice());
    let report = EmissionReport {
        f0_byte_identical: output_equals_original,
        output_equals_original,
        pass_through: package.is_pristine(),
        original_archive_sha256: original_sha,
        output_sha256: output_sha,
        modified_parts: package
            .package()
            .dirty_parts()
            .map(|part| ModifiedPart {
                part: part.name().to_string(),
                kind: PartModificationKind::Modified,
                before_sha256: None,
                after_sha256: Some(sha256_hex(part.payload())),
            })
            .collect(),
        removed_parts: package
            .package()
            .removed_parts()
            .iter()
            .map(ToString::to_string)
            .collect(),
        changed_cells: Vec::new(),
        preserved_opaque_features: Vec::new(),
        notes: vec![
            "package-level emission only; no semantic document changes were applied".to_owned(),
        ],
        warnings: Vec::new(),
        vba_project_preserved: package.vba_project_bytes().is_some(),
        vba_project_sha256: package.vba_project_bytes().map(sha256_hex),
        calc_metadata_updated: false,
        calc_chain_removed: false,
        recalc_marked: false,
        cached_values: CachedValueMode::PreserveCached,
        excel_acceptance_verified: false,
    };
    Ok(EmittedWorkbook { bytes, report })
}
