//! Surgical, lossless worksheet XML patcher.
//!
//! The patcher scans a worksheet once to build a lightweight raw-span index of
//! the `<sheetData>` rows, cells, and cell child elements (`<f>`, `<v>`,
//! `<is>`). It then applies cell edits by splicing only the byte ranges that
//! belong to changed cells/rows and dimension metadata. Every other byte of the
//! worksheet XML (declaration, comments, PIs, CDATA/entities, unknown
//! attributes, extension lists, merged cells, drawings, and all other
//! elements) is copied verbatim.

mod patch;
mod scan;

use patch::patch_worksheet_with_layout;
pub(crate) use patch::{patch_worksheet_with_changes, worksheet_child_order};
pub(crate) use scan::{scan_worksheet_xml, scan_worksheet_xml_for_rows};

use std::collections::{BTreeMap, BTreeSet};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use teburu_core::{
    Cell, CellAddr, CellContent, CellValue, Formula, Limits, MAX_COLS, MAX_ROWS, RangeRef, SheetId,
};

use crate::detect::{NAMESPACE_SPREADSHEETML_STRICT, NAMESPACE_SPREADSHEETML_TRANSITIONAL};
use crate::error::{OoxmlError, OoxmlResult};
use crate::lossless::{
    CellWritePlan, EncodedCellContent, RawEditSet, apply_local_edits, attr_local_edits,
    decode_start_tag_for_edit, expand_self_closing_tag, parse_start_tag, plan_cell_write,
    prefix_inner_xml, raw_delta,
};
use crate::options::EmitOptions;
use crate::xml::{XmlEncoding, visit_xml_events};

/// A direct edit operation for [`patch_worksheet`].
#[derive(Debug, Clone, PartialEq)]
pub enum CellPatch {
    /// Set a scalar value; [`CellValue::Empty`] clears the cell.
    SetValue {
        /// Target cell address.
        addr: CellAddr,
        /// Scalar value to encode.
        value: CellValue,
    },
    /// Set a normal formula.
    SetFormula {
        /// Target cell address.
        addr: CellAddr,
        /// Formula text, kind, and optional cached value.
        formula: Formula,
    },
    /// Clear (remove) the cell element.
    Clear {
        /// Target cell address.
        addr: CellAddr,
    },
}

/// Patches worksheet XML bytes with a list of cell edits.
///
/// Only changed cell/row spans (and the worksheet `<dimension>` when an added
/// cell expands it) are rewritten; every unrelated byte is preserved. Complex
/// formula ownership, malformed XML, out-of-order cells/rows, or unsupported
/// layouts fail closed with typed errors and no output bytes.
///
/// # Errors
///
/// Returns typed [`OoxmlError`] values for malformed/non-worksheet XML, DTDs,
/// nesting depth/limits violations, unsupported formula kinds, invalid cell
/// values, unprovable ordering layouts, or oversized output.
pub fn patch_worksheet(
    xml: &[u8],
    patches: &[CellPatch],
    options: &EmitOptions,
    limits: &Limits,
) -> OoxmlResult<Vec<u8>> {
    patch_worksheet_with_owned_cells("worksheet.xml", xml, patches, options, limits)
}

fn patch_worksheet_with_owned_cells(
    part: &str,
    xml: &[u8],
    patches: &[CellPatch],
    options: &EmitOptions,
    limits: &Limits,
) -> OoxmlResult<Vec<u8>> {
    let mut owned_cells: BTreeMap<CellAddr, Option<Cell>> = BTreeMap::new();
    for patch in patches {
        match patch {
            CellPatch::SetValue { addr, value } => {
                let cell = if value.is_empty() {
                    None
                } else {
                    Some(Cell::from_value(value.clone()))
                };
                owned_cells.insert(*addr, cell);
            }
            CellPatch::SetFormula { addr, formula } => {
                owned_cells.insert(*addr, Some(Cell::from_formula(formula.clone())));
            }
            CellPatch::Clear { addr } => {
                owned_cells.insert(*addr, None);
            }
        }
    }
    let changes: Vec<WorksheetChange<'_>> = owned_cells
        .iter()
        .map(|(addr, cell)| WorksheetChange {
            addr: *addr,
            baseline: None,
            current: cell.as_ref(),
        })
        .collect();
    let target_rows: BTreeSet<u32> = changes.iter().map(|change| change.addr.row()).collect();
    let layout = scan_worksheet_xml_for_rows(part, xml, limits, Some(&target_rows))?;
    patch_worksheet_with_layout(
        part,
        xml,
        &layout,
        &changes,
        options.cached_values,
        limits,
        false,
    )
}

