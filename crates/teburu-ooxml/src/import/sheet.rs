//! Streaming worksheet parser (`xl/worksheets/*.xml`):
//! `<sheetData>`, rows/cells, all cell value types, cached values, inline
//! strings, and formula forms (normal, shared, array, data table, dynamic).

use std::collections::BTreeMap;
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

struct WorksheetCells {
    data: SheetDataBuilder,
    remaining_cells: u64,
    max_cells: u64,
    scratch: String,
    groups: BTreeMap<u32, SharedGroup>,
    pending: Vec<PendingSharedFormula>,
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

impl WorksheetCells {
    fn check_budget(&self) -> OoxmlResult<()> {
        if self.data.len() as u64 + self.pending.len() as u64 >= self.remaining_cells {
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
pub(crate) fn parse_worksheet(
    part: &str,
    xml: &mut dyn std::io::Read,
    shared: &SharedStrings,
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

fn record_shared_group(
    groups: &mut BTreeMap<u32, SharedGroup>,
    addr: CellAddr,
    raw_text: &str,
    range: Option<RangeRef>,
    index: u32,
) {
    let group = groups.entry(index).or_default();
    if group.range.is_none()
        && let Some(range) = range
    {
        group.range = Some(range);
    }
    if group.master.is_none() && (!raw_text.is_empty() || range.is_some()) {
        group.master = Some(addr);
    }
}

fn parse_number(part: &str, addr: CellAddr, trimmed: &str) -> OoxmlResult<f64> {
    if !trimmed.is_empty()
        && trimmed.len() <= 9
        && trimmed.as_bytes().iter().all(u8::is_ascii_digit)
    {
        return Ok(f64::from(
            trimmed
                .bytes()
                .fold(0u32, |n, d| n * 10 + u32::from(d - b'0')),
        ));
    }
    let number = trimmed
        .parse::<f64>()
        .map_err(|_| invalid_cell(part, addr, format!("invalid numeric value {trimmed:?}")))?;

    if !number.is_finite() {
        return Err(invalid_cell(
            part,
            addr,
            format!("non-finite numeric value {trimmed:?}"),
        ));
    }
    Ok(number)
}

fn shared_index(part: &str, addr: CellAddr, text: &str) -> OoxmlResult<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(invalid_cell(
            part,
            addr,
            "shared-string cell has an empty index",
        ));
    }
    let index = trimmed.parse::<u64>().map_err(|_| {
        invalid_cell(
            part,
            addr,
            format!("invalid shared-string index {trimmed:?}"),
        )
    })?;

    Ok(index)
}

#[derive(Clone, Copy)]
enum Scalar<'a> {
    Number(&'a str, Option<u32>),
    Text(&'a str),
    Formula(&'a str, Option<&'a str>, Option<u32>),
}

fn consume_cells(
    rest: &mut &[u8],
    part: &str,
    row: u32,
    previous: &mut u32,
    shared: &SharedStrings,
    cells: &mut WorksheetCells,
) -> OoxmlResult<u64> {
    let mut count = 0;
    while let Some((reference, scalar, tail)) = simple_cell(rest) {
        let (addr, col) = parse_cell_address(part, Some(reference), row, *previous)?;
        store_scalar(part, addr, scalar, shared, cells)?;
        *previous = col;
        *rest = tail;
        count += 1;
    }
    Ok(count)
}

// Consume only balanced, unprefixed cells. Fall back to the event parser on
// encoded text, unknown attributes, split reads and non-numeric cached results.
fn simple_cell(input: &[u8]) -> Option<(&str, Scalar<'_>, &[u8])> {
    let input = input.strip_prefix(b"<c r=\"")?;
    let end = input.iter().take(11).position(|&b| b == b'"')?;
    let reference = std::str::from_utf8(&input[..end]).ok()?;
    if !reference.as_bytes().iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let input = &input[end + 1..];
    let (input, style) = if let Some(raw) = input.strip_prefix(b" s=\"") {
        let end = raw.iter().take(11).position(|&b| b == b'"')?;
        if !raw[..end].iter().all(u8::is_ascii_digit) {
            return None;
        }
        (
            &raw[end + 1..],
            Some(std::str::from_utf8(&raw[..end]).ok()?.parse().ok()?),
        )
    } else {
        (input, None)
    };
    if let Some(body) = input
        .strip_prefix(b"><f>")
        .or_else(|| input.strip_prefix(b" t=\"n\"><f>"))
    {
        let n = body.iter().position(|&b| b == b'<')?;
        let expr = std::str::from_utf8(&body[..n]).ok()?;
        if !expr.bytes().all(|b| (32..=126).contains(&b) && b != b'&') || expr.contains("]]>") {
            return None;
        }
        let tail = body[n..].strip_prefix(b"</f>")?;
        let (cached, tail) = if let Some(v) = tail.strip_prefix(b"<v>") {
            let n = v.iter().take(64).position(|&b| b == b'<')?;
            if !v[..n]
                .iter()
                .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E'))
            {
                return None;
            }
            let text = std::str::from_utf8(&v[..n]).ok()?;
            (
                (!text.is_empty()).then_some(text),
                v[n..].strip_prefix(b"</v>")?,
            )
        } else {
            (None, tail)
        };
        return Some((
            reference,
            Scalar::Formula(expr, cached, style),
            tail.strip_prefix(b"</c>")?,
        ));
    }
    let (raw, shared) = if let Some(raw) = input.strip_prefix(b" t=\"s\"><v>") {
        if style.is_some() {
            return None;
        }
        (raw, true)
    } else {
        (
            input
                .strip_prefix(b"><v>")
                .or_else(|| input.strip_prefix(b" t=\"n\"><v>"))?,
            false,
        )
    };
    let end = raw.iter().take(64).position(|&b| b == b'<')?;
    let tail = raw[end..].strip_prefix(b"</v></c>")?;
    if end == 0
        || !raw[..end]
            .iter()
            .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E'))
    {
        return None;
    }
    let text = std::str::from_utf8(&raw[..end]).ok()?;
    Some((
        reference,
        if shared {
            Scalar::Text(text)
        } else {
            Scalar::Number(text, style)
        },
        tail,
    ))
}

fn store_scalar(
    part: &str,
    addr: CellAddr,
    scalar: Scalar<'_>,
    shared: &SharedStrings,
    cells: &mut WorksheetCells,
) -> OoxmlResult<()> {
    let ok = match scalar {
        Scalar::Formula(expr, cached, style) => {
            let value = cached
                .map(|s| parse_number(part, addr, s).map(CellValue::Number))
                .transpose()?;
            cells.check_budget()?;
            let cell =
                Cell::from_formula(Formula::new(expr, FormulaKind::Normal).with_cached(value));
            let cell = if let Some(id) = style {
                cell.with_style_index(id)
            } else {
                cell
            };
            cells.data.push(addr, cell, None)
        }
        Scalar::Number(text, style) => {
            let value = parse_number(part, addr, text)?;
            cells.check_budget()?;
            cells.data.push_number(addr, value, style)
        }
        Scalar::Text(text) => {
            let index = shared_index(part, addr, text)?;
            let id = u32::try_from(index)
                .ok()
                .filter(|&id| (id as usize) < shared.len())
                .ok_or_else(|| OoxmlError::SharedStringOutOfRange {
                    part: part.to_owned(),
                    index,
                    count: shared.len(),
                })?;
            cells.check_budget()?;
            cells
                .data
                .push_shared(addr, id, shared.guides.get(&index).cloned())
        }
    };
    if ok {
        Ok(())
    } else {
        Err(invalid_cell(part, addr, "out of order cell"))
    }
}

fn finish_cell(
    state: CellState,
    part: &str,
    shared: &SharedStrings,
    date_system: DateSystem,
    cells: &mut WorksheetCells,
) -> OoxmlResult<()> {
    let CellState {
        addr,
        cell_type,
        indexes,
        formula_present,
        formula_raw,
        formula_kind,
        formula_range,
        formula_depth: _,
        value_present,
        value_text,
        value_depth: _,
        inline_present,
        inline_depth: _,
        mut inline_rich,
    } = state;

    if !formula_present
        && !inline_present
        && value_present
        && indexes.cm.is_none()
        && indexes.vm.is_none()
    {
        let scalar = match cell_type {
            CellType::Number if !value_text.trim().is_empty() => {
                Some(Scalar::Number(value_text.trim(), indexes.style))
            }
            CellType::SharedString if indexes.style.is_none() => Some(Scalar::Text(&value_text)),
            _ => None,
        };
        if let Some(scalar) = scalar {
            store_scalar(part, addr, scalar, shared, cells)?;
            cells.scratch = value_text;
            return Ok(());
        }
    }

    let mut guide = None;
    let cell = if formula_present {
        let cached = if value_present {
            decode_value(
                cell_type,
                &value_text,
                addr,
                part,
                shared,
                date_system,
                &mut None,
            )?
        } else {
            None
        };
        if let FormulaKind::Shared { index, .. } = formula_kind {
            cells.check_budget()?;
            record_shared_group(&mut cells.groups, addr, &formula_raw, formula_range, index);
            cells.pending.push(PendingSharedFormula {
                addr,
                index,
                raw_text: formula_raw,
                cached,
                indexes,
            });
            return Ok(());
        }
        Cell::from_formula(Formula::new(formula_raw, formula_kind).with_cached(cached))
    } else {
        guide = inline_rich.take_phonetic();
        let value = if inline_present || (cell_type == CellType::InlineStr && value_present) {
            let text = if inline_present {
                inline_rich.take_text()
            } else {
                value_text
            };
            CellValue::text(text)
        } else if value_present {
            decode_value(
                cell_type,
                &value_text,
                addr,
                part,
                shared,
                date_system,
                &mut guide,
            )?
            .unwrap_or_default()
        } else {
            CellValue::Empty
        };
        Cell::from_value(value)
    };
    let cell = indexes.apply(cell);
    if cell.is_blank_storage() {
        return Ok(());
    }
    cells.check_budget()?;
    if !cells.data.push(addr, cell, guide) {
        return Err(invalid_cell(
            part,
            addr,
            "invalid cell order or phonetic guide",
        ));
    }
    Ok(())
}

fn decode_value(
    cell_type: CellType,
    text: &str,
    addr: CellAddr,
    part: &str,
    shared: &SharedStrings,
    date_system: DateSystem,
    guide: &mut Option<Arc<str>>,
) -> OoxmlResult<Option<CellValue>> {
    match cell_type {
        CellType::Number => {
            if text.trim().is_empty() {
                return Ok(None);
            }
            Ok(Some(CellValue::Number(parse_number(
                part,
                addr,
                text.trim(),
            )?)))
        }
        CellType::SharedString => {
            let index = shared_index(part, addr, text)?;
            *guide = shared.guides.get(&index).cloned();
            match shared.get(index) {
                Some(value) => Ok(Some(CellValue::text(value))),
                None => Err(OoxmlError::SharedStringOutOfRange {
                    part: part.to_owned(),
                    index,
                    count: shared.len(),
                }),
            }
        }
        CellType::Str | CellType::InlineStr => Ok(Some(CellValue::text(text))),
        CellType::Bool => {
            let trimmed = text.trim();
            let value = parse_xsd_bool(trimmed).ok_or_else(|| {
                invalid_cell(
                    part,
                    addr,
                    format!("invalid boolean cell value {trimmed:?}"),
                )
            })?;
            Ok(Some(CellValue::boolean(value)))
        }
        CellType::Error => {
            let trimmed = text.trim();
            let error = ExcelError::parse(trimmed).map_err(|_| {
                invalid_cell(
                    part,
                    addr,
                    format!("unknown Excel error literal {trimmed:?}"),
                )
            })?;
            Ok(Some(CellValue::error(error)))
        }
        CellType::Date => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Err(invalid_cell(part, addr, "empty ISO date cell value"));
            }
            let serial = parse_iso_date_serial(trimmed, date_system).map_err(|detail| {
                invalid_cell(part, addr, format!("invalid ISO date: {detail}"))
            })?;
            let value = CellValue::number(serial).map_err(|_| {
                invalid_cell(
                    part,
                    addr,
                    format!("non-finite date serial for {trimmed:?}"),
                )
            })?;
            Ok(Some(value))
        }
    }
}

fn parse_iso_date_serial(input: &str, system: DateSystem) -> Result<f64, String> {
    let (date_part, time_part) = match input.find(['T', 't']) {
        Some(index) => (&input[..index], Some(&input[index + 1..])),
        None => (input, None),
    };
    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() != 3 {
        return Err(format!("expected YYYY-MM-DD date, found {date_part:?}"));
    }
    let year_text = date_parts[0];
    let month_text = date_parts[1];
    let day_text = date_parts[2];
    if year_text.len() != 4
        || month_text.len() != 2
        || day_text.len() != 2
        || !year_text.bytes().all(|b| b.is_ascii_digit())
        || !month_text.bytes().all(|b| b.is_ascii_digit())
        || !day_text.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("invalid date components in {date_part:?}"));
    }
    let year = year_text
        .parse::<i32>()
        .map_err(|_| format!("invalid year {year_text:?}"))?;
    let month = month_text
        .parse::<u8>()
        .map_err(|_| format!("invalid month {month_text:?}"))?;
    let day = day_text
        .parse::<u8>()
        .map_err(|_| format!("invalid day {day_text:?}"))?;
    let date = CivilDate::new(year, month, day).map_err(|error| error.to_string())?;

