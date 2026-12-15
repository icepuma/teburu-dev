//! Surgical, lossless worksheet XML patcher.
//!
//! The patcher scans a worksheet once to build a lightweight raw-span index of
//! the `<sheetData>` rows, cells, and cell child elements (`<f>`, `<v>`,
//! `<is>`). It then applies cell edits by splicing only the byte ranges that
//! belong to changed cells/rows and dimension metadata. Every other byte of the
//! worksheet XML (declaration, comments, PIs, CDATA/entities, unknown
//! attributes, extension lists, merged cells, drawings, and all other
//! elements) is copied verbatim.

use std::collections::BTreeMap;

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
    let layout = scan_worksheet_xml(part, xml, limits)?;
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
            // Validate encoding eagerly; actual planning happens in `finish`.
            let _ = crate::lossless::plan_cell_write(
                Some(&Cell::from_value(value.clone())),
                None,
                crate::options::CachedValueMode::PreserveCached,
                &Limits::default(),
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
            &Limits::default(),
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

#[derive(Debug, Clone)]
struct CellChildLayout {
    local: String,
    start: usize,
    end: usize,
}

struct RowBuilder {
    row_number: u32,
    has_r: bool,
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
    frames: Vec<BTreeMap<String, String>>,
}

impl NamespaceScope {
    pub(crate) fn new() -> Self {
        Self { frames: Vec::new() }
    }

    pub(crate) fn push_frame(
        &mut self,
        part: &str,
        element: &BytesStart<'_>,
        raw_offset: usize,
    ) -> OoxmlResult<()> {
        let mut frame = BTreeMap::new();
        for attribute in element.attributes() {
            let attribute = attribute.map_err(|error| {
                xml_error(part, raw_offset, format!("invalid attribute: {error}"))
            })?;
            let key = attribute.key.as_ref();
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
                if frame.insert(String::new(), value.into_owned()).is_some() {
                    return Err(xml_error(part, raw_offset, "duplicate xmlns declaration"));
                }
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                if prefix.is_empty() {
                    return Err(xml_error(
                        part,
                        raw_offset,
                        "empty namespace declaration prefix",
                    ));
                }
                if frame
                    .insert(prefix.to_owned(), value.into_owned())
                    .is_some()
                {
                    return Err(xml_error(
                        part,
                        raw_offset,
                        format!("duplicate namespace declaration for prefix '{prefix}'"),
                    ));
                }
            }
        }
        self.frames.push(frame);
        Ok(())
    }

    pub(crate) fn pop_frame(&mut self) {
        self.frames.pop();
    }

    pub(crate) fn resolve(&self, prefix: &str) -> Option<String> {
        if prefix == "xml" {
            return Some("http://www.w3.org/XML/1998/namespace".to_owned());
        }
        for frame in self.frames.iter().rev() {
            if let Some(value) = frame.get(prefix) {
                return if value.is_empty() {
                    None
                } else {
                    Some(value.clone())
                };
            }
        }
        None
    }
}

pub(crate) fn split_qname(
    part: &str,
    raw_name: &str,
    offset: usize,
) -> OoxmlResult<(Option<String>, String)> {
    match raw_name.rsplit_once(':') {
        Some((prefix, local)) if !prefix.is_empty() && !local.is_empty() => {
            Ok((Some(prefix.to_owned()), local.to_owned()))
        }
        Some(_) => Err(xml_error(
            part,
            offset,
            format!("invalid qualified name {raw_name:?}"),
        )),
        None if raw_name.is_empty() => Err(xml_error(part, offset, "empty element name")),
        None => Ok((None, raw_name.to_owned())),
    }
}