/// Alias for [`patch_worksheet`] with an explicit part-name error context.
///
/// # Errors
///
/// Returns the same errors as [`patch_worksheet`].
pub fn patch_worksheet_part(
    part: &str,
    xml: &[u8],
    patches: &[CellPatch],
    options: &EmitOptions,
    limits: &Limits,
) -> OoxmlResult<Vec<u8>> {
    patch_worksheet_with_owned_cells(part, xml, patches, options, limits)
}

/// Builder-style worksheet patcher borrowing the original worksheet XML.
#[derive(Debug)]
pub struct WorksheetPatcher<'a> {
    xml: &'a [u8],
    layout: WorksheetLayout,
    limits: Limits,
    patches: BTreeMap<CellAddr, CellPatch>,
}

impl<'a> WorksheetPatcher<'a> {
    /// Scans and validates worksheet XML without modifying it.
    ///
    /// # Errors
    ///
    /// Returns typed [`OoxmlError`] values for malformed/non-worksheet XML,
    /// namespace errors, DTDs, nesting depth, ordering, or size limits.
    pub fn new(xml: &'a [u8], limits: &Limits) -> OoxmlResult<Self> {
        let layout = scan_worksheet_xml("worksheet.xml", xml, limits)?;
        Ok(Self {
            xml,
            layout,
            limits: limits.clone(),
            patches: BTreeMap::new(),
        })
    }

    /// Sets a scalar value at `addr` (an empty value clears the cell).
    ///
    /// # Errors
    ///
    /// Returns a typed error when the value cannot be represented as
    /// SpreadsheetML XML.
    pub fn set_value(&mut self, addr: CellAddr, value: CellValue) -> OoxmlResult<()> {
        if value.is_empty() {
            self.patches.insert(addr, CellPatch::Clear { addr });
        } else {
            // Validate encoding eagerly against the patcher's limits.
            let _ = crate::lossless::plan_cell_write(
                Some(&Cell::from_value(value.clone())),
                None,
                crate::options::CachedValueMode::PreserveCached,
                &self.limits,
            )?;
            self.patches
                .insert(addr, CellPatch::SetValue { addr, value });
        }
        Ok(())
    }

    /// Sets a normal formula at `addr`.
    ///
    /// # Errors
    ///
    /// Returns a typed error for unsupported formula kinds or invalid text.
    pub fn set_formula(&mut self, addr: CellAddr, formula: Formula) -> OoxmlResult<()> {
        let _ = crate::lossless::plan_cell_write(
            Some(&Cell::from_formula(formula.clone())),
            None,
            crate::options::CachedValueMode::PreserveCached,
            &self.limits,
        )?;
        self.patches
            .insert(addr, CellPatch::SetFormula { addr, formula });
        Ok(())
    }

    /// Clears (removes) the cell at `addr`.
    pub fn clear(&mut self, addr: CellAddr) {
        self.patches.insert(addr, CellPatch::Clear { addr });
    }

    /// Finishes and returns the patched worksheet XML bytes.
    ///
    /// # Errors
    ///
    /// Returns typed errors for unsupported edits, layout conflicts, or
    /// output limits.
    pub fn finish(self, options: &EmitOptions, limits: &Limits) -> OoxmlResult<Vec<u8>> {
        let patches: Vec<CellPatch> = self.patches.into_values().collect();
        let mut changes: Vec<WorksheetChange<'_>> = Vec::new();
        let mut owned_cells: Vec<(CellAddr, Option<Cell>)> = Vec::new();
        for patch in &patches {
            match patch {
                CellPatch::SetValue { addr, value } => owned_cells.push((
                    *addr,
                    if value.is_empty() {
                        None
                    } else {
                        Some(Cell::from_value(value.clone()))
                    },
                )),
                CellPatch::SetFormula { addr, formula } => {
                    owned_cells.push((*addr, Some(Cell::from_formula(formula.clone()))));
                }
                CellPatch::Clear { addr } => owned_cells.push((*addr, None)),
            }
        }
        for (addr, cell) in &owned_cells {
            changes.push(WorksheetChange {
                addr: *addr,
                baseline: None,
                current: cell.as_ref(),
            });
        }
        changes.sort_by_key(|change| change.addr);
        patch_worksheet_with_layout(
            "worksheet.xml",
            self.xml,
            &self.layout,
            &changes,
            options.cached_values,
            limits,
            false,
        )
    }
}

