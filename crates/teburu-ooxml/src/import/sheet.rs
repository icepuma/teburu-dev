//! Streaming worksheet parser (`xl/worksheets/*.xml`):
//! `<sheetData>`, rows/cells, all cell value types, cached values, inline
//! strings, and formula forms (normal, shared, array, data table, dynamic).

mod decode;

use decode::{consume_cells, finish_cell};

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use quick_xml::events::{BytesStart, Event};
use teburu_core::date::{CivilDate, CivilTime};
use teburu_core::sheet::SheetDataBuilder;
use teburu_core::{
    Cell, CellAddr, CellValue, DateSystem, ExcelError, Formula, FormulaKind, Limits, MAX_COLS,
    MAX_ROWS, RangeRef, SheetData,
};

use crate::error::{OoxmlError, OoxmlResult};
use crate::import::parse_xsd_bool;
use crate::import::rich_text::RichTextCollector;
use crate::import::shared_strings::SharedStrings;
use crate::xml::{append_xml_text, attribute_local_value, local_attributes, read_xml_stream};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellType {
    Number,
    SharedString,
    Str,
    InlineStr,
    Bool,
    Error,
    Date,
}

#[derive(Debug, Clone, Copy, Default)]
struct SharedGroup {
    master: Option<CellAddr>,
    range: Option<RangeRef>,
}

struct WorksheetCells<'a> {
    data: SheetDataBuilder,
    remaining_cells: u64,
    max_cells: u64,
    scratch: String,
    groups: BTreeMap<u32, SharedGroup>,
    pending: Vec<PendingSharedFormula>,
    dynamic_cm: &'a BTreeSet<u32>,
    dynamic_ranges: Vec<(CellAddr, RangeRef)>,
    pending_empty_formulas: Vec<(CellAddr, Option<CellValue>, CellIndexes)>,
}

struct PendingSharedFormula {
    addr: CellAddr,
    index: u32,
    raw_text: String,
    cached: Option<CellValue>,
    indexes: CellIndexes,
}

struct CellIndexes {
    style: Option<u32>,
    cm: Option<u32>,
    vm: Option<u32>,
}

impl CellIndexes {
    fn apply(self, mut cell: Cell) -> Cell {
        if let Some(style) = self.style {
            cell = cell.with_style_index(style);
        }
        if let Some(cm) = self.cm {
            cell = cell.with_metadata_cm(cm);
        }
        if let Some(vm) = self.vm {
            cell = cell.with_metadata_vm(vm);
        }
        cell
    }
}

impl WorksheetCells<'_> {
    fn check_budget(&self) -> OoxmlResult<()> {
        if self.data.len() as u64
            + self.pending.len() as u64
            + self.pending_empty_formulas.len() as u64
            >= self.remaining_cells
        {
            return Err(OoxmlError::CellLimitExceeded {
                limit: self.max_cells,
            });
        }
        Ok(())
    }

    fn finish(self) -> SheetData {
        let mut data = self.data.finish();
        // A shared formula's master or range can occur after its members.
        for pending in self.pending {
            let group = self.groups.get(&pending.index).copied().unwrap_or_default();
            let kind = FormulaKind::shared(pending.index, group.master, group.range);
            let formula = Formula::new(pending.raw_text, kind).with_cached(pending.cached);
            data.insert(
                pending.addr,
                pending.indexes.apply(Cell::from_formula(formula)),
            );
        }
        // Volatile dynamic-array spill children carry empty `<f ca="1"/>` tags.
        // Store them as their cached values when inside an imported dynamic range.
        for (addr, cached, indexes) in self.pending_empty_formulas {
            let in_dynamic_spill = self
                .dynamic_ranges
                .iter()
                .any(|&(anchor, range)| anchor != addr && range.contains(addr));
            let cell = if in_dynamic_spill {
                Cell::from_value(cached.unwrap_or_default())
            } else {
                Cell::from_formula(Formula::new("", FormulaKind::Normal).with_cached(cached))
            };
            let cell = indexes.apply(cell);
            if !cell.is_blank_storage() {
                data.insert(addr, cell);
            }
        }
        data
    }
}