pub(crate) fn scan_worksheet_xml(
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<WorksheetLayout> {
    if xml.len() as u64 > limits.max_entry_bytes {
        return Err(OoxmlError::PartTooLarge {
            part: part.to_owned(),
            size: xml.len() as u64,
            limit: limits.max_entry_bytes,
        });
    }
    let mut encoding: Option<XmlEncoding> = None;
    let mut scope = NamespaceScope::new();
    let mut root: Option<RootLayout> = None;
    let mut root_namespace: Option<String> = None;
    let mut root_open_child: Option<usize> = None;
    let mut root_open_child_ended: Option<usize> = None;
    let mut sheet_data_builder: Option<SheetDataLayout> = None;
    let mut sheet_data_open_depth: Option<u32> = None;
    let mut rows: BTreeMap<u32, RowLayout> = BTreeMap::new();
    let mut dimension: Option<DimensionLayout> = None;
    let mut current_row: Option<RowBuilder> = None;
    let mut current_cell: Option<CellBuilder> = None;
    let mut open_cell_child: Option<(String, usize)> = None;
    let mut last_row: u32 = 0;

    visit_xml_events(part, xml, limits, |event, depth, span| {
        encoding = Some(span.encoding);
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let raw_start = span.raw_start;
                let raw_end = span.raw_end;
                scope.push_frame(part, element, raw_start)?;
                let raw_name = element.name().into_inner();
                let (prefix, local) = split_qname(part, raw_name, raw_start)?;
                let namespace = match &prefix {
                    Some(prefix) => scope.resolve(prefix),
                    None => scope.resolve(""),
                };

                if depth == 1 {
                    if root.is_some() {
                        return Err(invalid_worksheet(part, "multiple <worksheet> roots"));
                    }
                    if local != "worksheet" || !is_spreadsheet_namespace(namespace.as_deref()) {
                        return Err(invalid_worksheet(
                            part,
                            format!(
                                "expected <worksheet> in a SpreadsheetML namespace, found <{raw_name}> with namespace {:?}",
                                namespace
                            ),
                        ));
                    }
                    let ns = namespace.unwrap_or_default();
                    root_namespace = Some(ns.clone());
                    root = Some(RootLayout {
                        prefix,
                        qname: raw_name.to_owned(),
                        namespace: ns,
                        start: raw_start,
                        start_tag_end: raw_end,
                        end: if is_empty { raw_end } else { 0 },
                        end_tag_start: None,
                        end_tag_end: None,
                        self_closing: is_empty,
                        children: Vec::new(),
                    });
                } else if depth == 2 {
                    let root_layout = root.as_mut().ok_or_else(|| {
                        invalid_worksheet(part, "element outside <worksheet> root")
                    })?;
                    let child_index = root_layout.children.len();
                    root_layout.children.push(RootChildLayout {
                        local: local.clone(),
                        namespace: namespace.clone(),
                        start: raw_start,
                        end: if is_empty { raw_end } else { 0 },
                        self_closing: is_empty,
                    });
                    if !is_empty {
                        root_open_child = Some(child_index);
                    }
                    let is_root_ns = root_namespace.as_deref() == namespace.as_deref();
                    if is_root_ns && local == "sheetData" {
                        if sheet_data_builder.is_some() {
                            return Err(invalid_worksheet(part, "duplicate <sheetData> element"));
                        }
                        sheet_data_builder = Some(SheetDataLayout {
                            prefix: prefix.clone(),
                            qname: raw_name.to_owned(),
                            start: raw_start,
                            start_tag_end: raw_end,
                            end: if is_empty { raw_end } else { 0 },
                            end_tag_start: None,
                            end_tag_end: None,
                            self_closing: is_empty,
                            other_child_start: None,
                        });
                        if !is_empty {
                            sheet_data_open_depth = Some(depth);
                        }
                    } else if is_root_ns && local == "dimension" {
                        if dimension.is_some() {
                            return Err(invalid_worksheet(part, "duplicate <dimension> element"));
                        }
                        dimension = Some(DimensionLayout {
                            start: raw_start,
                            start_tag_end: raw_end,
                        });
                    }
                } else if depth == 3
                    && sheet_data_open_depth == Some(2)
                    && let Some(row_builder) = &mut current_row
                {
                    // A nested row directly under a row is malformed; cells are
                    // handled at depth 4.
                    let _ = row_builder;
                    return Err(invalid_worksheet(part, "nested <row> element"));
                } else if depth == 3 && sheet_data_open_depth == Some(2) {
                    let is_root_ns = root_namespace.as_deref() == namespace.as_deref();
                    if is_root_ns && local == "row" {
                        if current_row.is_some() {
                            return Err(invalid_worksheet(part, "nested <row> element"));
                        }
                        let row_value = crate::xml::attribute_local_value(
                            part,
                            element,
                            "r",
                            raw_start as u64,
                        )?;
                        let (row_number, has_r) = match row_value {
                            Some(text) => {
                                let trimmed = text.trim();
                                let row = trimmed.parse::<u32>().map_err(|_| {
                                    invalid_worksheet(
                                        part,
                                        format!("invalid row number {trimmed:?}"),
                                    )
                                })?;
                                if row == 0 || row > MAX_ROWS {
                                    return Err(invalid_worksheet(
                                        part,
                                        format!(
                                            "row number {row} is out of bounds (1..={MAX_ROWS})"
                                        ),
                                    ));
                                }
                                (row, true)
                            }
                            None => {
                                let row = last_row.checked_add(1).ok_or_else(|| {
                                    invalid_worksheet(part, "row number overflow")
                                })?;
                                if row > MAX_ROWS {
                                    return Err(invalid_worksheet(
                                        part,
                                        format!(
                                            "inferred row number {row} is out of bounds (1..={MAX_ROWS})"
                                        ),
                                    ));
                                }
                                (row, false)
                            }
                        };
                        if row_number <= last_row {
                            return Err(invalid_worksheet(
                                part,
                                format!(
                                    "row {row_number} is out of order or duplicated (previous row {last_row})"
                                ),
                            ));
                        }
                        last_row = row_number;
                        if is_empty {
                            let layout = RowLayout {
                                row_number,
                                has_r,
                                prefix,
                                qname: raw_name.to_owned(),
                                start: raw_start,
                                start_tag_end: raw_end,
                                end: raw_end,
                                end_tag_start: None,
                                self_closing: true,
                                cells: Vec::new(),
                                first_other_child_start: None,
                            };
                            if rows.insert(row_number, layout).is_some() {
                                return Err(invalid_worksheet(part, "duplicate row"));
                            }
                        } else {
                            current_row = Some(RowBuilder {
                                row_number,
                                has_r,
                                prefix,
                                qname: raw_name.to_owned(),
                                start: raw_start,
                                start_tag_end: raw_end,
                                cells: Vec::new(),
                                previous_col: 0,
                                first_other_child_start: None,
                            });
                        }
                    } else if let Some(sheet_data) = &mut sheet_data_builder
                        && sheet_data.other_child_start.is_none()
                    {
                        sheet_data.other_child_start = Some(raw_start);
                    }
                } else if depth == 4
                    && let Some(row) = &mut current_row
                {
                    let is_root_ns = root_namespace.as_deref() == namespace.as_deref();
                    if is_root_ns && local == "c" {
                        if current_cell.is_some() {
                            return Err(invalid_worksheet(part, "nested <c> element"));
                        }
                        let r_value = crate::xml::attribute_local_value(
                            part,
                            element,
                            "r",
                            raw_start as u64,
                        )?;
                        let (addr, has_r) = match r_value {
                            Some(text) => {
                                let trimmed = text.trim();
                                let addr = CellAddr::parse_a1(trimmed).map_err(|error| {
                                    invalid_worksheet(
                                        part,
                                        format!(
                                            "invalid cell reference {trimmed:?} in row {}: {error}",
                                            row.row_number
                                        ),
                                    )
                                })?;
                                if addr.row() != row.row_number {
                                    return Err(invalid_worksheet(
                                        part,
                                        format!(
                                            "cell {addr} does not belong to enclosing row {}",
                                            row.row_number
                                        ),
                                    ));
                                }
                                if addr.col() <= row.previous_col {
                                    return Err(invalid_worksheet(
                                        part,
                                        format!(
                                            "cell {addr} is out of order or duplicated (previous column {})",
                                            row.previous_col
                                        ),
                                    ));
                                }
                                row.previous_col = addr.col();
                                (addr, true)
                            }
                            None => {
                                let col = row.previous_col.checked_add(1).ok_or_else(|| {
                                    invalid_worksheet(part, "cell column overflow")
                                })?;
                                if col > MAX_COLS {
                                    return Err(invalid_worksheet(
                                        part,
                                        format!(
                                            "inferred column {col} in row {} exceeds {MAX_COLS}",
                                            row.row_number
                                        ),
                                    ));
                                }
                                let addr = CellAddr::new(row.row_number, col).map_err(|error| {
                                    invalid_worksheet(
                                        part,
                                        format!(
                                            "invalid inferred cell address in row {}: {error}",
                                            row.row_number
                                        ),
                                    )
                                })?;
                                row.previous_col = col;
                                (addr, false)
                            }
                        };
                        let builder = CellBuilder {
                            addr,
                            has_r,
                            prefix,
                            qname: raw_name.to_owned(),
                            start: raw_start,
                            start_tag_end: raw_end,
                            children: Vec::new(),
                            first_other_child_start: None,
                            complex_formula: false,
                        };
                        if is_empty {
                            row.cells.push(CellLayout {
                                addr: builder.addr,
                                has_r: builder.has_r,
                                prefix: builder.prefix,
                                qname: builder.qname,
                                start: builder.start,
                                start_tag_end: builder.start_tag_end,
                                end: raw_end,
                                end_tag_start: None,
                                self_closing: true,
                                children: Vec::new(),
                                first_other_child_start: None,
                                complex_formula: false,
                            });
                        } else {
                            current_cell = Some(builder);
                        }
                    } else if row.first_other_child_start.is_none() {
                        row.first_other_child_start = Some(raw_start);
                    }
                } else if depth == 5
                    && let Some(cell) = &mut current_cell
                {
                    let is_root_ns = root_namespace.as_deref() == namespace.as_deref();
                    if is_root_ns
                        && local == "f"
                        && let Some(formula_type) =
                            crate::xml::attribute_local_value(part, element, "t", raw_start as u64)?
                        && formula_type.trim() != "normal"
                    {
                        cell.complex_formula = true;
                    }
                    if is_root_ns && matches!(local.as_str(), "f" | "v" | "is") {
                        if cell.children.iter().any(|child| child.local == local) {
                            return Err(invalid_worksheet(
                                part,
                                format!("cell {} has duplicate <{local}> element", cell.addr),
                            ));
                        }
                        if is_empty {
                            cell.children.push(CellChildLayout {
                                local,
                                start: raw_start,
                                end: raw_end,
                            });
                        } else {
                            open_cell_child = Some((local, raw_start));
                        }
                    } else if cell.first_other_child_start.is_none() {
                        cell.first_other_child_start = Some(raw_start);
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
                Ok(())
            }
            Event::End(element) => {
                let start = span.raw_start;
                let end = span.raw_end;
                let _ = element;
                if depth == 5
                    && let Some((child_local, child_start)) = open_cell_child.take()
                {
                    if let Some(cell) = &mut current_cell {
                        if cell.children.iter().any(|child| child.local == child_local) {
                            return Err(invalid_worksheet(
                                part,
                                format!("cell {} has duplicate <{child_local}> element", cell.addr),
                            ));
                        }
                        cell.children.push(CellChildLayout {
                            local: child_local,
                            start: child_start,
                            end,
                        });
                    }
                } else if depth == 4
                    && let Some(builder) = current_cell.take()
                    && let Some(row) = &mut current_row
                {
                    row.cells.push(CellLayout {
                        addr: builder.addr,
                        has_r: builder.has_r,
                        prefix: builder.prefix,
                        qname: builder.qname,
                        start: builder.start,
                        start_tag_end: builder.start_tag_end,
                        end,
                        end_tag_start: Some(start),
                        self_closing: false,
                        children: builder.children,
                        first_other_child_start: builder.first_other_child_start,
                        complex_formula: builder.complex_formula,
                    });
                } else if depth == 3
                    && let Some(builder) = current_row.take()
                {
                    let layout = RowLayout {
                        row_number: builder.row_number,
                        has_r: builder.has_r,
                        prefix: builder.prefix,
                        qname: builder.qname,
                        start: builder.start,
                        start_tag_end: builder.start_tag_end,
                        end,
                        end_tag_start: Some(start),
                        self_closing: false,
                        cells: builder.cells,
                        first_other_child_start: builder.first_other_child_start,
                    };
                    if rows.insert(layout.row_number, layout).is_some() {
                        return Err(invalid_worksheet(part, "duplicate row"));
                    }
                } else if depth == 2 {
                    if let Some(index) = root_open_child.take()
                        && let Some(root_layout) = root.as_mut()
                        && let Some(child) = root_layout.children.get_mut(index)
                    {
                        child.end = end;
                        child.self_closing = false;
                        root_open_child_ended = Some(index);
                    }
                    if sheet_data_open_depth == Some(2)
                        && let Some(sheet_data) = &mut sheet_data_builder
                    {
                        sheet_data.end = end;
                        sheet_data.end_tag_start = Some(start);
                        sheet_data.end_tag_end = Some(end);
                        sheet_data.self_closing = false;
                        sheet_data_open_depth = None;
                    }
                } else if depth == 1
                    && let Some(root_layout) = root.as_mut()
                {
                    root_layout.end = end;
                    root_layout.end_tag_start = Some(start);
                    root_layout.end_tag_end = Some(end);
                    root_layout.self_closing = false;
                }
                let _ = root_open_child_ended;
                scope.pop_frame();
                Ok(())
            }
            Event::Decl(_)
            | Event::Comment(_)
            | Event::PI(_)
            | Event::Text(_)
            | Event::CData(_)
            | Event::GeneralRef(_) => Ok(()),
            Event::DocType(_) => Err(OoxmlError::DtdForbidden {
                part: part.to_owned(),
            }),
            Event::Eof => Ok(()),
        }
    })?;

    let encoding = encoding.ok_or_else(|| invalid_worksheet(part, "empty XML document"))?;
    let root = root.ok_or_else(|| invalid_worksheet(part, "missing <worksheet> root element"))?;
    let sheet_data = sheet_data_builder;
    if let Some(sheet_data) = &sheet_data {
        if sheet_data.self_closing {
            // Fine: empty sheetData.
        } else if sheet_data.end_tag_start.is_none() {
            return Err(invalid_worksheet(part, "unterminated <sheetData>"));
        }
    }
    Ok(WorksheetLayout {
        encoding,
        root,
        sheet_data,
        rows,
        dimension,
    })
}

pub(crate) fn patch_worksheet_with_changes(
    part: &str,
    xml: &[u8],
    changes: &[WorksheetChange<'_>],
    options: &EmitOptions,
    limits: &Limits,
) -> OoxmlResult<Vec<u8>> {
    let layout = scan_worksheet_xml(part, xml, limits)?;
    patch_worksheet_with_layout(
        part,
        xml,
        &layout,
        changes,
        options.cached_values,
        limits,
        true,
    )
}

fn patch_worksheet_with_layout(
    part: &str,
    xml: &[u8],
    layout: &WorksheetLayout,
    changes: &[WorksheetChange<'_>],
    mode: crate::options::CachedValueMode,
    limits: &Limits,
    allow_document_conversions: bool,
) -> OoxmlResult<Vec<u8>> {
    let mut edits = RawEditSet::new(layout.encoding);
    let mut sorted_changes: Vec<WorksheetChange<'_>> = changes.to_vec();
    sorted_changes.sort_by_key(|change| change.addr);

    let mut planned: Vec<(CellAddr, CellWritePlan)> = Vec::new();
    for change in &sorted_changes {
        // Document-level conversions emitted only through `emit_document`:
        // shared members may be converted to normal formulas, and dynamic
        // array anchors may be replaced/cleared by the spill-aware API. The
        // public direct patcher keeps rejecting all complex formula cells.
        let baseline_kind = change.baseline.and_then(Cell::formula).map(Formula::kind);
        let shared_member_conversion =
            allow_document_conversions && baseline_kind.is_some_and(|kind| kind.is_shared());
        let dynamic_anchor_conversion =
            allow_document_conversions && baseline_kind.is_some_and(|kind| kind.is_dynamic_array());
        let complex_conversion_allowed = shared_member_conversion || dynamic_anchor_conversion;
        // Reject edits targeting unsupported complex formula ownership even if
        // the caller bypassed core document validation.
        if let Some(baseline) = change.baseline
            && let Some(formula) = baseline.formula()
            && !formula.kind().is_normal()
            && !complex_conversion_allowed
        {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cell {} contains a {} formula that cannot be edited losslessly",
                    change.addr,
                    formula.kind().name()
                ),
            });
        }
        if let Some(row) = layout.rows.get(&change.addr.row())
            && let Some(existing) = find_cell(row, change.addr.col())
            && existing.complex_formula
            && !complex_conversion_allowed
        {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cell {} contains a shared/array/data-table/dynamic-array formula that cannot be edited losslessly",
                    change.addr
                ),
            });
        }
        let plan = plan_cell_write(change.current, change.baseline, mode, limits)?;
        planned.push((change.addr, plan));
    }

    // Gather inserts by row.
    let mut missing_row_cells: BTreeMap<u32, Vec<(CellAddr, &Cell, EncodedCellContent)>> =
        BTreeMap::new();
    let mut existing_row_inserts: BTreeMap<u32, Vec<(CellAddr, &Cell, EncodedCellContent)>> =
        BTreeMap::new();
    let mut extent_cells: Vec<CellAddr> = Vec::new();

    for (addr, plan) in &planned {
        match plan {
            CellWritePlan::PreserveUnchanged => continue,
            CellWritePlan::Remove => {
                if let Some(row) = layout.rows.get(&addr.row())
                    && let Some(cell) = find_cell(row, addr.col())
                {
                    edits.replace_raw(cell.start, cell.end, Vec::new());
                }
                continue;
            }
            CellWritePlan::Encode(encoded) => {
                extent_cells.push(*addr);
                let Some(change) = sorted_changes.iter().find(|change| change.addr == *addr) else {
                    continue;
                };
                let Some(current) = change.current else {
                    return Err(invalid_worksheet(
                        part,
                        format!("encoded plan for {addr} has no current cell"),
                    ));
                };
                if let Some(row) = layout.rows.get(&addr.row()) {
                    if let Some(cell) = find_cell(row, addr.col()) {
                        apply_existing_cell_update(
                            part,
                            xml,
                            layout.encoding,
                            cell,
                            encoded,
                            mode,
                            &mut edits,
                        )?;
                    } else {
                        existing_row_inserts.entry(addr.row()).or_default().push((
                            *addr,
                            current,
                            encoded.clone(),
                        ));
                    }
                } else {
                    if addr.row() == 0 || addr.row() > MAX_ROWS {
                        return Err(invalid_worksheet(
                            part,
                            format!("row {} is out of bounds", addr.row()),
                        ));
                    }
                    missing_row_cells.entry(addr.row()).or_default().push((
                        *addr,
                        current,
                        encoded.clone(),
                    ));
                }
            }
        }
    }

    for (row_number, inserts) in existing_row_inserts {
        let row = layout
            .rows
            .get(&row_number)
            .ok_or_else(|| invalid_worksheet(part, "row vanished during planning"))?;
        let mut inserts = inserts;
        inserts.sort_by_key(|(addr, _, _)| addr.col());
        if row.self_closing {
            if !row.cells.is_empty() {
                return Err(invalid_worksheet(
                    part,
                    "self-closing row unexpectedly contains cells",
                ));
            }
            let tag_text = decode_start_tag_for_edit(
                part,
                layout.encoding,
                xml,
                row.start,
                row.start_tag_end,
            )?;
            let opened = expand_self_closing_tag(&tag_text)?;
            let mut replacement = opened;
            for (addr, cell, encoded) in &inserts {
                replacement.push_str(&build_new_cell_xml(
                    row.prefix.as_deref(),
                    *addr,
                    cell,
                    encoded,
                )?);
            }
            replacement.push_str(&format!("</{}>", row.qname));
            edits.replace_utf8(row.start, row.end, &replacement);
            continue;
        }
        for (addr, cell, encoded) in inserts {
            let col = addr.col();
            let position = row
                .cells
                .iter()
                .position(|candidate| candidate.addr.col() > col)
                .unwrap_or(row.cells.len());
            if position < row.cells.len() {
                let next = &row.cells[position];
                if next.addr.col() == col {
                    return Err(invalid_worksheet(
                        part,
                        format!("duplicate cell {addr} during insertion"),
                    ));
                }
                if !next.has_r {
                    return Err(OoxmlError::UnsupportedEdit {
                        detail: format!(
                            "cannot insert cell {addr} before a cell without an explicit r attribute; layout ordering cannot be proven"
                        ),
                    });
                }
            }
            let anchor = if position < row.cells.len() {
                row.cells[position].start
            } else {
                row.first_other_child_start
                    .unwrap_or(row.end_tag_start.unwrap_or(row.end))
            };
            let cell_xml = build_new_cell_xml(row.prefix.as_deref(), addr, cell, &encoded)?;
            edits.insert_utf8(anchor, &cell_xml);
        }
    }

    if !missing_row_cells.is_empty() {
        // Validate every new row against implicit ordering of the next row.
        for row_number in missing_row_cells.keys() {
            if let Some((_, next)) = layout.rows.range((*row_number + 1)..).next()
                && !next.has_r
            {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: format!(
                        "cannot insert row {row_number} before a row without an explicit r attribute; layout ordering cannot be proven"
                    ),
                });
            }
        }
        let row_prefix = layout
            .sheet_data
            .as_ref()
            .and_then(|sheet_data| sheet_data.prefix.clone())
            .or_else(|| layout.root.prefix.clone());
        let mut new_rows = String::new();
        for (row_number, cells) in &missing_row_cells {
            let mut cells = cells.clone();
            cells.sort_by_key(|(addr, _, _)| addr.col());
            let qname = qualified_name(row_prefix.as_deref(), "row");
            new_rows.push_str(&format!("<{qname} r=\"{row_number}\">"));
            for (addr, cell, encoded) in &cells {
                new_rows.push_str(&build_new_cell_xml(
                    row_prefix.as_deref(),
                    *addr,
                    cell,
                    encoded,
                )?);
            }
            new_rows.push_str(&format!("</{qname}>"));
        }

        if let Some(sheet_data) = &layout.sheet_data {
            if sheet_data.self_closing {
                let tag_text = decode_start_tag_for_edit(
                    part,
                    layout.encoding,
                    xml,
                    sheet_data.start,
                    sheet_data.start_tag_end,
                )?;
                let opened = expand_self_closing_tag(&tag_text)?;
                let replacement = format!("{opened}{new_rows}</{}>", sheet_data.qname);
                edits.replace_utf8(sheet_data.start, sheet_data.end, &replacement);
            } else {
                for row_number in missing_row_cells.keys() {
                    let anchor = layout
                        .rows
                        .range((*row_number + 1)..)
                        .next()
                        .map(|(_, row)| row.start)
                        .unwrap_or_else(|| {
                            sheet_data
                                .other_child_start
                                .unwrap_or(sheet_data.end_tag_start.unwrap_or(sheet_data.end))
                        });
                    // Find the newly generated row XML for this row in order.
                    let row_prefix_local = sheet_data
                        .prefix
                        .as_deref()
                        .or(layout.root.prefix.as_deref());
                    let qname = qualified_name(row_prefix_local, "row");
                    let cells = &missing_row_cells[row_number];
                    let mut row_xml = format!("<{qname} r=\"{row_number}\">");
                    for (addr, cell, encoded) in cells {
                        row_xml.push_str(&build_new_cell_xml(
                            row_prefix_local,
                            *addr,
                            cell,
                            encoded,
                        )?);
                    }
                    row_xml.push_str(&format!("</{qname}>"));
                    edits.insert_utf8(anchor, &row_xml);
                }
            }
        } else {
            let qname = qualified_name(layout.root.prefix.as_deref(), "sheetData");
            let sheet_data_xml = format!("<{qname}>{new_rows}</{qname}>");
            if layout.root.self_closing {
                let tag_text = decode_start_tag_for_edit(
                    part,
                    layout.encoding,
                    xml,
                    layout.root.start,
                    layout.root.start_tag_end,
                )?;
                let opened = expand_self_closing_tag(&tag_text)?;
                let replacement = format!("{opened}{sheet_data_xml}</{}>", layout.root.qname);
                edits.replace_utf8(layout.root.start, layout.root.end, &replacement);
            } else {
                let anchor = worksheet_insertion_anchor(part, &layout.root)?;
                edits.insert_utf8(anchor, &sheet_data_xml);
            }
        }
    }

    // Expand an existing <dimension> when an inserted/updated cell extends it.
    if !extent_cells.is_empty()
        && let Some(dimension) = &layout.dimension
    {
        apply_dimension_update(
            part,
            xml,
            layout.encoding,
            dimension,
            &extent_cells,
            &mut edits,
        )?;
    }

    edits.finish(xml, part, limits)
}