/// Internal cell change used by document emission.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WorksheetChange<'a> {
    pub(crate) addr: CellAddr,
    pub(crate) baseline: Option<&'a Cell>,
    pub(crate) current: Option<&'a Cell>,
}

#[derive(Debug, Clone)]
pub(crate) struct WorksheetLayout {
    encoding: XmlEncoding,
    root: RootLayout,
    sheet_data: Option<SheetDataLayout>,
    rows: BTreeMap<u32, RowLayout>,
    dimension: Option<DimensionLayout>,
}

#[derive(Debug, Clone)]
struct RootLayout {
    prefix: Option<String>,
    qname: String,
    namespace: String,
    start: usize,
    start_tag_end: usize,
    end: usize,
    end_tag_start: Option<usize>,
    end_tag_end: Option<usize>,
    self_closing: bool,
    children: Vec<RootChildLayout>,
}

#[derive(Debug, Clone)]
struct RootChildLayout {
    local: String,
    namespace: Option<String>,
    start: usize,
    end: usize,
    self_closing: bool,
}

#[derive(Debug, Clone)]
struct SheetDataLayout {
    prefix: Option<String>,
    qname: String,
    start: usize,
    start_tag_end: usize,
    end: usize,
    end_tag_start: Option<usize>,
    end_tag_end: Option<usize>,
    self_closing: bool,
    other_child_start: Option<usize>,
}

#[derive(Debug, Clone)]
struct DimensionLayout {
    start: usize,
    start_tag_end: usize,
}

#[derive(Debug, Clone)]
struct RowLayout {
    row_number: u32,
    has_r: bool,
    prefix: Option<String>,
    qname: String,
    start: usize,
    start_tag_end: usize,
    end: usize,
    end_tag_start: Option<usize>,
    self_closing: bool,
    cells: Vec<CellLayout>,
    first_other_child_start: Option<usize>,
}

#[derive(Debug, Clone)]
struct CellLayout {
    addr: CellAddr,
    has_r: bool,
    prefix: Option<String>,
    qname: String,
    start: usize,
    start_tag_end: usize,
    end: usize,
    end_tag_start: Option<usize>,
    self_closing: bool,
    children: Vec<CellChildLayout>,
    first_other_child_start: Option<usize>,
    complex_formula: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellChildKind {
    F,
    V,
    Is,
}

impl CellChildKind {
    fn from_local(local: &str) -> Option<Self> {
        match local {
            "f" => Some(Self::F),
            "v" => Some(Self::V),
            "is" => Some(Self::Is),
            _ => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::F => "f",
            Self::V => "v",
            Self::Is => "is",
        }
    }

    const fn bit(self) -> u8 {
        match self {
            Self::F => 1,
            Self::V => 2,
            Self::Is => 4,
        }
    }
}

#[derive(Debug, Clone)]
struct CellChildLayout {
    kind: CellChildKind,
    start: usize,
    end: usize,
}

struct RowBuilder {
    row_number: u32,
    has_r: bool,
    keep_cells: bool,
    prefix: Option<String>,
    qname: String,
    start: usize,
    start_tag_end: usize,
    cells: Vec<CellLayout>,
    previous_col: u32,
    first_other_child_start: Option<usize>,
}

struct CellBuilder {
    addr: CellAddr,
    has_r: bool,
    prefix: Option<String>,
    qname: String,
    start: usize,
    start_tag_end: usize,
    children: Vec<CellChildLayout>,
    first_other_child_start: Option<usize>,
    complex_formula: bool,
}

fn invalid_worksheet(part: &str, detail: impl Into<String>) -> OoxmlError {
    OoxmlError::InvalidWorksheet {
        part: part.to_owned(),
        detail: detail.into(),
    }
}

pub(crate) fn xml_error(part: &str, offset: usize, detail: impl Into<String>) -> OoxmlError {
    OoxmlError::Xml {
        part: part.to_owned(),
        offset: offset as u64,
        detail: detail.into(),
    }
}

pub(crate) fn is_spreadsheet_namespace(namespace: Option<&str>) -> bool {
    matches!(
        namespace,
        Some(NAMESPACE_SPREADSHEETML_TRANSITIONAL | NAMESPACE_SPREADSHEETML_STRICT)
    )
}

pub(crate) struct NamespaceScope {
    depth: usize,
    frames: Vec<(usize, Vec<(String, String)>)>,
}

impl NamespaceScope {
    pub(crate) fn new() -> Self {
        Self {
            depth: 0,
            frames: Vec::new(),
        }
    }

