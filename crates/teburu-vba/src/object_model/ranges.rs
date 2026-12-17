//! Bounded range selection and cell protection.

use super::{
    CallArg, CellAddr, CellSnapshot, CellValue, HostError, HostObject, MAX_BRIDGE_RANGE_CELLS,
    ObjectError, ObjectModelState, ObjectRef, RangeAxis, RangeObject, RangeRef, Value, bind_args,
    cell_from_row_col, cell_to_display_text, host_error_vba, single_cell_argument, value_to_i64,
    value_to_string, value_truthy, vba_error,
};

/// Cell flags used by worksheet protection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtectionFlag {
    /// Disallow changes on a protected worksheet.
    Locked = 1,
    /// Hide the formula in the protected worksheet UI.
    FormulaHidden = 2,
}

pub(super) fn check_size(cells: u64) -> Result<(), HostError> {
    if cells > MAX_BRIDGE_RANGE_CELLS {
        return Err(HostError::RangeTooLarge {
            cells,
            limit: MAX_BRIDGE_RANGE_CELLS,
        });
    }
    Ok(())
}

pub(super) fn check_areas(range: &RangeObject) -> Result<(), ObjectError> {
    check_size(range.areas.iter().map(|area| area.cell_count()).sum()).map_err(host_error_vba)
}

pub(super) fn coordinates(area: RangeRef) -> impl Iterator<Item = (u32, u32)> {
    let start = area.top_left();
    let end = area.bottom_right();
    (start.row()..=end.row())
        .flat_map(move |row| (start.col()..=end.col()).map(move |col| (row, col)))
}

pub(super) fn protection(
    state: &mut ObjectModelState,
    range: &RangeObject,
    name: &str,
    value: Option<&Value>,
) -> Result<Value, ObjectError> {
    check_areas(range)?;
    let flag = if name == "locked" {
        ProtectionFlag::Locked
    } else {
        ProtectionFlag::FormulaHidden
    };
    let mut result = None;
    let setting = value.map(value_truthy).transpose()?;
    for &area in &range.areas {
        if let Some(value) = setting {
            state
                .host
                .set_protection_flag(&range.sheet, area, flag, value)
                .map_err(host_error_vba)?;
        } else {
            let next = state
                .host
                .protection_flag(&range.sheet, area, flag)
                .map_err(host_error_vba)?;
            if next.is_none() || result.is_some() && result != next {
                return Ok(Value::Null);
            }
            result = next;
        }
    }
    Ok(result.map_or(Value::Empty, Value::Bool))
}