fn apply_existing_cell_update(
    part: &str,
    xml: &[u8],
    encoding: XmlEncoding,
    cell: &CellLayout,
    encoded: &EncodedCellContent,
    mode: crate::options::CachedValueMode,
    edits: &mut RawEditSet,
) -> OoxmlResult<()> {
    let tag_text = decode_start_tag_for_edit(part, encoding, xml, cell.start, cell.start_tag_end)?;
    let tag = parse_start_tag(&tag_text).map_err(|detail| {
        invalid_worksheet(
            part,
            format!("malformed start tag for cell {}: {detail}", cell.addr),
        )
    })?;
    if tag.local != "c" || tag.self_closing != cell.self_closing {
        return Err(invalid_worksheet(
            part,
            format!("cell {} start tag layout mismatch", cell.addr),
        ));
    }
    if mode == crate::options::CachedValueMode::WriteComputed
        && encoded.inner.contains("<f")
        && encoded.inner.contains("<v")
        && (tag.attr("cm").is_some() || tag.attr("vm").is_some())
    {
        return Err(OoxmlError::UnsupportedEdit {
            detail: format!(
                "cannot write cached formula values for cell {} carrying cm/vm metadata; dynamic-array/metadata cache writes are fail-closed",
                cell.addr
            ),
        });
    }
    let local_edits = cell_type_edits(&tag, encoded.type_attr)?;
    let inner = prefix_inner_xml(&encoded.inner, cell.prefix.as_deref());
    if cell.self_closing {
        let updated_tag = apply_local_edits(&tag_text, local_edits)?;
        let opened = expand_self_closing_tag(&updated_tag)?;
        let full = format!("{opened}{inner}</{}>", cell.qname);
        edits.replace_utf8(cell.start, cell.end, &full);
        return Ok(());
    }
    // Apply type attribute edits (if any) to the start tag only.
    apply_raw_local_tag_edits(encoding, xml, cell.start, &tag_text, local_edits, edits);
    // Replace/remove existing f/v/is children while preserving all other bytes.
    let mut children: Vec<&CellChildLayout> = cell.children.iter().collect();
    children.sort_by_key(|child| child.start);
    if let Some(first) = children.first() {
        edits.replace_utf8(first.start, first.end, &inner);
        for child in children.into_iter().skip(1) {
            edits.replace_raw(child.start, child.end, Vec::new());
        }
    } else {
        let anchor = cell
            .first_other_child_start
            .unwrap_or(cell.end_tag_start.unwrap_or(cell.end));
        edits.insert_utf8(anchor, &inner);
    }
    Ok(())
}