    pub(crate) fn push_frame(
        &mut self,
        part: &str,
        element: &BytesStart<'_>,
        raw_offset: usize,
    ) -> OoxmlResult<()> {
        self.depth += 1;
        let mut decls: Vec<(String, String)> = Vec::new();
        for attribute in element.attributes() {
            let attribute = attribute.map_err(|error| {
                xml_error(part, raw_offset, format!("invalid attribute: {error}"))
            })?;
            let key = attribute.key.as_ref();
            let is_ns_decl = key == "xmlns" || key.starts_with("xmlns:");
            if !is_ns_decl {
                if attribute.value.contains('&') {
                    let _ = attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map_err(|error| {
                            xml_error(
                                part,
                                raw_offset,
                                format!("invalid attribute value for '{key}': {error}"),
                            )
                        })?;
                }
                continue;
            }
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| {
                    xml_error(
                        part,
                        raw_offset,
                        format!("invalid attribute value for '{key}': {error}"),
                    )
                })?;
            if key == "xmlns" {
                if decls.iter().any(|(prefix, _)| prefix.is_empty()) {
                    return Err(xml_error(part, raw_offset, "duplicate xmlns declaration"));
                }
                decls.push((String::new(), value.into_owned()));
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                if prefix.is_empty() {
                    return Err(xml_error(
                        part,
                        raw_offset,
                        "empty namespace declaration prefix",
                    ));
                }
                if decls.iter().any(|(existing, _)| existing == prefix) {
                    return Err(xml_error(
                        part,
                        raw_offset,
                        format!("duplicate namespace declaration for prefix '{prefix}'"),
                    ));
                }
                decls.push((prefix.to_owned(), value.into_owned()));
            }
        }
        if !decls.is_empty() {
            self.frames.push((self.depth, decls));
        }
        Ok(())
    }

    pub(crate) fn pop_frame(&mut self) {
        if self.frames.last().is_some_and(|(d, _)| *d == self.depth) {
            self.frames.pop();
        }
        self.depth = self.depth.saturating_sub(1);
    }

    pub(crate) fn resolve(&self, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some("http://www.w3.org/XML/1998/namespace");
        }
        for (_, frame) in self.frames.iter().rev() {
            if let Some((_, value)) = frame.iter().find(|(key, _)| key == prefix) {
                return (!value.is_empty()).then_some(value.as_str());
            }
        }
        None
    }
}

pub(crate) fn split_qname<'a>(
    part: &str,
    raw_name: &'a str,
    offset: usize,
) -> OoxmlResult<(Option<&'a str>, &'a str)> {
    match raw_name.rsplit_once(':') {
        Some((prefix, local)) if !prefix.is_empty() && !local.is_empty() => {
            Ok((Some(prefix), local))
        }
        Some(_) => Err(xml_error(
            part,
            offset,
            format!("invalid qualified name {raw_name:?}"),
        )),
        None if raw_name.is_empty() => Err(xml_error(part, offset, "empty element name")),
        None => Ok((None, raw_name)),
    }
}

