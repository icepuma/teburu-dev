//! Formula canonicalization, shared-formula member conversion, and formula
//! form/metadata inspection.
//!
//! Newly authored or edited formulas are validated and canonicalized through
//! the shared `teburu-formula` lexer/parser/printer (leading `=` stripping,
//! `_xlfn.`/`_xlws.`/`_xlpm.` metadata prefixes, structured references, array
//! constants, escaping, and parse/AST/depth limits). Untouched formulas are
//! never reparsed or rewritten by emission; their original XML bytes are
//! preserved verbatim.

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
use crate::xml::{attribute_local_value, visit_xml_events};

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
    limits.validate().map_err(|error| match error {
        teburu_core::LimitError::Zero { field } => OoxmlError::InvalidLimits { field },
    })?;
    let mut formulas = Vec::new();
    for part in package.package().parts() {
        let role = part.role();
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let is_worksheet = matches!(role, Some(PartRole::Worksheet))
            || (role.is_none() && lower_name.starts_with("xl/worksheets/"))
            || (role.is_none() && lower_name.ends_with(".xml") && lower_name.contains("worksheet"));
        if is_worksheet {
            scan_worksheet_formulas(part.name(), part.payload(), limits, &mut formulas)?;
        }
    }
    formulas.sort_by(|left, right| {
        left.part
            .cmp(&right.part)
            .then_with(|| left.addr.cmp(&right.addr))
    });
    // Classify shared members based on package-wide formula cells/attrs.
    let mut shared_groups: BTreeMap<(PartName, u32), Vec<usize>> = BTreeMap::new();
    for (index, form) in formulas.iter().enumerate() {
        if let Some(si) = form.si
            && matches!(
                form.form,
                FormulaFormKind::SharedMaster | FormulaFormKind::SharedMember
            )
        {
            shared_groups
                .entry((form.part.clone(), si))
                .or_default()
                .push(index);
        }
    }
    let master_indices: std::collections::BTreeSet<usize> = formulas
        .iter()
        .enumerate()
        .filter(|(_, form)| form.form == FormulaFormKind::SharedMaster)
        .map(|(index, _)| index)
        .collect();
    for (index, form) in formulas.iter_mut().enumerate() {
        match &form.form {
            FormulaFormKind::Normal => {
                form.edit_class = FormulaEditClass::EditableNormal;
                form.reason = None;
            }
            FormulaFormKind::SharedMember => {
                let si = form.si;
                let group_ok = si.is_some_and(|si| {
                    shared_groups
                        .get(&(form.part.clone(), si))
                        .is_some_and(|members| {
                            members.iter().any(|member_index| {
                                *member_index != index && master_indices.contains(member_index)
                            })
                        })
                });
                if group_ok {
                    form.edit_class = FormulaEditClass::ConvertibleSharedMember;
                    form.reason = Some("convert member to expanded normal formula");
                } else {
                    form.edit_class = FormulaEditClass::ReadOnly;
                    form.reason = Some("shared member lacks a resolvable master formula");
                }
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

    let metadata = inspect_metadata_info(package, limits, &mut formulas)?;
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
    let mut formulas = Vec::new();
    for part in package.package().parts() {
        let role = part.role();
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let is_worksheet = matches!(role, Some(PartRole::Worksheet))
            || (role.is_none() && lower_name.starts_with("xl/worksheets/"));
        if is_worksheet {
            scan_worksheet_formulas(part.name(), part.payload(), limits, &mut formulas)?;
        }
    }
    inspect_metadata_info(package, limits, &mut formulas)
}

fn parse_optional_bool_attr(
    part: &str,
    element: &BytesStart<'_>,
    name: &str,
    position: u64,
) -> OoxmlResult<Option<bool>> {
    attribute_local_value(part, element, name, position)?
        .map(|value| {
            crate::import::parse_xsd_bool(value.trim()).ok_or_else(|| {
                OoxmlError::InvalidWorksheet {
                    part: part.to_owned(),
                    detail: format!("invalid boolean attribute {name}={value:?}"),
                }
            })
        })
        .transpose()
}

fn parse_optional_u32_attr(
    part: &str,
    element: &BytesStart<'_>,
    name: &str,
    position: u64,
) -> OoxmlResult<Option<u32>> {
    attribute_local_value(part, element, name, position)?
        .map(|value| {
            value
                .trim()
                .parse::<u32>()
                .map_err(|_| OoxmlError::InvalidWorksheet {
                    part: part.to_owned(),
                    detail: format!("invalid integer attribute {name}={value:?}"),
                })
        })
        .transpose()
}

fn scan_worksheet_formulas(
    part: &PartName,
    xml: &[u8],
    limits: &Limits,
    out: &mut Vec<FormulaCellForm>,
) -> OoxmlResult<()> {
    let mut scope = NamespaceScope::new();
    let mut root_ns: Option<String> = None;
    let mut in_sheet_data_depth: Option<u32> = None;
    let mut current_row: Option<u32> = None;
    let mut current_cell: Option<(CellAddr, Option<u32>, Option<u32>)> = None;
    let part_str = part.as_str();
    visit_xml_events(part_str, xml, limits, |event, depth, span| match event {
        Event::Start(element) | Event::Empty(element) => {
            let is_empty = matches!(event, Event::Empty(_));
            scope.push_frame(part_str, element, span.raw_start)?;
            let raw_name = element.name().into_inner();
            let (prefix, local) = split_qname(part_str, raw_name, span.raw_start)?;
            let namespace = match &prefix {
                Some(prefix) => scope.resolve(prefix),
                None => scope.resolve(""),
            };
            if depth == 1 {
                if local != "worksheet" || !is_spreadsheet_namespace(namespace.as_deref()) {
                    return Err(OoxmlError::InvalidWorksheet {
                        part: part_str.to_owned(),
                        detail: format!("expected <worksheet>, found <{raw_name}>"),
                    });
                }
                root_ns = namespace;
            } else if depth == 2
                && root_ns.as_deref() == namespace.as_deref()
                && local == "sheetData"
                && !is_empty
            {
                in_sheet_data_depth = Some(depth);
            } else if in_sheet_data_depth.is_some_and(|parent| depth == parent + 1)
                && root_ns.as_deref() == namespace.as_deref()
                && local == "row"
            {
                let row =
                    match attribute_local_value(part_str, element, "r", span.raw_start as u64)? {
                        Some(text) => text.trim().parse::<u32>().map_err(|_| {
                            OoxmlError::InvalidWorksheet {
                                part: part_str.to_owned(),
                                detail: format!("invalid row number {text:?}"),
                            }
                        })?,
                        None => current_row.unwrap_or(0).saturating_add(1),
                    };
                current_row = Some(row);
            } else if in_sheet_data_depth.is_some()
                && root_ns.as_deref() == namespace.as_deref()
                && local == "c"
            {
                let raw = attribute_local_value(part_str, element, "r", span.raw_start as u64)?;
                let addr = match raw {
                    Some(text) => CellAddr::parse_a1(text.trim()).map_err(|error| {
                        OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: format!("invalid cell ref {text:?}: {error}"),
                        }
                    })?,
                    None => CellAddr::parse_a1("A1").map_err(|_| OoxmlError::InvalidWorksheet {
                        part: part_str.to_owned(),
                        detail: "invalid cell address".to_owned(),
                    })?,
                };
                let cm = parse_optional_u32_attr(part_str, element, "cm", span.raw_start as u64)?;
                let vm = parse_optional_u32_attr(part_str, element, "vm", span.raw_start as u64)?;
                if is_empty {
                    current_cell = None;
                } else {
                    current_cell = Some((addr, cm, vm));
                }
            } else if depth >= 4
                && root_ns.as_deref() == namespace.as_deref()
                && local == "f"
                && let Some((addr, cm, vm)) = current_cell
            {
                let formula_type =
                    attribute_local_value(part_str, element, "t", span.raw_start as u64)?;
                let reference =
                    attribute_local_value(part_str, element, "ref", span.raw_start as u64)?;
                let si = parse_optional_u32_attr(part_str, element, "si", span.raw_start as u64)?;
                let aca =
                    parse_optional_bool_attr(part_str, element, "aca", span.raw_start as u64)?;
                let ca = parse_optional_bool_attr(part_str, element, "ca", span.raw_start as u64)?;
                let dt2d =
                    parse_optional_bool_attr(part_str, element, "dt2D", span.raw_start as u64)?;
                let dtr =
                    parse_optional_bool_attr(part_str, element, "dtr", span.raw_start as u64)?;
                let r1 = attribute_local_value(part_str, element, "r1", span.raw_start as u64)?;
                let r2 = attribute_local_value(part_str, element, "r2", span.raw_start as u64)?;
                let type_text = formula_type.as_deref().map(str::trim);
                let form = match type_text {
                    None | Some("normal") => FormulaFormKind::Normal,
                    Some("shared") => {
                        if reference.is_some() || !is_empty {
                            // A shared master normally carries ref/formula text;
                            // empty `<f t="shared" si=".."/>` members are
                            // classified below when they carry neither.
                            let is_member_shape = is_empty && reference.is_none();
                            if is_member_shape {
                                FormulaFormKind::SharedMember
                            } else {
                                FormulaFormKind::SharedMaster
                            }
                        } else {
                            FormulaFormKind::SharedMember
                        }
                    }
                    Some("array") => FormulaFormKind::Array,
                    Some("dataTable") => FormulaFormKind::DataTable,
                    Some("dynamic" | "dynamicArray") => FormulaFormKind::DynamicArray,
                    Some(other) => FormulaFormKind::Unknown(other.to_owned()),
                };
                // Shared master can also be non-empty without ref; shared
                // member can be empty with si. Reclassify using formula text
                // presence when possible via a second lightweight pass is not
                // available here; `SharedMaster` without ref still carries a
                // master-like text if non-empty (handled in caller checks).
                out.push(FormulaCellForm {
                    part: part.clone(),
                    addr,
                    form,
                    reference,
                    si,
                    aca,
                    ca,
                    dt2d,
                    dtr,
                    r1,
                    r2,
                    cm,
                    vm,
                    edit_class: FormulaEditClass::ReadOnly,
                    reason: None,
                });
            }
            if is_empty {
                scope.pop_frame();
            }
            Ok(())
        }
        Event::End(_) => {
            if depth == 2 && in_sheet_data_depth == Some(2) {
                in_sheet_data_depth = None;
            }
            if depth == 3 {
                current_row = None;
            }
            if depth == 4 {
                current_cell = None;
            }
            scope.pop_frame();
            Ok(())
        }
        _ => Ok(()),
    })?;
    Ok(())
}

fn inspect_metadata_info(
    package: &OoxmlPackage,
    limits: &Limits,
    formulas: &mut [FormulaCellForm],
) -> OoxmlResult<FormulaMetadataInfo> {
    let mut info = FormulaMetadataInfo::default();
    let mut referenced_cm = BTreeSet::new();
    let mut referenced_vm = BTreeSet::new();
    for form in formulas.iter() {
        if let Some(cm) = form.cm {
            referenced_cm.insert(cm);
        }
        if let Some(vm) = form.vm {
            referenced_vm.insert(vm);
        }
    }
    for part in package.package().parts() {
        let role = part.role();
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let is_worksheet = matches!(role, Some(PartRole::Worksheet))
            || (role.is_none() && lower_name.starts_with("xl/worksheets/"));
        if is_worksheet {
            scan_worksheet_metadata_refs(
                part.name(),
                part.payload(),
                limits,
                &mut referenced_cm,
                &mut referenced_vm,
            )?;
        }
    }
    info.referenced_cm = referenced_cm.iter().copied().collect();
    info.referenced_vm = referenced_vm.iter().copied().collect();

    for part in package.package().parts() {
        let lower = part.name().as_str().to_ascii_lowercase();
        let is_metadata = matches!(part.role(), Some(PartRole::Metadata))
            || lower == "xl/metadata.xml"
            || lower == "xl/sheetmetadata.xml"
            || part
                .content_type()
                .is_some_and(|ct| ct.to_ascii_lowercase().contains("sheetmetadata+xml"));
        if is_metadata {
            info.metadata_parts.push(part.name().clone());
        }
    }
    // Include metadata parts referenced by workbook relationships even if
    // role detection did not classify a nonstandard name.
    if let Some(rels) = package.relationships_for_part(package.workbook_part()) {
        for relationship in rels.items() {
            if relationship.rel_type().ends_with("/sheetMetadata")
                && let RelationshipTarget::Internal(part) = relationship.target()
                && package.package().contains(part)
                && !info.metadata_parts.contains(part)
            {
                info.metadata_parts.push(part.clone());
            }
        }
    }
    info.metadata_parts.sort();

    let metadata_parts = info.metadata_parts.clone();
    for part_name in &metadata_parts {
        if let Some(part) = package.package().part(part_name) {
            parse_metadata_counts(part_name.as_str(), part.payload(), limits, &mut info)?;
        }
    }
    let has_cm_vm = !info.referenced_cm.is_empty() || !info.referenced_vm.is_empty();
    if has_cm_vm && info.metadata_parts.is_empty() {
        info.issues.push(
            "worksheet cells reference cm/vm metadata but no metadata part is present".to_owned(),
        );
    }
    if let Some(count) = info.cell_metadata_count {
        for cm in &info.referenced_cm {
            if *cm == 0 || *cm > count {
                info.issues.push(format!(
                    "cell metadata index cm={cm} is outside cellMetadata count {count}"
                ));
            }
        }
    }
    if let Some(count) = info.value_metadata_count {
        for vm in &info.referenced_vm {
            if *vm == 0 || *vm > count {
                info.issues.push(format!(
                    "value metadata index vm={vm} is outside valueMetadata count {count}"
                ));
            }
        }
    } else if !info.referenced_vm.is_empty() {
        info.issues.push(
            "worksheet cells reference vm metadata but metadata.xml has no valueMetadata count"
                .to_owned(),
        );
    }
    if info.cell_metadata_count.is_none() && !info.referenced_cm.is_empty() {
        info.issues.push(
            "worksheet cells reference cm metadata but metadata.xml has no cellMetadata count"
                .to_owned(),
        );
    }
    Ok(info)
}

fn scan_worksheet_metadata_refs(
    part: &PartName,
    xml: &[u8],
    limits: &Limits,
    referenced_cm: &mut BTreeSet<u32>,
    referenced_vm: &mut BTreeSet<u32>,
) -> OoxmlResult<()> {
    let part_str = part.as_str();
    visit_xml_events(part_str, xml, limits, |event, _depth, span| {
        if let Event::Start(element) | Event::Empty(element) = event {
            let local = element.local_name().into_inner();
            if local == "c" {
                if let Some(cm) =
                    parse_optional_u32_attr(part_str, element, "cm", span.raw_start as u64)?
                {
                    referenced_cm.insert(cm);
                }
                if let Some(vm) =
                    parse_optional_u32_attr(part_str, element, "vm", span.raw_start as u64)?
                {
                    referenced_vm.insert(vm);
                }
            }
        }
        Ok(())
    })?;
    Ok(())
}

fn parse_metadata_counts(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    info: &mut FormulaMetadataInfo,
) -> OoxmlResult<()> {
    let mut saw_root = false;
    visit_xml_events(part, xml, limits, |event, depth, span| match event {
        Event::Start(element) | Event::Empty(element) => {
            let local = element.local_name().into_inner();
            if depth == 1 {
                if saw_root || local != "metadata" {
                    return Err(OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: span.raw_start as u64,
                        detail: format!("expected <metadata> root, found <{local}>"),
                    });
                }
                saw_root = true;
            } else if depth == 2 && local == "cellMetadata" {
                let count = attribute_local_value(part, element, "count", span.raw_start as u64)?
                    .map(|value| {
                        value.trim().parse::<u32>().map_err(|_| OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: span.raw_start as u64,
                            detail: format!("invalid cellMetadata count {value:?}"),
                        })
                    })
                    .transpose()?
                    .unwrap_or(0);
                info.cell_metadata_count = Some(count);
            } else if depth == 2 && local == "valueMetadata" {
                let count = attribute_local_value(part, element, "count", span.raw_start as u64)?
                    .map(|value| {
                        value.trim().parse::<u32>().map_err(|_| OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: span.raw_start as u64,
                            detail: format!("invalid valueMetadata count {value:?}"),
                        })
                    })
                    .transpose()?
                    .unwrap_or(0);
                info.value_metadata_count = Some(count);
            }
            Ok(())
        }
        Event::DocType(_) => Err(OoxmlError::DtdForbidden {
            part: part.to_owned(),
        }),
        _ => Ok(()),
    })?;
    if !saw_root {
        return Err(OoxmlError::Xml {
            part: part.to_owned(),
            offset: 0,
            detail: "missing <metadata> root element".to_owned(),
        });
    }
    Ok(())
}