fn cell_type_edits(
    tag: &crate::lossless::RawStartTag,
    desired: Option<&str>,
) -> OoxmlResult<Vec<crate::lossless::LocalEdit>> {
    match desired {
        None => {
            if tag
                .attr("t")
                .is_some_and(|attribute| attribute.raw_value.trim() == "n")
            {
                Ok(Vec::new())
            } else {
                attr_local_edits(tag, "t", None)
            }
        }
        Some(value) => attr_local_edits(tag, "t", Some(value)),
    }
}

fn apply_raw_local_tag_edits(
    encoding: XmlEncoding,
    xml: &[u8],
    raw_start: usize,
    tag_text: &str,
    local_edits: Vec<crate::lossless::LocalEdit>,
    edits: &mut RawEditSet,
) {
    let _ = xml;
    for edit in local_edits {
        let start = raw_start + raw_delta(encoding, tag_text, edit.start);
        let end = raw_start + raw_delta(encoding, tag_text, edit.end);
        if start == end {
            edits.insert_utf8(start, &edit.replacement);
        } else {
            edits.replace_utf8(start, end, &edit.replacement);
        }
    }
}

fn find_cell(row: &RowLayout, col: u32) -> Option<&CellLayout> {
    row.cells.iter().find(|cell| cell.addr.col() == col)
}