/// Resolves a sheet id to its worksheet part name via workbook.xml and its
/// relationships. Used by document emission.
pub(crate) fn resolve_worksheet_parts(
    package: &teburu_core::Package,
    workbook_part: &teburu_core::PartName,
    sheets: &[teburu_core::Sheet],
    limits: &Limits,
) -> OoxmlResult<BTreeMap<SheetId, teburu_core::PartName>> {
    let workbook_payload = package
        .part(workbook_part)
        .map(teburu_core::PackagePart::payload)
        .ok_or_else(|| OoxmlError::PartNotFound {
            name: workbook_part.to_string(),
        })?;
    // Parse sheet name -> r:id from workbook.xml using namespace-aware scan.
    let mut sheet_rel_ids: BTreeMap<String, String> = BTreeMap::new();
    let mut scope = NamespaceScope::new();
    let mut root_ns: Option<String> = None;
    let mut in_sheets_depth: Option<u32> = None;
    visit_xml_events(
        workbook_part.as_str(),
        workbook_payload,
        limits,
        |event, depth, span| match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                scope.push_frame(workbook_part.as_str(), element, span.raw_start)?;
                let raw_name = element.name().into_inner();
                let (prefix, local) =
                    split_qname(workbook_part.as_str(), raw_name, span.raw_start)?;
                let namespace = scope.resolve(prefix.unwrap_or(""));
                if depth == 1 {
                    if local != "workbook" || !is_spreadsheet_namespace(namespace) {
                        return Err(OoxmlError::InvalidWorkbook {
                            part: workbook_part.to_string(),
                            detail: format!("expected <workbook>, found <{raw_name}>"),
                        });
                    }
                    root_ns = namespace.map(str::to_owned);
                } else if depth == 2
                    && root_ns.as_deref() == namespace
                    && local == "sheets"
                    && !is_empty
                {
                    in_sheets_depth = Some(depth);
                } else if in_sheets_depth.is_some_and(|parent| depth == parent + 1)
                    && root_ns.as_deref() == namespace
                    && local == "sheet"
                {
                    let name = crate::xml::attribute_value(
                        workbook_part.as_str(),
                        element,
                        "name",
                        span.raw_start as u64,
                    )?
                    .ok_or_else(|| OoxmlError::InvalidWorkbook {
                        part: workbook_part.to_string(),
                        detail: "<sheet> is missing name".to_owned(),
                    })?;
                    let mut rel_id: Option<String> = None;
                    for attribute in element.attributes() {
                        let attribute = attribute.map_err(|error| OoxmlError::Xml {
                            part: workbook_part.to_string(),
                            offset: span.raw_start as u64,
                            detail: format!("invalid attribute: {error}"),
                        })?;
                        if attribute.key.local_name().as_ref() == "id" {
                            let value = attribute
                                .normalized_value(XmlVersion::Implicit1_0)
                                .map_err(|error| OoxmlError::Xml {
                                    part: workbook_part.to_string(),
                                    offset: span.raw_start as u64,
                                    detail: format!("invalid sheet id attribute: {error}"),
                                })?;
                            rel_id = Some(value.into_owned());
                            break;
                        }
                    }
                    let rel_id = rel_id.ok_or_else(|| OoxmlError::InvalidWorkbook {
                        part: workbook_part.to_string(),
                        detail: format!("sheet {name:?} is missing r:id"),
                    })?;
                    if sheet_rel_ids.insert(name.clone(), rel_id).is_some() {
                        return Err(OoxmlError::InvalidWorkbook {
                            part: workbook_part.to_string(),
                            detail: format!("duplicate sheet name {name:?}"),
                        });
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
                Ok(())
            }
            Event::End(_) => {
                let _ = span;
                if let Some(parent) = in_sheets_depth
                    && depth == parent
                {
                    in_sheets_depth = None;
                }
                scope.pop_frame();
                Ok(())
            }
            _ => Ok(()),
        },
    )?;

    let rels_part = crate::opc::relationships_part_for_part(workbook_part).ok_or_else(|| {
        OoxmlError::InvalidWorkbook {
            part: workbook_part.to_string(),
            detail: "cannot derive workbook relationships part name".to_owned(),
        }
    })?;
    let rels_payload = package
        .part(&rels_part)
        .map(teburu_core::PackagePart::payload)
        .ok_or_else(|| OoxmlError::PartNotFound {
            name: rels_part.to_string(),
        })?;
    let source = crate::opc::source_for_relationships_part(&rels_part).ok_or_else(|| {
        OoxmlError::InvalidRelationships {
            part: rels_part.to_string(),
            detail: "invalid relationships part name".to_owned(),
        }
    })?;
    let relationships = crate::opc::parse_relationships(&rels_part, source, rels_payload, limits)?;
    let mut mapping = BTreeMap::new();
    for sheet in sheets {
        let rel_id = sheet_rel_ids.get(sheet.name().as_str()).ok_or_else(|| {
            OoxmlError::InvalidWorkbook {
                part: workbook_part.to_string(),
                detail: format!(
                    "semantic sheet {:?} is missing from workbook.xml",
                    sheet.name().as_str()
                ),
            }
        })?;
        let relationship =
            relationships
                .by_id(rel_id)
                .ok_or_else(|| OoxmlError::InvalidWorkbook {
                    part: workbook_part.to_string(),
                    detail: format!("workbook relationship '{rel_id}' not found"),
                })?;
        let target = match relationship.target() {
            crate::opc::RelationshipTarget::Internal(part) => part.clone(),
            crate::opc::RelationshipTarget::External(_) => {
                return Err(OoxmlError::InvalidWorkbook {
                    part: workbook_part.to_string(),
                    detail: format!("sheet relationship '{rel_id}' targets an external resource"),
                });
            }
        };
        if !package.contains(&target) {
            return Err(OoxmlError::PartNotFound {
                name: target.to_string(),
            });
        }
        if sheet.kind() == teburu_core::SheetKind::Worksheet {
            mapping.insert(sheet.id().clone(), target);
        }
    }
    Ok(mapping)
}
