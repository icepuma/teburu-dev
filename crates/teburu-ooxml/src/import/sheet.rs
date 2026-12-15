//! Streaming worksheet parser (`xl/worksheets/*.xml`):
//! `<sheetData>`, rows/cells, all cell value types, cached values, inline
//! strings, and formula forms (normal, shared, array, data table, dynamic).

use std::collections::BTreeMap;
use std::sync::Arc;

use quick_xml::events::{BytesStart, Event};
use teburu_core::date::{CivilDate, CivilTime};
use teburu_core::{
    Cell, CellAddr, CellValue, DateSystem, ExcelError, Formula, FormulaKind, Limits, MAX_COLS,
    MAX_ROWS, RangeRef, SheetData,
};

use crate::error::{OoxmlError, OoxmlResult};
use crate::import::parse_xsd_bool;
use crate::import::rich_text::RichTextCollector;
use crate::import::shared_strings::SharedStrings;
use crate::xml::{append_xml_text, attribute_local_value, read_xml_events};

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

#[derive(Debug)]
enum ParsedPayload {
    Value(CellValue),
    Formula {
        raw_text: String,
        kind: FormulaKind,
        cached: Option<CellValue>,
    },
}

#[derive(Debug)]
struct ParsedCell {
    addr: CellAddr,
    payload: ParsedPayload,
    guide: Option<Arc<str>>,
    style_index: Option<u32>,
    metadata_cm: Option<u32>,
    metadata_vm: Option<u32>,
}