fn qualified_name(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{local}"),
        _ => local.to_owned(),
    }
}

fn build_new_cell_xml(
    prefix: Option<&str>,
    addr: CellAddr,
    cell: &Cell,
    encoded: &EncodedCellContent,
) -> OoxmlResult<String> {
    let qname = qualified_name(prefix, "c");
    let mut attrs = format!(" r=\"{}\"", addr.to_a1());
    if let Some(style) = cell.style_index() {
        attrs.push_str(&format!(" s=\"{style}\""));
    }
    if let Some(cm) = cell.metadata_cm() {
        attrs.push_str(&format!(" cm=\"{cm}\""));
    }
    if let Some(vm) = cell.metadata_vm() {
        attrs.push_str(&format!(" vm=\"{vm}\""));
    }
    if let Some(cell_type) = encoded.type_attr {
        attrs.push_str(&format!(" t=\"{cell_type}\""));
    }
    if cell_content_is_empty(cell) {
        return Ok(format!("<{qname}{attrs}/>"));
    }
    let inner = prefix_inner_xml(&encoded.inner, prefix);
    Ok(format!("<{qname}{attrs}>{inner}</{qname}>"))
}

fn cell_content_is_empty(cell: &Cell) -> bool {
    matches!(cell.content(), CellContent::Value(CellValue::Empty))
}