pub(super) fn special_cells(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args("SpecialCells", &["Type", "Value"], 1, args)?;
    let kind = value_to_i64(
        bound[0]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Type is required"))?,
    )?;
    let mask = bound[1]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .unwrap_or(23);
    if !matches!(kind, 2 | 4 | -4123 | -4144 | 11 | 12 | -4175..=-4172) {
        return Err(ObjectError::unsupported_code(
            "vba.object.special_cells_unsupported",
            "Range.SpecialCells",
            "Unsupported SpecialCells type",
        ));
    }
    if matches!(kind, 2 | -4123) && (mask <= 0 || mask & !23 != 0) {
        return Err(vba_error(5, "Invalid SpecialCells value mask"));
    }
    let sheet = &range.sheet;
    if kind == 11 {
        let last = state
            .host
            .used_bounds(sheet)
            .map_err(host_error_vba)?
            .map_or(
                CellAddr::new(1, 1).map_err(|_| vba_error(5, "Invalid origin"))?,
                |(_, end)| end,
            );
        return Ok(Value::Object(Some(state.alloc_range(
            sheet,
            RangeRef::single(teburu_core::CellRef::new(last)),
        ))));
    }
    check_areas(range)?;
    let rules = if (-4175..=-4172).contains(&kind) {
        let rules = state
            .host
            .rule_ranges(sheet, kind <= -4174, matches!(kind, -4175 | -4173))
            .map_err(host_error_vba)?;
        let cells: u64 = range.areas.iter().map(|area| area.cell_count()).sum();
        check_size(cells.saturating_mul(rules.len() as u64)).map_err(host_error_vba)?;
        Some(rules)
    } else {
        None
    };
    let mut areas = Vec::new();
    let mut run: Option<RangeRef> = None;
    for &area in &range.areas {
        for (row, col) in coordinates(area) {
            let addr = CellAddr::new(row, col).map_err(|_| vba_error(5, "Invalid address"))?;
            let matched = if let Some(rules) = &rules {
                rules.iter().any(|area| area.contains(addr))
            } else if kind == 12 {
                state
                    .host
                    .cell_visible(sheet, addr)
                    .map_err(host_error_vba)?
            } else if kind == -4144 {
                state
                    .host
                    .comment(sheet, addr)
                    .map_err(host_error_vba)?
                    .is_some()
            } else {
                let cell = state.host.cell(sheet, addr).map_err(host_error_vba)?;
                let formula = cell.as_ref().is_some_and(|c| c.formula.is_some());
                let category = match cell.as_ref().map(|c| &c.value) {
                    Some(CellValue::Number(_)) => 1,
                    Some(CellValue::Text(_)) => 2,
                    Some(CellValue::Bool(_)) => 4,
                    Some(CellValue::Error(_)) => 16,
                    _ => 0,
                };
                match kind {
                    4 => !formula && category == 0,
                    2 => !formula && category & mask != 0,
                    _ => formula && (bound[1].is_none() || category & mask != 0),
                }
            };
            if !matched {
                continue;
            }
            if let Some(prev) = run
                && prev.bottom_right().row() == row
                && prev.bottom_right().col() + 1 == col
            {
                run = Some(rectangle(prev.top_left(), addr)?);
            } else {
                if let Some(prev) = run {
                    append_run(&mut areas, prev)?;
                }
                run = Some(RangeRef::single(teburu_core::CellRef::new(addr)));
            }
        }
        if let Some(prev) = run.take() {
            append_run(&mut areas, prev)?;
        }
    }
    if areas.is_empty() {
        return Err(vba_error(1004, "No cells were found"));
    }
    let id = state.alloc(HostObject::Range(RangeObject {
        sheet: sheet.clone(),
        areas,
        axis: RangeAxis::None,
    }));
    Ok(Value::Object(Some(ObjectRef::HostObject(id))))
}

fn rectangle(start: CellAddr, end: CellAddr) -> Result<RangeRef, ObjectError> {
    RangeRef::from_addrs(start, end).map_err(|_| vba_error(5, "Invalid area"))
}

// Keep a solid block as one area without storing every matching cell.
fn append_run(areas: &mut Vec<RangeRef>, run: RangeRef) -> Result<(), ObjectError> {
    if let Some(last) = areas.last_mut()
        && last.bottom_right().row() + 1 == run.top_left().row()
        && last.top_left().col() == run.top_left().col()
        && last.bottom_right().col() == run.bottom_right().col()
    {
        *last = rectangle(last.top_left(), run.bottom_right())?;
    } else {
        areas.push(run);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SearchOptions {
    look_in: i64,
    match_byte: bool,
    partial: bool,
    columns: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            look_in: -4123,
            match_byte: false,
            partial: true,
            columns: false,
        }
    }
}

fn second(value: &Option<Value>, default: bool) -> Result<bool, ObjectError> {
    match value.as_ref().map(value_to_i64).transpose()? {
        None => Ok(default),
        Some(1) => Ok(false),
        Some(2) => Ok(true),
        _ => Err(vba_error(5, "Invalid search option")),
    }
}

fn flag(value: &Option<Value>) -> Result<bool, ObjectError> {
    Ok(value
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(false))
}

fn unsupported(feature: &str) -> ObjectError {
    ObjectError::unsupported_code(
        "vba.object.search_unsupported",
        feature,
        "Unsupported search option or multiple areas",
    )
}