/// Returns whether a cell value is a cached scalar that can be written safely
/// by `CachedValueMode::WriteComputed`.
#[must_use]
pub fn cached_value_kind_name(value: &CellValue) -> &'static str {
    match value {
        CellValue::Empty => "empty",
        CellValue::Number(_) => "number",
        CellValue::Text(_) => "text",
        CellValue::Bool(_) => "boolean",
        CellValue::Error(_) => "error",
    }
}

/// Returns a deterministic description of a write-computed target rejection.
#[must_use]
pub fn write_computed_rejection(
    cell: &teburu_core::Cell,
    formula: &Formula,
) -> Option<&'static str> {
    if !formula.kind().is_normal() {
        return Some(
            "complex/shared/array/data-table/dynamic formula forms are not WriteComputed-safe",
        );
    }
    if cell.metadata_cm().is_some() || cell.metadata_vm().is_some() {
        return Some("cells carrying cm/vm metadata reject cached computed writes");
    }
    None
}

/// Helper to check whether a part set contains a metadata part.
#[must_use]
pub fn has_metadata_part(package: &OoxmlPackage) -> bool {
    package.package().parts().iter().any(|part| {
        matches!(part.role(), Some(PartRole::Metadata))
            || part.name().as_str().eq_ignore_ascii_case("xl/metadata.xml")
            || part
                .name()
                .as_str()
                .eq_ignore_ascii_case("xl/sheetmetadata.xml")
    })
}

/// Re-exported convenience for callers that only need `Package` access.
#[must_use]
pub fn package_has_metadata(package: &Package) -> bool {
    package.parts().iter().any(|part| {
        matches!(part.role(), Some(PartRole::Metadata))
            || part.name().as_str().eq_ignore_ascii_case("xl/metadata.xml")
            || part
                .name()
                .as_str()
                .eq_ignore_ascii_case("xl/sheetmetadata.xml")
    })
}