fn worksheet_insertion_anchor(part: &str, root: &RootLayout) -> OoxmlResult<usize> {
    // Insert <sheetData> before the first known schema successor inside the
    // SpreadsheetML namespace. Unknown SpreadsheetML children make ordering
    // unprovable and fail closed; ignorable foreign-namespace markup is
    // preserved and skipped for the anchor decision.
    const SHEET_DATA_ORDER: u8 = 6;
    let mut anchor: Option<usize> = None;
    for child in &root.children {
        if child.namespace.as_deref() != Some(root.namespace.as_str()) {
            continue;
        }
        if let Some(order) = worksheet_child_order(&child.local) {
            if order > SHEET_DATA_ORDER && anchor.is_none() {
                anchor = Some(child.start);
            }
        } else {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cannot insert <sheetData> because worksheet child <{}> has unprovable schema order",
                    child.local
                ),
            });
        }
    }
    anchor
        .or(root.end_tag_start)
        .ok_or_else(|| invalid_worksheet(part, "worksheet root has no insertion point"))
}

fn worksheet_child_order(local: &str) -> Option<u8> {
    Some(match local {
        "sheetPr" => 1,
        "dimension" => 2,
        "sheetViews" => 3,
        "sheetFormatPr" => 4,
        "cols" => 5,
        "sheetData" => 6,
        "sheetCalcPr" => 7,
        "sheetProtection" => 8,
        "protectedRanges" => 9,
        "scenarios" => 10,
        "autoFilter" => 11,
        "sortState" => 12,
        "dataConsolidate" => 13,
        "customSheetViews" => 14,
        "mergeCells" => 15,
        "phoneticPr" => 16,
        "conditionalFormatting" => 17,
        "dataValidations" => 18,
        "hyperlinks" => 19,
        "printOptions" => 20,
        "pageMargins" => 21,
        "pageSetup" => 22,
        "headerFooter" => 23,
        "rowBreaks" => 24,
        "colBreaks" => 25,
        "customProperties" => 26,
        "cellWatches" => 27,
        "ignoredErrors" => 28,
        "smartTags" => 29,
        "drawing" => 30,
        "legacyDrawing" => 31,
        "legacyDrawingHF" => 32,
        "picture" => 33,
        "oleObjects" => 34,
        "controls" => 35,
        "webPublishItems" => 36,
        "tableParts" => 37,
        "extLst" => 38,
        _ => return None,
    })
}