struct CellState {
    addr: CellAddr,
    cell_type: CellType,
    indexes: CellIndexes,
    formula_present: bool,
    formula_raw: String,
    formula_kind: FormulaKind,
    formula_range: Option<RangeRef>,
    formula_depth: Option<u32>,
    value_present: bool,
    value_text: String,
    value_depth: Option<u32>,
    inline_present: bool,
    inline_depth: Option<u32>,
    inline_rich: RichTextCollector,
}

fn invalid_cell(part: &str, addr: CellAddr, detail: impl Into<String>) -> OoxmlError {
    OoxmlError::InvalidWorksheet {
        part: part.to_owned(),
        detail: format!("cell {addr}: {}", detail.into()),
    }
}

fn invalid_worksheet(part: &str, detail: impl Into<String>) -> OoxmlError {
    OoxmlError::InvalidWorksheet {
        part: part.to_owned(),
        detail: detail.into(),
    }
}

/// Parses one worksheet part into sparse cell data.
///
/// `remaining_cells` is the remaining workbook-wide cell budget
/// (`limits.max_cells` minus cells already stored on earlier sheets).
#[expect(
    clippy::too_many_arguments,
    reason = "internal worksheet parser threads shared strings, metadata, limits, and profiling"
)]
pub(crate) fn parse_worksheet(
    part: &str,
    xml: &mut dyn std::io::Read,
    shared: &SharedStrings,
    dynamic_cm: &BTreeSet<u32>,
    date_system: DateSystem,
    limits: &Limits,
    remaining_cells: u64,
    mut meter: Option<&mut crate::reader::Meter<'_>>,
) -> OoxmlResult<SheetData> {
    let mut cells = WorksheetCells {
        data: SheetDataBuilder::new(shared.entries.clone()),
        remaining_cells,
        max_cells: limits.max_cells,
        scratch: String::new(),
        groups: BTreeMap::new(),
        pending: Vec::new(),
        dynamic_cm,
        dynamic_ranges: Vec::new(),
        pending_empty_formulas: Vec::new(),
    };
    let mut fast_cells = 0u64;
    let mut root_checked = false;
    let mut sheet_data_depth: Option<u32> = None;
    let mut current_row: Option<u32> = None;
    let mut row_depth: Option<u32> = None;
    let mut last_row: u32 = 0;
    let mut previous_col: u32 = 0;
    let mut current_cell: Option<CellState> = None;
    let mut cell_depth: Option<u32> = None;

    read_xml_stream(
        part,
        xml,
        limits,
        |event, depth, position, rest| match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let local = element.local_name().into_inner();
                if depth == 1 {
                    if root_checked {
                        return Err(invalid_worksheet(part, "multiple root elements"));
                    }
                    root_checked = true;
                    if local != "worksheet" {
                        return Err(invalid_worksheet(
                            part,
                            format!("expected <worksheet> root element, found <{local}>"),
                        ));
                    }
                    return Ok(());
                }
                if local == "sheetData" && depth == 2 {
                    if !is_empty {
                        sheet_data_depth = Some(depth);
                    }
                    return Ok(());
                }
                let Some(sd_depth) = sheet_data_depth else {
                    return Ok(());
                };
                if local == "row" && depth == sd_depth + 1 {
                    let row = parse_row_number(part, element, position, last_row)?;
                    if let Some(raw) = attribute_local_value(part, element, "hidden", position)? {
                        let hidden = parse_xsd_bool(raw.trim()).ok_or_else(|| {
                            invalid_worksheet(part, format!("Invalid hidden flag at row {row}"))
                        })?;
                        let index = teburu_core::RowRef::new(row)
                            .map_err(|_| invalid_worksheet(part, "Invalid hidden row"))?;
                        cells.data.set_row_hidden(index, hidden);
                    }
                    last_row = row;
                    previous_col = 0;
                    if is_empty {
                        current_row = None;
                        row_depth = None;
                    } else {
                        if current_row.is_some() {
                            return Err(invalid_worksheet(
                                part,
                                format!("nested <row> at row {row}"),
                            ));
                        }
                        current_row = Some(row);
                        row_depth = Some(depth);
                        fast_cells +=
                            consume_cells(rest, part, row, &mut previous_col, shared, &mut cells)?;
                    }
                    return Ok(());
                }
                if local == "c" && depth == sd_depth + 2 {
                    let Some(row) = current_row else {
                        return Err(invalid_worksheet(part, "cell outside of a row"));
                    };
                    if row_depth.is_none() {
                        return Err(invalid_worksheet(part, "cell outside of an open row"));
                    }
                    let [r, t, s, cm, vm] =
                        local_attributes(part, element, ["r", "t", "s", "cm", "vm"], position)?;
                    let (addr, col) = parse_cell_address(part, r.as_deref(), row, previous_col)?;
                    previous_col = col;
                    let mut cell = parse_cell_state(
                        part,
                        addr,
                        t.as_deref(),
                        s.as_deref(),
                        cm.as_deref(),
                        vm.as_deref(),
                    )?;
                    cell.value_text = std::mem::take(&mut cells.scratch);
                    cell.value_text.clear();
                    if is_empty {
                        finish_cell(cell, part, shared, date_system, &mut cells)?;
                    } else {
                        if current_cell.is_some() {
                            return Err(invalid_worksheet(
                                part,
                                format!("nested cell inside cell {addr}"),
                            ));
                        }
                        current_cell = Some(cell);
                        cell_depth = Some(depth);
                    }
                    return Ok(());
                }
                if let Some(cell) = current_cell.as_mut() {
                    match local {
                        "f" => {
                            if cell.formula_present {
                                return Err(invalid_cell(part, cell.addr, "duplicate <f> element"));
                            }
                            let (kind, range) =
                                parse_formula_kind(part, element, cell.addr, position)?;
                            cell.formula_present = true;
                            cell.formula_raw.clear();
                            cell.formula_kind = kind;
                            cell.formula_range = range;
                            cell.formula_depth = if is_empty { None } else { Some(depth) };
                        }
                        "v" => {
                            if cell.value_present {
                                return Err(invalid_cell(part, cell.addr, "duplicate <v> element"));
                            }
                            cell.value_present = true;
                            cell.value_text.clear();
                            cell.value_depth = if is_empty { None } else { Some(depth) };
                        }
                        "is" => {
                            if cell.inline_present {
                                return Err(invalid_cell(
                                    part,
                                    cell.addr,
                                    "duplicate <is> element",
                                ));
                            }
                            cell.inline_present = true;
                            cell.inline_rich.reset();
                            cell.inline_depth = if is_empty { None } else { Some(depth) };
                        }
                        _ => {
                            if cell.inline_depth.is_some() && !is_empty {
                                cell.inline_rich.on_start(part, element, depth, position)?;
                            }
                        }
                    }
                }
                Ok(())
            }
            Event::End(element) => {
                let local = element.local_name().into_inner();
                if local == "sheetData" && sheet_data_depth == Some(depth) {
                    sheet_data_depth = None;
                }
                if let Some(cell) = current_cell.as_mut() {
                    if local == "f" && cell.formula_depth == Some(depth) {
                        cell.formula_depth = None;
                    } else if local == "v" && cell.value_depth == Some(depth) {
                        cell.value_depth = None;
                    } else if local == "is" && cell.inline_depth == Some(depth) {
                        cell.inline_depth = None;
                    } else if cell.inline_depth.is_some() {
                        cell.inline_rich.on_end(local, depth);
                    }
                }
                if local == "c" && cell_depth == Some(depth) {
                    if let Some(cell) = current_cell.take() {
                        finish_cell(cell, part, shared, date_system, &mut cells)?;
                    }
                    cell_depth = None;
                    if let Some(row) = current_row
                        && depth == 4
                        && sheet_data_depth == Some(2)
                    {
                        fast_cells +=
                            consume_cells(rest, part, row, &mut previous_col, shared, &mut cells)?;
                    }
                }
                if local == "row" && row_depth == Some(depth) {
                    current_row = None;
                    row_depth = None;
                }
                Ok(())
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                if let Some(cell) = current_cell.as_mut() {
                    if cell.formula_depth.is_some() {
                        append_xml_text(part, event, position, &mut cell.formula_raw)?;
                    } else if cell.value_depth.is_some() {
                        append_xml_text(part, event, position, &mut cell.value_text)?;
                    } else if cell.inline_depth.is_some() {
                        cell.inline_rich.append_event(part, event, position)?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        },
    )?;

    if !root_checked {
        return Err(invalid_worksheet(part, "missing <worksheet> root element"));
    }

    let start = meter.as_ref().map_or(0., |m| (m.now)());
    let data = cells.finish();
    if let Some(m) = meter.as_mut() {
        m.profile.compact_ms += (m.now)() - start;
        m.profile.direct_cells += fast_cells;
    }
    Ok(data)
}

fn parse_row_number(
    part: &str,
    element: &BytesStart<'_>,
    position: u64,
    last_row: u32,
) -> OoxmlResult<u32> {
    let value = attribute_local_value(part, element, "r", position)?;
    let row = if let Some(text) = value {
        let trimmed = text.trim();
        let row = trimmed
            .parse::<u32>()
            .map_err(|_| invalid_worksheet(part, format!("invalid row number {trimmed:?}")))?;
        if row == 0 || row > MAX_ROWS {
            return Err(invalid_worksheet(
                part,
                format!("row number {row} is out of bounds (1..={MAX_ROWS})"),
            ));
        }
        row
    } else {
        let row = last_row.checked_add(1).ok_or_else(|| {
            invalid_worksheet(part, "row number overflow while inferring sequential row")
        })?;
        if row > MAX_ROWS {
            return Err(invalid_worksheet(
                part,
                format!("inferred row number {row} is out of bounds (1..={MAX_ROWS})"),
            ));
        }
        row
    };
    if row <= last_row {
        return Err(invalid_worksheet(
            part,
            format!("row {row} is out of order or duplicated (previous row {last_row})"),
        ));
    }
    Ok(row)
}

fn parse_cell_address(
    part: &str,
    reference: Option<&str>,
    row: u32,
    previous_col: u32,
) -> OoxmlResult<(CellAddr, u32)> {
    if let Some(text) = reference {
        let trimmed = text.trim();
        let addr = CellAddr::parse_a1(trimmed).map_err(|error| {
            invalid_worksheet(
                part,
                format!("invalid cell reference {trimmed:?} in row {row}: {error}"),
            )
        })?;
        if addr.row() != row {
            return Err(invalid_worksheet(
                part,
                format!("cell {addr} does not belong to enclosing row {row}"),
            ));
        }
        if addr.col() <= previous_col {
            return Err(invalid_worksheet(
                part,
                format!(
                    "cell {addr} is out of order or duplicated (previous column {previous_col})"
                ),
            ));
        }
        Ok((addr, addr.col()))
    } else {
        let col = previous_col.checked_add(1).ok_or_else(|| {
            invalid_worksheet(
                part,
                "column number overflow while inferring sequential cell",
            )
        })?;
        if col > MAX_COLS {
            return Err(invalid_worksheet(
                part,
                format!("inferred column {col} in row {row} exceeds {MAX_COLS}"),
            ));
        }
        let addr = CellAddr::new(row, col).map_err(|error| {
            invalid_worksheet(
                part,
                format!("invalid inferred cell address at row {row}, column {col}: {error}"),
            )
        })?;
        Ok((addr, col))
    }
}

fn parse_optional_u32(
    part: &str,
    raw: Option<&str>,
    name: &str,
    addr: CellAddr,
) -> OoxmlResult<Option<u32>> {
    raw.map(|value| {
        value
            .trim()
            .parse::<u32>()
            .map_err(|_| invalid_cell(part, addr, format!("invalid {name} attribute {value:?}")))
    })
    .transpose()
}

fn parse_cell_state(
    part: &str,
    addr: CellAddr,
    kind: Option<&str>,
    style: Option<&str>,
    cm: Option<&str>,
    vm: Option<&str>,
) -> OoxmlResult<CellState> {
    let cell_type = match kind.map(str::trim) {
        None | Some("n") => CellType::Number,
        Some("s") => CellType::SharedString,
        Some("str") => CellType::Str,
        Some("inlineStr") => CellType::InlineStr,
        Some("b") => CellType::Bool,
        Some("e") => CellType::Error,
        Some("d") => CellType::Date,
        Some(other) => {
            return Err(invalid_cell(
                part,
                addr,
                format!("unsupported cell type {other:?}"),
            ));
        }
    };
    Ok(CellState {
        addr,
        cell_type,
        indexes: CellIndexes {
            style: parse_optional_u32(part, style, "s", addr)?,
            cm: parse_optional_u32(part, cm, "cm", addr)?,
            vm: parse_optional_u32(part, vm, "vm", addr)?,
        },
        formula_present: false,
        formula_raw: String::new(),
        formula_kind: FormulaKind::Normal,
        formula_range: None,
        formula_depth: None,
        value_present: false,
        value_text: String::new(),
        value_depth: None,
        inline_present: false,
        inline_depth: None,
        inline_rich: RichTextCollector::new(),
    })
}

fn parse_formula_kind(
    part: &str,
    element: &BytesStart<'_>,
    addr: CellAddr,
    position: u64,
) -> OoxmlResult<(FormulaKind, Option<RangeRef>)> {
    let formula_type = attribute_local_value(part, element, "t", position)?;
    let range = attribute_local_value(part, element, "ref", position)?
        .as_deref()
        .and_then(|value| RangeRef::parse_a1(value.trim()).ok());
    let kind = match formula_type.as_deref().map(str::trim) {
        Some("shared") => {
            let index_text = attribute_local_value(part, element, "si", position)?
                .ok_or_else(|| invalid_cell(part, addr, "shared formula is missing si"))?;
            let index = index_text.trim().parse::<u32>().map_err(|_| {
                invalid_cell(
                    part,
                    addr,
                    format!("invalid shared formula index {index_text:?}"),
                )
            })?;
            FormulaKind::shared(index, None, None)
        }
        Some("array") => FormulaKind::array(range),
        Some("dataTable") => {
            let two_dimensional = match attribute_local_value(part, element, "dt2D", position)? {
                None => false,
                Some(value) => parse_xsd_bool(value.trim()).ok_or_else(|| {
                    invalid_cell(part, addr, format!("invalid dt2D value {value:?}"))
                })?,
            };
            let row_input = match attribute_local_value(part, element, "dtr", position)? {
                None => false,
                Some(value) => parse_xsd_bool(value.trim()).ok_or_else(|| {
                    invalid_cell(part, addr, format!("invalid dtr value {value:?}"))
                })?,
            };
            FormulaKind::data_table(range, two_dimensional, row_input)
        }
        Some("dynamic" | "dynamicArray") => FormulaKind::dynamic_array(range),
        // Normal and unknown future formula types retain their raw formula text.
        _ => FormulaKind::Normal,
    };
    Ok((kind, range))
}

enum Scalar<'a> {
    Number(&'a str, Option<u32>),
    Text(&'a str, Option<u32>),
    StyledBlank(u32),
    Value(CellValue, Option<u32>),
    Formula(Cow<'a, str>, Option<Cached<'a>>, Option<u32>),
    SharedMember(u32, Option<Cached<'a>>, Option<u32>),
}

enum Cached<'a> {
    Number(&'a str),
    Value(CellValue),
}

#[cfg(test)]
mod tests;