    let serial = if let Some(time_with_zone) = time_part {
        let time_text = strip_timezone(time_with_zone)?;
        let (clock_text, fraction_text) = match time_text.split_once('.') {
            Some((clock, fraction)) => (clock, Some(fraction)),
            None => (time_text, None),
        };
        let clock_parts: Vec<&str> = clock_text.split(':').collect();
        if clock_parts.len() != 2 && clock_parts.len() != 3 {
            return Err(format!("invalid time {time_text:?}"));
        }
        let hour = parse_two_digits(clock_parts[0], "hour")?;
        let minute = parse_two_digits(clock_parts[1], "minute")?;
        let second = if clock_parts.len() == 3 {
            parse_two_digits(clock_parts[2], "second")?
        } else {
            0
        };
        let nanos = match fraction_text {
            Some(fraction) => parse_fraction_nanos(fraction)?,
            None => 0,
        };
        let time =
            CivilTime::new(hour, minute, second, nanos).map_err(|error| error.to_string())?;
        system
            .date_time_to_serial(date, time)
            .map_err(|error| error.to_string())?
    } else {
        system
            .date_to_serial(date)
            .map_err(|error| error.to_string())?
    };
    if serial.is_finite() {
        Ok(serial)
    } else {
        Err("non-finite date serial".to_owned())
    }
}