fn apply_dimension_update(
    part: &str,
    xml: &[u8],
    encoding: XmlEncoding,
    dimension: &DimensionLayout,
    cells: &[CellAddr],
    edits: &mut RawEditSet,
) -> OoxmlResult<()> {
    let tag_text = decode_start_tag_for_edit(
        part,
        encoding,
        xml,
        dimension.start,
        dimension.start_tag_end,
    )?;
    let tag = parse_start_tag(&tag_text).map_err(|detail| {
        invalid_worksheet(part, format!("malformed <dimension> start tag: {detail}"))
    })?;
    let Some(ref_attr) = tag.attr("ref") else {
        return Err(OoxmlError::UnsupportedEdit {
            detail: "<dimension> element has no ref attribute; cannot update bounds losslessly"
                .to_owned(),
        });
    };
    let raw_ref = ref_attr.raw_value.trim();
    let mut range = RangeRef::parse_a1(raw_ref).map_err(|error| OoxmlError::UnsupportedEdit {
        detail: format!("<dimension ref={raw_ref:?}> is not a provable cell range: {error}"),
    })?;
    if range.is_whole_columns() || range.is_whole_rows() {
        return Err(OoxmlError::UnsupportedEdit {
            detail: "<dimension> with whole-row/column bounds cannot be updated losslessly"
                .to_owned(),
        });
    }
    let mut top_left = range.top_left();
    let mut bottom_right = range.bottom_right();
    let mut changed = false;
    for addr in cells {
        let mut min_row = top_left.row();
        let mut max_row = bottom_right.row();
        let mut min_col = top_left.col();
        let mut max_col = bottom_right.col();
        if addr.row() < min_row {
            min_row = addr.row();
            changed = true;
        }
        if addr.row() > max_row {
            max_row = addr.row();
            changed = true;
        }
        if addr.col() < min_col {
            min_col = addr.col();
            changed = true;
        }
        if addr.col() > max_col {
            max_col = addr.col();
            changed = true;
        }
        if changed {
            top_left = CellAddr::new(min_row, min_col).map_err(|error| {
                invalid_worksheet(part, format!("invalid dimension extent: {error}"))
            })?;
            bottom_right = CellAddr::new(max_row, max_col).map_err(|error| {
                invalid_worksheet(part, format!("invalid dimension extent: {error}"))
            })?;
        }
    }
    if !changed {
        return Ok(());
    }
    range = RangeRef::from_addrs(top_left, bottom_right)
        .map_err(|error| invalid_worksheet(part, format!("invalid dimension range: {error}")))?;
    let new_ref = format!(
        "{}:{}",
        range.top_left().to_a1(),
        range.bottom_right().to_a1()
    );
    let local_edits = attr_local_edits(&tag, "ref", Some(&new_ref))?;
    apply_raw_local_tag_edits(
        encoding,
        xml,
        dimension.start,
        &tag_text,
        local_edits,
        edits,
    );
    Ok(())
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
        .map(|part| part.payload())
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
                let namespace = match &prefix {
                    Some(prefix) => scope.resolve(prefix),
                    None => scope.resolve(""),
                };
                if depth == 1 {
                    if local != "workbook" || !is_spreadsheet_namespace(namespace.as_deref()) {
                        return Err(OoxmlError::InvalidWorkbook {
                            part: workbook_part.to_string(),
                            detail: format!("expected <workbook>, found <{raw_name}>"),
                        });
                    }
                    root_ns = namespace;
                } else if depth == 2
                    && root_ns.as_deref() == namespace.as_deref()
                    && local == "sheets"
                    && !is_empty
                {
                    in_sheets_depth = Some(depth);
                } else if in_sheets_depth.is_some_and(|parent| depth == parent + 1)
                    && root_ns.as_deref() == namespace.as_deref()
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
        .map(|part| part.payload())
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
