//! Formula canonicalization, shared-formula member conversion, and formula
//! form/metadata inspection.
//!
//! Newly authored or edited formulas are validated and canonicalized through
//! the shared `teburu-formula` lexer/parser/printer (leading `=` stripping,
//! `_xlfn.`/`_xlws.`/`_xlpm.` metadata prefixes, structured references, array
//! constants, escaping, and parse/AST/depth limits). Untouched formulas are
//! never reparsed or rewritten by emission; their original XML bytes are
//! preserved verbatim.

mod inspect;

pub use inspect::{
    cached_value_kind_name, has_metadata_part, package_has_metadata, write_computed_rejection,
};
use inspect::{inspect_metadata_info, scan_worksheet_formulas};

use std::collections::{BTreeMap, BTreeSet};

use quick_xml::events::{BytesStart, Event};
use teburu_core::{
    CellAddr, CellValue, Formula, FormulaKind, Limits, Package, PartName, PartRole, RangeRef,
    SheetId, WorkbookDocument,
};
use teburu_formula::{ParseError, TranslateFormulaError};

use crate::error::{OoxmlError, OoxmlResult};
use crate::opc::RelationshipTarget;
use crate::package::OoxmlPackage;
use crate::worksheet::{NamespaceScope, is_spreadsheet_namespace, split_qname};
use crate::xml::{append_xml_text, attribute_local_value, visit_xml_events};

/// Converts core resource limits into formula front-end limits.
#[must_use]
pub(crate) fn formula_limits(limits: &Limits) -> teburu_formula::Limits {
    teburu_formula::Limits {
        max_nesting_depth: limits.max_formula_depth.max(1) as usize,
        max_ast_nodes: limits.max_formula_ast_nodes.max(1) as usize,
        ..teburu_formula::Limits::default()
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
fn parse_error_to_ooxml(error: ParseError) -> OoxmlError {
    OoxmlError::InvalidFormula {
        code: error.kind.code(),
        detail: format!(
            "{} at span {}..{} (parse error)",
            error.message, error.span.start, error.span.end
        ),
    }
}

/// Validates and canonicalizes formula text with default formula limits.
///
/// # Errors
///
/// Returns [`OoxmlError::InvalidFormula`] with a stable formula error code.
pub fn canonical_formula_text(raw: &str, limits: &Limits) -> OoxmlResult<String> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })?;
    let body = raw.strip_prefix('=').unwrap_or(raw);
    if body.trim().is_empty() {
        return Err(OoxmlError::InvalidCellValue {
            detail: "formula text cannot be empty".to_owned(),
        });
    }
    let formula_limits = formula_limits(limits);
    teburu_formula::canonical_formula_text_with_limits(raw, &formula_limits)
        .map_err(parse_error_to_ooxml)
}