pub(super) fn find_cell(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args(
        "Find",
        &[
            "What",
            "After",
            "LookIn",
            "LookAt",
            "SearchOrder",
            "SearchDirection",
            "MatchCase",
            "MatchByte",
            "SearchFormat",
        ],
        1,
        args,
    )?;
    let look_in = bound[2]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .unwrap_or(state.search.look_in);
    let search = flag(&bound[8])?;
    let match_byte = bound[7]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(state.search.match_byte);
    if range.areas.len() != 1
        || !matches!(look_in, -4123 | -4163 | -4144)
        || (search && state.formats[0].empty())
    {
        return Err(unsupported("Range.Find"));
    }
    check_areas(range)?;
    let area = range.primary();
    let count = area.cell_count();
    let partial = second(&bound[3], state.search.partial)?;
    let columns = second(&bound[4], state.search.columns)?;
    let reverse = second(&bound[5], false)?;
    let what = value_to_string(
        bound[0]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Find requires What"))?,
    )?;
    let what = fold(what, match_byte);
    let pattern = if partial { format!("*{what}*") } else { what };
    let matcher = teburu_calc::criteria::WildcardPattern::new(&pattern, flag(&bound[6])?);
    let first = area.top_left();
    let after = if let Some(value) = &bound[1] {
        let (sheet, addr) = single_cell_argument(state, value)?;
        if !sheet.eq_ignore_ascii_case(&range.sheet) || !area.contains(addr) {
            return Err(vba_error(5, "After must be inside the search range"));
        }
        addr
    } else {
        first
    };
    state.search = SearchOptions {
        look_in,
        match_byte,
        partial,
        columns,
    };
    let axes = |r, c| if columns { (c, r) } else { (r, c) };
    let (_, stride) = axes(area.row_count(), area.col_count());
    let (major, minor) = axes(after.row() - first.row(), after.col() - first.col());
    let start = major * stride + minor;
    let len = count as u32;
    for step in 1..=len {
        let index = if reverse {
            (start + len - step) % len
        } else {
            (start + step) % len
        };
        let (dr, dc) = axes(index / stride, index % stride);
        let addr = CellAddr::new(first.row() + dr, first.col() + dc)
            .map_err(|_| vba_error(5, "Invalid search address"))?;
        let text = if look_in == -4144 {
            let Some(note) = state
                .host
                .comment(&range.sheet, addr)
                .map_err(host_error_vba)?
            else {
                continue;
            };
            note.text
        } else {
            let Some(cell) = state
                .host
                .cell(&range.sheet, addr)
                .map_err(host_error_vba)?
            else {
                continue;
            };
            match (look_in, cell.formula) {
                (-4123, Some(formula)) => formula,
                _ if matches!(cell.value, CellValue::Empty) => continue,
                _ => cell_to_display_text(&cell.value),
            }
        };
        if matcher.matches(&fold(text, match_byte))
            && (!search || state.formats[0].matches(state, &range.sheet, addr)?)
        {
            let hit = RangeRef::single(teburu_core::CellRef::new(addr));
            return Ok(Value::Object(Some(state.alloc_range(&range.sheet, hit))));
        }
    }
    Ok(Value::Object(None))
}

fn replacement_pattern(
    what: &str,
    partial: bool,
    case_sensitive: bool,
) -> Result<teburu_calc::regex::Regex, ObjectError> {
    if what.is_empty() || what.chars().count() > 255 {
        return Err(vba_error(
            5,
            "Expected a search string of 1 to 255 characters",
        ));
    }
    let mut pattern = String::new();
    if !partial {
        pattern.push_str(r"\A");
    }
    let mut chars = what.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' => pattern.push_str(r"(?:.|\n|\r)*"),
            '?' => pattern.push_str(r"(?:.|\n|\r)"),
            '~' if chars.peek().is_some_and(|c| matches!(c, '*' | '?' | '~')) => {
                if let Some(next) = chars.next() {
                    if next != '~' {
                        pattern.push('\\');
                    }
                    pattern.push(next);
                }
            }
            _ => {
                if r"\.+^$|()[]{}".contains(c) {
                    pattern.push('\\');
                }
                pattern.push(c);
            }
        }
    }
    if !partial {
        pattern.push_str(r"\z");
    }
    teburu_calc::regex::Regex::new(&pattern, !case_sensitive)
        .map_err(|_| vba_error(5, "Invalid search pattern"))
}