struct CellState {
    addr: CellAddr,
    cell_type: CellType,
    style_index: Option<u32>,
    metadata_cm: Option<u32>,
    metadata_vm: Option<u32>,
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
    xml: &[u8],
    shared: &SharedStrings,
    date_system: DateSystem,
    limits: &Limits,
    remaining_cells: u64,
) -> OoxmlResult<SheetData> {
    let mut data = SheetData::new();
    let mut root_checked = false;
    let mut sheet_data_depth: Option<u32> = None;
    let mut current_row: Option<u32> = None;
    let mut row_depth: Option<u32> = None;
    let mut last_row: u32 = 0;
    let mut previous_col: u32 = 0;
    let mut current_cell: Option<CellState> = None;
    let mut cell_depth: Option<u32> = None;
    let mut parsed_cells: Vec<ParsedCell> = Vec::new();
    let mut shared_groups: BTreeMap<u32, SharedGroup> = BTreeMap::new();

    read_xml_events(part, xml, limits, |event, depth, position| match event {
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
                    data.set_row_hidden(index, hidden);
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
                let (addr, col) = parse_cell_address(part, element, position, row, previous_col)?;
                previous_col = col;
                let cell = parse_cell_state(part, element, addr, position)?;
                if is_empty {
                    finish_cell(
                        cell,
                        part,
                        shared,
                        date_system,
                        limits.max_cells,
                        remaining_cells,
                        &mut shared_groups,
                        &mut parsed_cells,
                    )?;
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
                        let (kind, range) = parse_formula_kind(part, element, cell.addr, position)?;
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
                            return Err(invalid_cell(part, cell.addr, "duplicate <is> element"));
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
                    finish_cell(
                        cell,
                        part,
                        shared,
                        date_system,
                        limits.max_cells,
                        remaining_cells,
                        &mut shared_groups,
                        &mut parsed_cells,
                    )?;
                }
                cell_depth = None;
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
    })?;

    if !root_checked {
        return Err(invalid_worksheet(part, "missing <worksheet> root element"));
    }

    for mut parsed in parsed_cells {
        if let ParsedPayload::Formula {
            kind: FormulaKind::Shared { index, .. },
            ..
        } = parsed.payload
        {
            let group = shared_groups.get(&index).copied().unwrap_or_default();
            if let ParsedPayload::Formula { kind, .. } = &mut parsed.payload {
                *kind = FormulaKind::shared(index, group.master, group.range);
            }
        }
        let cell = match parsed.payload {
            ParsedPayload::Value(value) => Cell::from_value(value),
            ParsedPayload::Formula {
                raw_text,
                kind,
                cached,
            } => Cell::from_formula(Formula::new(raw_text, kind).with_cached(cached)),
        };
        let mut cell = cell;
        if let Some(style) = parsed.style_index {
            cell = cell.with_style_index(style);
        }
        if let Some(cm) = parsed.metadata_cm {
            cell = cell.with_metadata_cm(cm);
        }
        if let Some(vm) = parsed.metadata_vm {
            cell = cell.with_metadata_vm(vm);
        }
        if cell.is_blank_storage() {
            continue;
        }
        if data.len() as u64 >= remaining_cells {
            return Err(OoxmlError::CellLimitExceeded {
                limit: limits.max_cells,
            });
        }
        let _ = data.insert(parsed.addr, cell);
        if let Some(guide) = parsed.guide
            && !data.set_phonetic(parsed.addr, guide)
        {
            return Err(invalid_cell(
                part,
                parsed.addr,
                "Phonetic guide without a text value",
            ));
        }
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
    element: &BytesStart<'_>,
    position: u64,
    row: u32,
    previous_col: u32,
) -> OoxmlResult<(CellAddr, u32)> {
    if let Some(text) = attribute_local_value(part, element, "r", position)? {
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
    element: &BytesStart<'_>,
    name: &str,
    position: u64,
    addr: CellAddr,
) -> OoxmlResult<Option<u32>> {
    attribute_local_value(part, element, name, position)?
        .map(|value| {
            value.trim().parse::<u32>().map_err(|_| {
                invalid_cell(part, addr, format!("invalid {name} attribute {value:?}"))
            })
        })
        .transpose()
}

fn parse_cell_state(
    part: &str,
    element: &BytesStart<'_>,
    addr: CellAddr,
    position: u64,
) -> OoxmlResult<CellState> {
    let cell_type = match attribute_local_value(part, element, "t", position)?
        .as_deref()
        .map(str::trim)
    {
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
        style_index: parse_optional_u32(part, element, "s", position, addr)?,
        metadata_cm: parse_optional_u32(part, element, "cm", position, addr)?,
        metadata_vm: parse_optional_u32(part, element, "vm", position, addr)?,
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

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn finish_cell(
    state: CellState,
    part: &str,
    shared: &SharedStrings,
    date_system: DateSystem,
    max_cells: u64,
    remaining_cells: u64,
    shared_groups: &mut BTreeMap<u32, SharedGroup>,
    cells: &mut Vec<ParsedCell>,
) -> OoxmlResult<()> {
    let CellState {
        addr,
        cell_type,
        style_index,
        metadata_cm,
        metadata_vm,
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

    if formula_present {
        if let FormulaKind::Shared { index, .. } = formula_kind {
            record_shared_group(shared_groups, addr, &formula_raw, formula_range, index);
        }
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
        if cells.len() as u64 >= remaining_cells {
            return Err(OoxmlError::CellLimitExceeded { limit: max_cells });
        }
        cells.push(ParsedCell {
            addr,
            guide: None,
            payload: ParsedPayload::Formula {
                raw_text: formula_raw,
                kind: formula_kind,
                cached,
            },
            style_index,
            metadata_cm,
            metadata_vm,
        });
        return Ok(());
    }

    let mut guide = inline_rich.take_phonetic();
    let payload = if inline_present || (cell_type == CellType::InlineStr && value_present) {
        let text = if inline_present {
            inline_rich.take_text()
        } else {
            value_text
        };
        ParsedPayload::Value(CellValue::text(text))
    } else if value_present {
        match decode_value(
            cell_type,
            &value_text,
            addr,
            part,
            shared,
            date_system,
            &mut guide,
        )? {
            Some(value) => ParsedPayload::Value(value),
            None => ParsedPayload::Value(CellValue::Empty),
        }
    } else {
        ParsedPayload::Value(CellValue::Empty)
    };

    if matches!(&payload, ParsedPayload::Value(CellValue::Empty))
        && style_index.is_none()
        && metadata_cm.is_none()
        && metadata_vm.is_none()
    {
        return Ok(());
    }
    if cells.len() as u64 >= remaining_cells {
        return Err(OoxmlError::CellLimitExceeded { limit: max_cells });
    }
    cells.push(ParsedCell {
        addr,
        payload,
        guide,
        style_index,
        metadata_cm,
        metadata_vm,
    });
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
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let number = trimmed.parse::<f64>().map_err(|_| {
                invalid_cell(part, addr, format!("invalid numeric value {trimmed:?}"))
            })?;
            let value = CellValue::number(number).map_err(|_| {
                invalid_cell(part, addr, format!("non-finite numeric value {trimmed:?}"))
            })?;
            Ok(Some(value))
        }
        CellType::SharedString => {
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