fn parse_two_digits(text: &str, field: &str) -> Result<u8, String> {
    if text.len() != 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid {field} {text:?}"));
    }
    text.parse::<u8>()
        .map_err(|_| format!("invalid {field} {text:?}"))
}

fn parse_fraction_nanos(text: &str) -> Result<u32, String> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid fractional seconds {text:?}"));
    }
    let mut nanos_text = String::with_capacity(9);
    for byte in text.bytes().take(9) {
        nanos_text.push(char::from(byte));
    }
    while nanos_text.len() < 9 {
        nanos_text.push('0');
    }
    nanos_text
        .parse::<u32>()
        .map_err(|_| format!("invalid fractional seconds {text:?}"))
}

fn strip_timezone(time: &str) -> Result<&str, String> {
    if let Some(stripped) = time.strip_suffix('Z').or_else(|| time.strip_suffix('z')) {
        return Ok(stripped);
    }
    if let Some(index) = time.find(['+', '-']) {
        let base = &time[..index];
        let offset = &time[index + 1..];
        if offset.len() != 5
            || offset.as_bytes().get(2) != Some(&b':')
            || !offset[..2].bytes().all(|b| b.is_ascii_digit())
            || !offset[3..].bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!("invalid timezone offset in {time:?}"));
        }
        let hours = offset[..2]
            .parse::<u8>()
            .map_err(|_| format!("invalid timezone offset in {time:?}"))?;
        let minutes = offset[3..]
            .parse::<u8>()
            .map_err(|_| format!("invalid timezone offset in {time:?}"))?;
        if hours > 23 || minutes > 59 {
            return Err(format!("invalid timezone offset in {time:?}"));
        }
        return Ok(base);
    }
    Ok(time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    struct OneByte<'a>(&'a [u8]);
    impl Read for OneByte<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(1);
            self.0.read(&mut buf[..n])
        }
    }

    fn compare(xml: &str, depth: u32, budget: u64) -> OoxmlResult<SheetData> {
        let shared = SharedStrings {
            entries: teburu_core::sheet::SharedText::new(vec!["shared".into()]),
            guides: BTreeMap::from([(0, Arc::from("reading"))]),
        };
        let limits = Limits::default().with_max_xml_depth(depth);
        let parse = |input: &mut dyn Read| {
            parse_worksheet(
                "sheet",
                input,
                &shared,
                DateSystem::default(),
                &limits,
                budget,
                None,
            )
        };
        let result = parse(&mut xml.as_bytes());
        assert_eq!(result, parse(&mut OneByte(xml.as_bytes())));
        result
    }

    #[test]
    fn buffered_cells_match_single_byte_events_across_bands() {
        let mut xml = String::from("<worksheet><sheetData>");
        for r in 1..=540 {
            use std::fmt::Write;
            write!(xml,r#"<row r="{r}"><c r="A{r}" s="0"><v>-1.2E+3</v></c><c r="B{r}" t="s"><v>0</v></c><c r="C{r}"><v>&#52;</v></c><c><f>A1</f><v>42</v></c></row>"#).unwrap();
        }
        xml.push_str("</sheetData></worksheet>");
        let data = compare(&xml, 5, 2160).unwrap();
        assert_eq!(data.len(), 2160);
        assert_eq!(
            data.phonetic(CellAddr::parse_a1("B257").unwrap()),
            Some("reading")
        );
        assert_eq!(
            data.get(CellAddr::parse_a1("A512").unwrap())
                .unwrap()
                .style_index(),
            Some(0)
        );
        assert!(matches!(
            compare(&xml, 4, 2160),
            Err(OoxmlError::XmlDepthExceeded { .. })
        ));
        assert!(matches!(
            compare(&xml, 5, 2159),
            Err(OoxmlError::CellLimitExceeded { .. })
        ));
    }

    #[test]
    fn direct_formula_cells_preserve_cached_values_styles_and_limits() {
        let xml = r#"<worksheet><sheetData><row r="1"><c r="A1"><f>1+1</f><v>2</v></c><c r="B1"><f>A1&amp;A1</f></c><c r="C1" s="3"><f>SUM(A1:A1)</f><v>1.5e2</v></c></row></sheetData></worksheet>"#;
        let data = compare(xml, 5, 3).unwrap();
        assert_eq!(data.len(), 3);
        assert_eq!(
            data.get(CellAddr::parse_a1("C1").unwrap())
                .unwrap()
                .style_index(),
            Some(3)
        );
        assert!(matches!(
            compare(xml, 4, 3),
            Err(OoxmlError::XmlDepthExceeded { .. })
        ));
        assert!(matches!(
            compare(xml, 5, 2),
            Err(OoxmlError::CellLimitExceeded { .. })
        ));
    }

    #[test]
    fn direct_cells_do_not_bypass_xml_or_semantic_checks() {
        for cell in [
            r#"<c r="A1"><v>1e9999</v></c>"#,
            r#"<c r="A1"><v>2</v></c><c r="A1"><v>3</v></c>"#,
            r#"<c r="B2"><v>2</v></c>"#,
            r#"<c r="B1" t="s"><v>1</v></c>"#,
            r#"<c r="B1" x:r="A1"><v>1</v></c>"#,
            r#"<c r="B1"><v>1</v></c><c r="C1"><v>1</w></c>"#,
            r#"<c r="B1"><v>1</v></c><c r="C1"><v>&bad;</v></c>"#,
        ] {
            let xml = format!("<worksheet><sheetData><row>{cell}</row></sheetData></worksheet>");
            assert!(compare(&xml, 5, 2).is_err());
        }
    }
}
