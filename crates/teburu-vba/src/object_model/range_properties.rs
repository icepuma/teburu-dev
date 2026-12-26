use super::{
    CellAddr, CellValue, CollectionKind, HostError, HostObject, ObjectError, ObjectModelState,
    ObjectRef, RangeAxis, RangeObject, RangeRef, Value, array_to_cells, cell_to_display_text,
    cell_to_value, cells_to_array, error_number, host_error_vba, ranges, value_to_cell,
    value_to_string, value_truthy, vba_error,
};

pub(super) fn get_range_member(
    state: &mut ObjectModelState,
    range: &RangeObject,
    lower: &str,
) -> Result<Value, ObjectError> {
    let primary = range.primary();
    match lower {
        "mergearea" | "mergecells" => ranges::merge_property(state, range, lower == "mergearea"),
        "value" | "value2" => {
            let host = state.host.as_ref();
            let rows = host
                .range_values(&range.sheet, primary)
                .map_err(host_error_vba)?;
            let converted: Vec<Vec<Value>> = rows
                .iter()
                .map(|row| row.iter().map(cell_to_value).collect())
                .collect();
            if primary.cell_count() == 1 {
                Ok(converted
                    .first()
                    .and_then(|row| row.first())
                    .cloned()
                    .unwrap_or(Value::Empty))
            } else {
                cells_to_array(&converted)
            }
        }
        "formula" | "formula2" | "formular1c1" => {
            let rows = state
                .host
                .range_formulas(&range.sheet, primary)
                .map_err(host_error_vba)?;
            let values = state
                .host
                .range_values(&range.sheet, primary)
                .map_err(host_error_vba)?;
            let mut converted: Vec<Vec<Value>> = Vec::new();
            for (row_index, row) in rows.iter().enumerate() {
                let mut out_row = Vec::new();
                for (col_index, formula) in row.iter().enumerate() {
                    let text = if let Some(text) = formula {
                        if lower == "formular1c1" {
                            let origin = CellAddr::new(
                                primary.top_left().row() + row_index as u32,
                                primary.top_left().col() + col_index as u32,
                            )
                            .map_err(|e| vba_error(1004, e.to_string()))?;
                            teburu_calc::translate::to_r1c1(text, origin)
                                .map_err(|e| vba_error(1004, e.to_string()))?
                        } else {
                            text.clone()
                        }
                    } else {
                        let value = values
                            .get(row_index)
                            .and_then(|r| r.get(col_index))
                            .cloned()
                            .unwrap_or(CellValue::Empty);
                        cell_to_display_text(&value)
                    };
                    out_row.push(Value::String(text));
                }
                converted.push(out_row);
            }
            if primary.cell_count() == 1 {
                Ok(converted
                    .first()
                    .and_then(|row| row.first())
                    .cloned()
                    .unwrap_or(Value::String(String::new())))
            } else {
                cells_to_array(&converted)
            }
        }
        "locked" | "formulahidden" => ranges::protection(state, range, lower, None),
        "address" => Ok(Value::String(range_address(range, true, true, false))),
        "row" => Ok(Value::Long(primary.top_left().row() as i32)),
        "column" => Ok(Value::Long(primary.top_left().col() as i32)),
        "count" | "countlarge" => {
            let count = match range.axis {
                RangeAxis::None => range.areas.iter().map(|area| area.cell_count()).sum(),
                RangeAxis::Rows => u64::from(primary.row_count()),
                RangeAxis::Columns => u64::from(primary.col_count()),
            };
            Ok(Value::Long(i32::try_from(count).unwrap_or(i32::MAX)))
        }
        "rows" => {
            let mut areas = Vec::new();
            for area in &range.areas {
                let start = teburu_core::RowRef::new(area.top_left().row())
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
                let end = teburu_core::RowRef::new(area.bottom_right().row())
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
                areas.push(
                    RangeRef::whole_rows(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?,
                );
            }
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: vec![primary],
                axis: RangeAxis::Rows,
            }));
            let _ = areas;
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "columns" => {
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: vec![primary],
                axis: RangeAxis::Columns,
            }));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            let object = HostObject::Range(range.clone());
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "areas" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::Areas,
                sheet: None,
                table: None,
                areas: range.areas.clone(),
                area_sheet: Some(range.sheet.clone()),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "currentregion" => {
            let region = current_region(state, &range.sheet, primary)?;
            Ok(Value::Object(Some(state.alloc_range(&range.sheet, region))))
        }
        "interior" => {
            let object = HostObject::Interior {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "font" => {
            let object = HostObject::Font {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "borders" => {
            let object = HostObject::Borders {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "validation" => {
            let object = HostObject::Validation {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "formatconditions" => {
            let object = HostObject::FormatConditions {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "comment" => {
            let existing = state
                .host
                .comment(&range.sheet, primary.top_left())
                .map_err(host_error_vba)?;
            if existing.is_none() {
                return Ok(Value::Object(None));
            }
            let object = HostObject::Comment {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "numberformat" => Ok(Value::String(
            state
                .host
                .number_format(&range.sheet, primary)
                .map_err(host_error_vba)?,
        )),
        "worksheet" | "parent" => {
            let object = state.alloc(HostObject::Worksheet {
                name: range.sheet.clone(),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Range.{lower}"),
            "Range member is not supported by the V2 bridge",
        )),
    }
}

pub(super) fn single_cell_argument<'a>(
    state: &'a ObjectModelState,
    value: &Value,
) -> Result<(&'a str, CellAddr), ObjectError> {
    if let Value::Object(Some(ObjectRef::HostObject(id))) = value
        && let Some(HostObject::Range(range)) = state.object(*id)
        && let [area] = range.areas.as_slice()
        && area.top_left() == area.bottom_right()
    {
        return Ok((&range.sheet, area.top_left()));
    }
    Err(vba_error(13, "Expected a single-cell Range"))
}

pub(super) fn range_address(
    range: &RangeObject,
    row_abs: bool,
    col_abs: bool,
    external: bool,
) -> String {
    let body = range
        .areas
        .iter()
        .map(|area| area_address(*area, row_abs, col_abs))
        .collect::<Vec<_>>()
        .join(",");
    qualify_address(range, body, external)
}

fn area_address(primary: RangeRef, row_abs: bool, col_abs: bool) -> String {
    let start = primary.top_left();
    let end = primary.bottom_right();
    let format_cell = |addr: CellAddr| {
        let col = teburu_core::column_to_letters(addr.col()).unwrap_or_else(|_| "A".to_string());
        let col_marker = if col_abs { "$" } else { "" };
        let row_marker = if row_abs { "$" } else { "" };
        format!("{col_marker}{col}{row_marker}{}", addr.row())
    };
    if primary.is_whole_columns() {
        let start_col =
            teburu_core::column_to_letters(start.col()).unwrap_or_else(|_| "A".to_string());
        let end_col = teburu_core::column_to_letters(end.col()).unwrap_or_else(|_| "A".to_string());
        let col_marker = if col_abs { "$" } else { "" };
        format!("{col_marker}{start_col}:{col_marker}{end_col}")
    } else if primary.is_whole_rows() {
        let row_marker = if row_abs { "$" } else { "" };
        format!("{row_marker}{}:{row_marker}{}", start.row(), end.row())
    } else if start == end {
        format_cell(start)
    } else {
        format!("{}:{}", format_cell(start), format_cell(end))
    }
}

pub(super) fn r1c1_address(
    range: &RangeObject,
    row_abs: bool,
    col_abs: bool,
    origin: CellAddr,
    external: bool,
) -> String {
    let axis = |prefix: char, absolute: bool, value: u32, base: u32| {
        if absolute {
            format!("{prefix}{value}")
        } else if value == base {
            prefix.to_string()
        } else {
            format!("{prefix}[{}]", i64::from(value) - i64::from(base))
        }
    };
    let mut body = String::new();
    for area in &range.areas {
        if !body.is_empty() {
            body.push(',');
        }
        let format = |addr: CellAddr| {
            let mut cell = String::new();
            if !area.is_whole_columns() {
                cell.push_str(&axis('R', row_abs, addr.row(), origin.row()));
            }
            if !area.is_whole_rows() {
                cell.push_str(&axis('C', col_abs, addr.col(), origin.col()));
            }
            cell
        };
        let start = format(area.top_left());
        let end = format(area.bottom_right());
        body.push_str(&start);
        if start != end {
            body.push(':');
            body.push_str(&end);
        }
    }
    qualify_address(range, body, external)
}

fn qualify_address(range: &RangeObject, body: String, external: bool) -> String {
    if external {
        let sheet = if range
            .sheet
            .chars()
            .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'))
        {
            format!("'{}'", range.sheet.replace('\'', "''"))
        } else {
            range.sheet.clone()
        };
        format!("{sheet}!{body}")
    } else {
        body
    }
}

pub(super) fn set_range_member(
    state: &mut ObjectModelState,
    range: &mut RangeObject,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let primary = range.primary();
    match lower {
        "mergecells" => ranges::set_merge(state, range, value_truthy(value)?.then_some(false)),
        "locked" | "formulahidden" => {
            ranges::protection(state, range, lower, Some(value)).map(|_| ())
        }
        "value" | "value2" | "formula" | "formula2" | "formular1c1" => {
            ranges::check_areas(range)?;
            if range.areas.len() > 1 && matches!(value, Value::Array(_)) {
                return Err(vba_error(13, "Array assignment requires one area"));
            }
            for area in &range.areas {
                if lower.starts_with("formula") {
                    write_range_formulas(
                        state,
                        &range.sheet,
                        *area,
                        value,
                        lower == "formular1c1",
                    )?;
                } else {
                    write_range_values(state, &range.sheet, *area, value)?;
                }
            }
            Ok(())
        }
        "numberformat" => {
            let text = value_to_string(value)?;
            if text.is_empty() || text.len() > 255 || text.contains('\0') {
                return Err(vba_error(
                    5,
                    "NumberFormat must be 1..=255 characters without NUL",
                ));
            }
            state
                .host
                .set_number_format(&range.sheet, primary, &text)
                .map_err(host_error_vba)
        }
        _ => Err(ObjectError::unsupported(
            format!("Range.{lower}"),
            "Range property is read-only or unsupported",
        )),
    }
}

pub(super) fn write_range_values(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    value: &Value,
) -> Result<(), ObjectError> {
    let rows = range.row_count() as usize;
    let cols = range.col_count() as usize;
    let matrix: Vec<Vec<CellValue>> = match value {
        Value::Empty => vec![vec![CellValue::Empty; cols]; rows],
        Value::Array(_) => {
            let cells = array_to_cells(value)?;
            let input_rows = cells.len();
            let input_cols = cells.first().map_or(0, Vec::len);
            let converted: Vec<Vec<CellValue>> = cells
                .iter()
                .map(|row| row.iter().map(value_to_cell).collect::<Result<Vec<_>, _>>())
                .collect::<Result<Vec<_>, _>>()?;
            if input_rows == rows && input_cols == cols {
                converted
            } else if input_rows == 1 && input_cols == 1 {
                vec![vec![converted[0][0].clone(); cols]; rows]
            } else if rows == 1 && input_rows == cols && input_cols == 1 {
                // 1-D array to single-row range.
                vec![converted.into_iter().map(|mut row| row.remove(0)).collect()]
            } else if cols == 1 && input_rows == 1 && input_cols == rows {
                // 1xN row matrix to single-column range.
                converted[0].iter().map(|v| vec![v.clone()]).collect()
            } else {
                return Err(ObjectError::Vba {
                    number: error_number::TYPE_MISMATCH,
                    description: format!(
                        "array shape {input_rows}x{input_cols} does not match range {rows}x{cols}"
                    ),
                });
            }
        }
        scalar => {
            let cell = value_to_cell(scalar)?;
            vec![vec![cell; cols]; rows]
        }
    };
    state
        .host
        .set_range_values(sheet, range.top_left(), &matrix)
        .map_err(host_error_vba)
}

fn write_range_formulas(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    value: &Value,
    r1c1: bool,
) -> Result<(), ObjectError> {
    let rows = range.row_count();
    let cols = range.col_count();
    // Build a matrix of source Values matching the target range.
    let mut matrix: Vec<Vec<Value>> = match value {
        Value::Array(_) => {
            let cells = array_to_cells(value)?;
            let input_rows = cells.len();
            let input_cols = cells.first().map_or(0, Vec::len);
            if input_rows == rows as usize && input_cols == cols as usize {
                cells
            } else if input_rows == 1 && input_cols == 1 {
                vec![vec![cells[0][0].clone(); cols as usize]; rows as usize]
            } else if input_rows == 1 && input_cols == rows as usize && cols == 1 {
                cells[0].iter().map(|v| vec![v.clone()]).collect()
            } else if input_rows == cols as usize && input_cols == 1 && rows == 1 {
                vec![cells.into_iter().map(|mut row| row.remove(0)).collect()]
            } else {
                return Err(ObjectError::Vba {
                    number: error_number::TYPE_MISMATCH,
                    description: format!(
                        "formula array shape {input_rows}x{input_cols} does not match range {rows}x{cols}"
                    ),
                });
            }
        }
        scalar => vec![vec![scalar.clone(); cols as usize]; rows as usize],
    };
    if r1c1 {
        for (r, row) in matrix.iter_mut().enumerate() {
            for (c, value) in row.iter_mut().enumerate() {
                if let Value::String(text) = value
                    && text.trim_start().starts_with('=')
                {
                    let origin = CellAddr::new(
                        range.top_left().row() + r as u32,
                        range.top_left().col() + c as u32,
                    )
                    .map_err(|e| vba_error(1004, e.to_string()))?;
                    *text = teburu_calc::translate::from_r1c1(text, origin)
                        .map_err(|e| vba_error(1004, e.to_string()))?;
                }
            }
        }
    }
    let total_cells = matrix.iter().map(Vec::len).sum::<usize>();
    let formula_count = matrix
        .iter()
        .flat_map(|row| row.iter())
        .filter(|value| matches!(value, Value::String(text) if text.trim_start().starts_with('=')))
        .count();
    if formula_count == total_cells {
        let formulas: Vec<Vec<String>> = matrix
            .iter()
            .map(|row| {
                row.iter()
                    .map(|value| match value {
                        Value::String(text) => text.clone(),
                        _ => String::new(),
                    })
                    .collect()
            })
            .collect();
        return state
            .host
            .set_range_formulas(sheet, range.top_left(), &formulas)
            .map_err(host_error_vba);
    }
    let to_non_formula_cell = |cell_value: &Value| -> Result<CellValue, ObjectError> {
        if let Value::String(text) = cell_value {
            // Excel treats a Formula assignment without '=' as a value.
            Ok(if text.is_empty() {
                CellValue::Empty
            } else if let Ok(number) = text.trim().parse::<f64>() {
                CellValue::Number(number)
            } else if text.eq_ignore_ascii_case("true") {
                CellValue::Bool(true)
            } else if text.eq_ignore_ascii_case("false") {
                CellValue::Bool(false)
            } else {
                CellValue::Text(text.clone())
            })
        } else {
            value_to_cell(cell_value)
        }
    };
    if formula_count == 0 {
        let values: Vec<Vec<CellValue>> = matrix
            .iter()
            .map(|row| {
                row.iter()
                    .map(to_non_formula_cell)
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        return state
            .host
            .set_range_values(sheet, range.top_left(), &values)
            .map_err(host_error_vba);
    }
    // Mixed matrix: batch contiguous runs of formulas and values per row.
    for (row_offset, row) in matrix.iter().enumerate() {
        let row_num = range.top_left().row() + row_offset as u32;
        let mut col_offset = 0usize;
        while col_offset < row.len() {
            let start = CellAddr::new(row_num, range.top_left().col() + col_offset as u32)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            if let Value::String(text) = &row[col_offset]
                && text.trim_start().starts_with('=')
            {
                let mut run = vec![text.clone()];
                col_offset += 1;
                while col_offset < row.len()
                    && let Value::String(next) = &row[col_offset]
                    && next.trim_start().starts_with('=')
                {
                    run.push(next.clone());
                    col_offset += 1;
                }
                state
                    .host
                    .set_range_formulas(sheet, start, &[run])
                    .map_err(host_error_vba)?;
            } else {
                let mut run = vec![to_non_formula_cell(&row[col_offset])?];
                col_offset += 1;
                while col_offset < row.len()
                    && !matches!(
                        &row[col_offset],
                        Value::String(next) if next.trim_start().starts_with('=')
                    )
                {
                    run.push(to_non_formula_cell(&row[col_offset])?);
                    col_offset += 1;
                }
                state
                    .host
                    .set_range_values(sheet, start, &[run])
                    .map_err(host_error_vba)?;
            }
        }
    }
    Ok(())
}

pub(super) fn current_region(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
) -> Result<RangeRef, ObjectError> {
    let host = state.host.as_ref();
    let mut top = range.top_left().row();
    let mut bottom = range.bottom_right().row();
    let mut left = range.top_left().col();
    let mut right = range.bottom_right().col();
    let Some((tl, br)) = host.used_bounds(sheet).map_err(host_error_vba)? else {
        return Ok(range);
    };
    if bottom.saturating_add(1) < tl.row()
        || top > br.row().saturating_add(1)
        || right.saturating_add(1) < tl.col()
        || left > br.col().saturating_add(1)
    {
        return Ok(range);
    }
    let limit_top = tl.row().min(top);
    let limit_left = tl.col().min(left);
    let limit_bottom = br.row().max(bottom);
    let limit_right = br.col().max(right);
    let mut probes: u64 = 0;
    let mut cell_filled =
        |addr: CellAddr| -> Result<bool, ObjectError> {
            probes = probes.saturating_add(1);
            if probes > super::MAX_BRIDGE_RANGE_CELLS {
                return Err(host_error_vba(HostError::RangeTooLarge {
                    cells: probes,
                    limit: super::MAX_BRIDGE_RANGE_CELLS,
                }));
            }
            Ok(host.cell(sheet, addr).ok().flatten().is_some_and(|cell| {
                cell.formula.is_some() || !matches!(cell.value, CellValue::Empty)
            }))
        };
    // Expand the contiguous 8-neighbor bounding box until its entire outer
    // border is empty or hits the sheet's used bounds.
    loop {
        let mut grew = false;
        let scan_left = left.saturating_sub(1).max(limit_left);
        let scan_right = right.saturating_add(1).min(limit_right);
        let scan_top = top.saturating_sub(1).max(limit_top);
        let scan_bottom = bottom.saturating_add(1).min(limit_bottom);
        if top > limit_top {
            let row = top - 1;
            for col in scan_left..=scan_right {
                if let Ok(addr) = CellAddr::new(row, col)
                    && cell_filled(addr)?
                {
                    top = row;
                    grew = true;
                    break;
                }
            }
        }
        if bottom < limit_bottom {
            let row = bottom + 1;
            for col in scan_left..=scan_right {
                if let Ok(addr) = CellAddr::new(row, col)
                    && cell_filled(addr)?
                {
                    bottom = row;
                    grew = true;
                    break;
                }
            }
        }
        if left > limit_left {
            let col = left - 1;
            for row in scan_top..=scan_bottom {
                if let Ok(addr) = CellAddr::new(row, col)
                    && cell_filled(addr)?
                {
                    left = col;
                    grew = true;
                    break;
                }
            }
        }
        if right < limit_right {
            let col = right + 1;
            for row in scan_top..=scan_bottom {
                if let Ok(addr) = CellAddr::new(row, col)
                    && cell_filled(addr)?
                {
                    right = col;
                    grew = true;
                    break;
                }
            }
        }
        if !grew {
            break;
        }
    }
    let top_left = CellAddr::new(top, left)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    let bottom_right = CellAddr::new(bottom, right)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    RangeRef::from_addrs(top_left, bottom_right)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))
}