/// Expands a shared-formula member into a normal formula using the master
/// formula text and the shared `teburu-formula` translation implementation.
///
/// The member cell itself must carry [`FormulaKind::Shared`] with a known
/// master and range, the member must not be the master, the member must lie
/// inside the declared range, and the master must exist on the same sheet with
/// the same shared index and non-empty formula text. Any inconsistency returns
/// a typed fail-closed error.
///
/// # Errors
///
/// Returns [`OoxmlError::SharedFormulaConflict`] for missing/inconsistent
/// shared metadata, [`OoxmlError::InvalidFormula`] for parse/translation
/// failures, or [`OoxmlError::InvalidLimits`].
pub fn expand_shared_formula_member(
    document: &WorkbookDocument,
    sheet: &SheetId,
    addr: CellAddr,
    limits: &Limits,
) -> OoxmlResult<Formula> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })?;
    let sheet_ref = document.sheet(sheet).ok_or_else(|| OoxmlError::Document {
        error: teburu_core::DocumentError::UnknownSheet {
            sheet: sheet.clone(),
        },
    })?;
    let cell = sheet_ref
        .cell(addr)
        .ok_or_else(|| OoxmlError::SharedFormulaConflict {
            detail: format!("cell {addr} does not exist for shared-formula expansion"),
        })?;
    let formula = cell
        .formula()
        .ok_or_else(|| OoxmlError::SharedFormulaConflict {
            detail: format!("cell {addr} does not contain a formula"),
        })?;
    let FormulaKind::Shared {
        index,
        master: Some(master),
        range: Some(range),
    } = formula.kind()
    else {
        return Err(OoxmlError::SharedFormulaConflict {
            detail: format!(
                "cell {addr} lacks shared master/range metadata required for safe conversion"
            ),
        });
    };
    if addr == master {
        return Err(OoxmlError::SharedFormulaConflict {
            detail: format!("cell {addr} is the shared-formula master and cannot be expanded"),
        });
    }
    if !range.contains(addr) {
        return Err(OoxmlError::SharedFormulaConflict {
            detail: format!("cell {addr} lies outside the declared shared-formula range {range}"),
        });
    }
    let master_cell = sheet_ref
        .cell(master)
        .ok_or_else(|| OoxmlError::SharedFormulaConflict {
            detail: format!("shared-formula master cell {master} is missing"),
        })?;
    let master_formula =
        master_cell
            .formula()
            .ok_or_else(|| OoxmlError::SharedFormulaConflict {
                detail: format!("shared-formula master cell {master} has no formula"),
            })?;
    match master_formula.kind() {
        FormulaKind::Shared {
            index: master_index,
            ..
        } if master_index == index => {}
        _ => {
            return Err(OoxmlError::SharedFormulaConflict {
                detail: format!(
                    "shared-formula master cell {master} index does not match member index {index}"
                ),
            });
        }
    }
    if master_formula.raw_text().trim().is_empty() {
        return Err(OoxmlError::SharedFormulaConflict {
            detail: format!("shared-formula master cell {master} has empty formula text"),
        });
    }
    let formula_limits = formula_limits(limits);
    let translated = teburu_formula::expand_shared_formula_with_limits(
        master_formula.raw_text(),
        master.row(),
        master.col(),
        addr.row(),
        addr.col(),
        &formula_limits,
    )
    .map_err(|error| match error {
        TranslateFormulaError::Parse(error) => parse_error_to_ooxml(error),
        TranslateFormulaError::Translate(error) => OoxmlError::InvalidFormula {
            code: error.kind.code(),
            detail: error.to_string(),
        },
    })?;
    let mut expanded = Formula::new(translated.canonical, FormulaKind::Normal);
    expanded.set_cached_value(formula.cached_value().cloned());
    Ok(expanded)
}

/// Converts a shared-formula member cell into an equivalent normal formula
/// through the document's transactional mutation API.
///
/// # Errors
///
/// Returns typed errors for shared metadata conflicts, translation/parse
/// failures, document validation failures, or revision overflow.
pub fn convert_shared_formula_member(
    document: &mut WorkbookDocument,
    sheet: &SheetId,
    addr: CellAddr,
    limits: &Limits,
) -> OoxmlResult<teburu_core::EditOutcome> {
    let expanded = expand_shared_formula_member(document, sheet, addr, limits)?;
    document
        .apply_shared_member_conversion(sheet, addr, expanded)
        .map_err(|error| OoxmlError::Document { error })
}

/// Applies an edit safely to a shared-formula member by converting it to a
/// normal formula.
///
/// - A `SetFormula` with a normal formula is validated by expanding the shared
///   master (ensuring the shared group is consistent/translatable) and then
///   committed as a normal formula.
/// - Scalar value and clear edits on shared members fail closed because
///   removing a member from a rectangular shared group cannot be represented
///   losslessly without rewriting the master range.
/// - Non-shared cells behave like [`WorkbookDocument::apply_edit`].
///
/// # Errors
///
/// Returns typed OOXML/core errors; the document is unchanged on failure.
pub fn apply_edit_safely(
    document: &mut WorkbookDocument,
    edit: teburu_core::DocumentEdit,
    limits: &Limits,
) -> OoxmlResult<teburu_core::EditOutcome> {
    let is_shared = document
        .cell(&edit.sheet, edit.addr)
        .and_then(|cell| cell.formula())
        .is_some_and(|formula| formula.kind().is_shared());
    if !is_shared {
        return document
            .apply_edit(edit)
            .map_err(|error| OoxmlError::Document { error });
    }
    match edit.edit {
        teburu_core::CellEdit::SetFormula(formula) => {
            if !formula.kind().is_normal() {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: "shared-formula member can only be converted to a normal formula"
                        .to_owned(),
                });
            }
            // Verify shared metadata and translation succeed before committing.
            let _ = expand_shared_formula_member(document, &edit.sheet, edit.addr, limits)?;
            document
                .apply_shared_member_conversion(&edit.sheet, edit.addr, formula)
                .map_err(|error| OoxmlError::Document { error })
        }
        teburu_core::CellEdit::SetValue(_) | teburu_core::CellEdit::Clear => {
            Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "editing shared-formula member {} to a value/clear is fail-closed; convert the member to a normal formula first",
                    edit.addr
                ),
            })
        }
    }
}