pub(super) fn replace(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    // Bound the staged payload as well as the number of cells before committing any edits.
    const MAX_BATCH_BYTES: usize = 16 * 1024 * 1024;
    let bound = bind_args(
        "Replace",
        &[
            "What",
            "Replacement",
            "LookAt",
            "SearchOrder",
            "MatchCase",
            "MatchByte",
            "SearchFormat",
            "ReplaceFormat",
            "FormulaVersion",
        ],
        2,
        args,
    )?;
    let match_byte = bound[5]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(state.search.match_byte);
    let search = flag(&bound[6])?;
    let format = flag(&bound[7])?;
    if range.areas.len() != 1
        || (search && state.formats[0].empty())
        || (format && state.formats[1].empty())
    {
        return Err(unsupported("Range.Replace"));
    }
    // Formula and Formula2 share raw A1 storage in this bridge.
    if bound[8]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .is_some_and(|v| !matches!(v, 0 | 1))
    {
        return Err(vba_error(5, "Invalid FormulaVersion"));
    }
    check_areas(range)?;
    let required = |i: usize| {
        value_to_string(
            bound[i]
                .as_ref()
                .ok_or_else(|| vba_error(449, "Missing Replace argument"))?,
        )
    };
    let partial = second(&bound[2], state.search.partial)?;
    let columns = second(&bound[3], state.search.columns)?;
    let matcher = replacement_pattern(&fold(required(0)?, match_byte), partial, flag(&bound[4])?)?;
    let replacement = required(1)?;
    let replacement_len = replacement.encode_utf16().count();
    if replacement_len > 32767 || replacement.contains('\0') {
        return Err(vba_error(1004, "Invalid replacement text"));
    }
    state.search.match_byte = match_byte;
    state.search.partial = partial;
    state.search.columns = columns;
    let mut changes = Vec::new();
    let mut remaining = MAX_BATCH_BYTES;
    for (row, col) in coordinates(range.primary()) {
        let addr = cell_from_row_col(row.into(), col.into())?;
        let Some(cell) = state
            .host
            .cell(&range.sheet, addr)
            .map_err(host_error_vba)?
        else {
            continue;
        };
        let formula = cell.formula.is_some();
        let text = cell
            .formula
            .unwrap_or_else(|| cell_to_display_text(&cell.value));
        if text.is_empty() {
            continue;
        }
        if search && !state.formats[0].matches(state, &range.sheet, addr)? {
            continue;
        }
        let Some(output) = substitute(&matcher, &text, match_byte, &replacement, replacement_len)?
        else {
            continue;
        };
        if output == text {
            if format {
                changes.push((
                    addr,
                    state
                        .host
                        .cell(&range.sheet, addr)
                        .map_err(host_error_vba)?
                        .ok_or_else(|| vba_error(1004, "Cell disappeared"))?,
                ));
            }
            continue;
        }
        remaining = remaining
            .checked_sub(output.len())
            .ok_or_else(|| vba_error(1004, "Replacement batch exceeds limit"))?;
        let result = if output.is_empty() {
            CellSnapshot::value(CellValue::Empty)
        } else if formula && output.starts_with('=') {
            CellSnapshot {
                value: CellValue::Empty,
                formula: Some(output),
            }
        } else if matches!(cell.value, CellValue::Number(_))
            && !formula
            && let Ok(value) = output.parse::<f64>()
        {
            CellSnapshot::value(
                CellValue::number(value)
                    .map_err(|_| vba_error(1004, "Invalid replacement number"))?,
            )
        } else {
            CellSnapshot::value(CellValue::text(output))
        };
        changes.push((addr, result));
    }
    if changes.is_empty() {
        return Ok(Value::Bool(false));
    }
    if format {
        super::search_format::apply(state, &range.sheet, changes)?;
    } else {
        state
            .host
            .apply_replacements(&range.sheet, changes)
            .map_err(host_error_vba)?;
    }
    Ok(Value::Bool(true))
}