/// Kind of a formula form detected from OOXML worksheet XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaFormKind {
    /// Ordinary `<f>` formula.
    Normal,
    /// Shared-formula master (`t="shared"` with text and/or `ref`).
    SharedMaster,
    /// Shared-formula member (`t="shared"` without text/ref).
    SharedMember,
    /// Legacy array formula (`t="array"`).
    Array,
    /// Data-table formula (`t="dataTable"`).
    DataTable,
    /// Dynamic-array formula (`t="dynamic"`/`t="dynamicArray"`).
    DynamicArray,
    /// Unknown future formula type preserved raw.
    Unknown(String),
}

impl FormulaFormKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Normal => "normal",
            Self::SharedMaster => "shared_master",
            Self::SharedMember => "shared_member",
            Self::Array => "array",
            Self::DataTable => "data_table",
            Self::DynamicArray => "dynamic_array",
            Self::Unknown(other) => other.as_str(),
        }
    }
}

/// Classification of whether arbitrary edits to a formula cell are safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FormulaEditClass {
    /// Ordinary normal formula cell; safely editable.
    EditableNormal,
    /// Shared-formula member with consistent master metadata; convertible to
    /// a normal formula through the shared expansion helper.
    ConvertibleSharedMember,
    /// Dynamic-array spill anchor without `cm`/`vm` metadata; editable through
    /// the spill-aware anchor mutation API which clears stale children.
    SpillAnchorRecalculable,
    /// Fail-closed read-only formula form (shared master, array, data table,
    /// dynamic anchor with metadata, inconsistent shared metadata, or unknown).
    ReadOnly,
}

impl FormulaEditClass {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EditableNormal => "editable_normal",
            Self::ConvertibleSharedMember => "convertible_shared_member",
            Self::SpillAnchorRecalculable => "spill_anchor_recalculable",
            Self::ReadOnly => "read_only",
        }
    }
}

/// One formula cell's detected OOXML form, attributes, and edit class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaCellForm {
    /// Worksheet part containing the cell.
    pub part: PartName,
    /// Cell address.
    pub addr: CellAddr,
    /// Detected formula form.
    pub form: FormulaFormKind,
    /// Raw `ref` attribute, if present.
    pub reference: Option<String>,
    /// Shared index (`si`), if present.
    pub si: Option<u32>,
    /// `aca` attribute (`always calculate array`), if present.
    pub aca: Option<bool>,
    /// `ca` attribute (`calculate cell`), if present.
    pub ca: Option<bool>,
    /// `dt2D` data-table flag, if present.
    pub dt2d: Option<bool>,
    /// `dtr` data-table row-input flag, if present.
    pub dtr: Option<bool>,
    /// `r1` data-table input cell 1, if present.
    pub r1: Option<String>,
    /// `r2` data-table input cell 2, if present.
    pub r2: Option<String>,
    /// Cell `cm` metadata index, if present.
    pub cm: Option<u32>,
    /// Cell `vm` metadata index, if present.
    pub vm: Option<u32>,
    /// Safe-edit classification.
    pub edit_class: FormulaEditClass,
    /// Stable explanation for read-only/conditional classifications.
    pub reason: Option<&'static str>,
}

/// Related metadata parts and counts discovered in the package.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormulaMetadataInfo {
    /// Metadata parts present (sorted by part name).
    pub metadata_parts: Vec<PartName>,
    /// Parsed `cellMetadata` count from `xl/metadata.xml`, if available.
    pub cell_metadata_count: Option<u32>,
    /// Parsed `valueMetadata` count from `xl/metadata.xml`, if available.
    pub value_metadata_count: Option<u32>,
    /// Distinct `cm` indexes referenced by worksheet cells (sorted).
    pub referenced_cm: Vec<u32>,
    /// Distinct `vm` indexes referenced by worksheet cells (sorted).
    pub referenced_vm: Vec<u32>,
    /// Structural metadata issues found (empty when consistent).
    pub issues: Vec<String>,
}

/// Complete inspection of formula forms and related metadata across a package.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormulaInspection {
    /// Formula cells in deterministic `(part, address)` order.
    pub formulas: Vec<FormulaCellForm>,
    /// Related metadata part/count information.
    pub metadata: FormulaMetadataInfo,
}

impl FormulaInspection {
    /// Returns the formula cell form at `(part, addr)`, if present.
    #[must_use]
    pub fn get(&self, part: &PartName, addr: CellAddr) -> Option<&FormulaCellForm> {
        self.formulas
            .iter()
            .find(|entry| &entry.part == part && entry.addr == addr)
    }

    /// Returns whether `xl/metadata.xml` (or another metadata part) is present.
    #[must_use]
    pub fn has_metadata_part(&self) -> bool {
        !self.metadata.metadata_parts.is_empty()
    }
}