pub(super) fn merge_property(
    state: &mut ObjectModelState,
    range: &RangeObject,
    area: bool,
) -> Result<Value, ObjectError> {
    check_areas(range)?;
    if area {
        if range.areas.len() != 1 || range.primary().cell_count() != 1 {
            return Err(vba_error(1004, "MergeArea requires one cell"));
        }
        let cell = range.primary();
        let merged = state
            .host
            .merged_area(&range.sheet, cell.top_left())
            .map_err(host_error_vba)?;
        return Ok(Value::Object(Some(
            state.alloc_range(&range.sheet, merged.unwrap_or(cell)),
        )));
    }
    let mut result = None;
    for &part in &range.areas {
        for (row, col) in coordinates(part) {
            let addr = cell_from_row_col(row.into(), col.into())?;
            let merged = state
                .host
                .merged_area(&range.sheet, addr)
                .map_err(host_error_vba)?
                .is_some();
            if result.is_some_and(|prev| prev != merged) {
                return Ok(Value::Null);
            }
            result = Some(merged);
        }
    }
    Ok(Value::Bool(result.unwrap_or(false)))
}

pub(super) fn set_merge(
    state: &mut ObjectModelState,
    range: &RangeObject,
    across: Option<bool>,
) -> Result<(), ObjectError> {
    if range.areas.len() != 1 {
        return Err(vba_error(1004, "Merge requires one area"));
    }
    check_areas(range)?;
    state
        .host
        .set_merge(&range.sheet, range.primary(), across)
        .map_err(host_error_vba)
}

fn fold(text: String, exact: bool) -> String {
    if exact || text.is_ascii() {
        text
    } else {
        teburu_calc::coerce::to_halfwidth(&text)
    }
}

fn substitute(
    matcher: &teburu_calc::regex::Regex,
    text: &str,
    exact: bool,
    replacement: &str,
    len: usize,
) -> Result<Option<String>, ObjectError> {
    let folded = fold(text.to_owned(), exact);
    let matches = matcher
        .find_all(&folded)
        .map_err(|_| vba_error(1004, "Replace search limit exceeded"))?;
    if matches.is_empty() {
        return Ok(None);
    }
    // Regex positions are character offsets. A voiced kana can occupy two
    // folded positions. Never replace only half of one original character.
    let mut offsets = Vec::new();
    let expanded = folded.chars().count() != text.chars().count();
    for (i, c) in text.char_indices() {
        offsets.push(Some(i));
        if expanded
            && teburu_calc::coerce::to_halfwidth(&c.to_string())
                .chars()
                .count()
                == 2
        {
            offsets.push(None);
        }
    }
    offsets.push(Some(text.len()));
    let mut last = 0;
    let mut out = String::new();
    let mut size = 0;
    let mut changed = false;
    for m in matches {
        let (Some(a), Some(b)) = (offsets[m.start], offsets[m.end]) else {
            continue;
        };
        if a == b {
            continue;
        }
        changed = true;
        size += len;
        if size > 32767 {
            return Err(vba_error(1004, "Replacement exceeds cell limits"));
        }
        out.push_str(&text[last..a]);
        out.push_str(replacement);
        last = b;
    }
    if !changed {
        return Ok(None);
    }
    out.push_str(&text[last..]);
    if out.encode_utf16().count() > 32767 {
        return Err(vba_error(1004, "Replacement exceeds cell limits"));
    }
    Ok(Some(out))
}