/// Inspects all worksheet formula cells and related metadata parts.
///
/// This reads existing worksheet XML attributes (`t`, `ref`, `si`, `aca`,
/// `ca`, `dt2D`, `dtr`, `r1`, `r2`, `cm`, `vm`) without mutating anything and
/// classifies each formula cell for safe editing.
///
/// # Errors
///
/// Returns typed OOXML/XML/limit errors for malformed worksheet/metadata XML.
pub fn inspect_formula_cells(
    package: &OoxmlPackage,
    limits: &Limits,
) -> OoxmlResult<FormulaInspection> {
    struct SharedMasterInfo {
        addr: CellAddr,
        range: Option<RangeRef>,
    }
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })?;
    let dynamic_cm = crate::import::parse_dynamic_array_metadata(package, limits)?;
    let mut formulas = Vec::new();
    let mut referenced_cm = BTreeSet::new();
    let mut referenced_vm = BTreeSet::new();
    for part in package.package().parts() {
        let role = part.role();
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let is_worksheet = matches!(role, Some(PartRole::Worksheet))
            || (role.is_none() && lower_name.starts_with("xl/worksheets/"))
            || (role.is_none() && lower_name.ends_with(".xml") && lower_name.contains("worksheet"));
        if is_worksheet {
            scan_worksheet_formulas(
                part.name(),
                part.payload(),
                limits,
                &dynamic_cm,
                &mut formulas,
                &mut referenced_cm,
                &mut referenced_vm,
            )?;
        }
    }
    formulas.sort_by(|left, right| {
        left.part
            .cmp(&right.part)
            .then_with(|| left.addr.cmp(&right.addr))
    });
    // Classify shared members based on unique master definitions and range
    // containment, matching `expand_shared_formula_member`.
    let mut shared_masters: BTreeMap<(PartName, u32), Vec<SharedMasterInfo>> = BTreeMap::new();
    for form in &formulas {
        if form.form == FormulaFormKind::SharedMaster
            && let Some(si) = form.si
        {
            let range = form
                .reference
                .as_deref()
                .and_then(|text| RangeRef::parse_a1(text.trim()).ok());
            shared_masters
                .entry((form.part.clone(), si))
                .or_default()
                .push(SharedMasterInfo {
                    addr: form.addr,
                    range,
                });
        }
    }
    for form in &mut formulas {
        match &form.form {
            FormulaFormKind::Normal => {
                form.edit_class = FormulaEditClass::EditableNormal;
                form.reason = None;
            }
            FormulaFormKind::SharedMember => {
                let (class, reason) = match form
                    .si
                    .and_then(|si| shared_masters.get(&(form.part.clone(), si)))
                    .map(Vec::as_slice)
                {
                    None => (
                        FormulaEditClass::ReadOnly,
                        Some("shared member lacks a resolvable master formula"),
                    ),
                    Some(masters) if masters.len() > 1 => (
                        FormulaEditClass::ReadOnly,
                        Some("shared formula group has duplicate master definitions"),
                    ),
                    Some(
                        [
                            SharedMasterInfo {
                                addr: master_addr,
                                range: Some(range),
                            },
                        ],
                    ) if form.addr != *master_addr && range.contains(form.addr) => (
                        FormulaEditClass::ConvertibleSharedMember,
                        Some("convert member to expanded normal formula"),
                    ),
                    Some([SharedMasterInfo { range: Some(_), .. }]) => (
                        FormulaEditClass::ReadOnly,
                        Some("shared member lies outside the master shared-formula range"),
                    ),
                    Some(_) => (
                        FormulaEditClass::ReadOnly,
                        Some("shared formula master has no valid declared range"),
                    ),
                };
                form.edit_class = class;
                form.reason = reason;
            }
            FormulaFormKind::DynamicArray => {
                if form.cm.is_some() || form.vm.is_some() {
                    form.edit_class = FormulaEditClass::ReadOnly;
                    form.reason = Some("dynamic-array anchor carries cm/vm metadata");
                } else if form.reference.is_some() {
                    form.edit_class = FormulaEditClass::SpillAnchorRecalculable;
                    form.reason = Some("anchor edit clears stale spill children");
                } else {
                    form.edit_class = FormulaEditClass::ReadOnly;
                    form.reason = Some("dynamic-array anchor has no declared spill range");
                }
            }
            FormulaFormKind::SharedMaster => {
                form.edit_class = FormulaEditClass::ReadOnly;
                form.reason = Some("shared-formula master edits are fail-closed");
            }
            FormulaFormKind::Array => {
                form.edit_class = FormulaEditClass::ReadOnly;
                form.reason = Some("legacy array formulas are read-only");
            }
            FormulaFormKind::DataTable => {
                form.edit_class = FormulaEditClass::ReadOnly;
                form.reason = Some("data-table formulas are read-only");
            }
            FormulaFormKind::Unknown(_) => {
                form.edit_class = FormulaEditClass::ReadOnly;
                form.reason = Some("unknown formula type is preserved read-only");
            }
        }
    }

    // Mark cells inside dynamic spill ranges as read-only spill-owned (if a
    // formula cell appears inside a declared spill range).
    let mut spill_ranges: Vec<(PartName, RangeRef)> = Vec::new();
    for form in &formulas {
        if form.form == FormulaFormKind::DynamicArray
            && let Some(reference) = &form.reference
            && let Ok(range) = RangeRef::parse_a1(reference.trim())
        {
            spill_ranges.push((form.part.clone(), range));
        }
    }
    for form in &mut formulas {
        if form.form == FormulaFormKind::DynamicArray {
            continue;
        }
        if spill_ranges
            .iter()
            .any(|(part, range)| part == &form.part && range.contains(form.addr))
        {
            form.edit_class = FormulaEditClass::ReadOnly;
            form.reason = Some("spill-owned cell inside a dynamic-array range is read-only");
        }
    }

    let metadata = inspect_metadata_info(package, limits, &referenced_cm, &referenced_vm)?;
    Ok(FormulaInspection { formulas, metadata })
}

/// Validates structural consistency of `cm`/`vm` metadata references and
/// related metadata parts.
///
/// # Errors
///
/// Returns typed OOXML/XML/limit errors for malformed worksheet/metadata XML.
pub fn validate_formula_metadata(
    package: &OoxmlPackage,
    limits: &Limits,
) -> OoxmlResult<FormulaMetadataInfo> {
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })?;
    let dynamic_cm = BTreeSet::new();
    let mut formulas = Vec::new();
    let mut referenced_cm = BTreeSet::new();
    let mut referenced_vm = BTreeSet::new();
    for part in package.package().parts() {
        let role = part.role();
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let is_worksheet = matches!(role, Some(PartRole::Worksheet))
            || (role.is_none() && lower_name.starts_with("xl/worksheets/"));
        if is_worksheet {
            scan_worksheet_formulas(
                part.name(),
                part.payload(),
                limits,
                &dynamic_cm,
                &mut formulas,
                &mut referenced_cm,
                &mut referenced_vm,
            )?;
        }
    }
    inspect_metadata_info(package, limits, &referenced_cm, &referenced_vm)
}
