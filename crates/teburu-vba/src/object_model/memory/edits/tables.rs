//! Expand a table within an empty adjacent strip. Validate the entire edit
//! before replacing the workbook. Never overwrite neighboring data.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, ObjectRef, Value, bind_args, local,
    transfer, value_to_i64, vba_error,
};
use crate::object_model::{
    CellSnapshot, CellValue, TableColumnInfo, find_table, host_error_vba, ranges,
    table_data_body_range, value_truthy,
};

pub(super) fn insert(
    state: &mut ObjectModelState,
    name: &str,
    column: bool,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let params = if column {
        bind_args("ListColumns.Add", &["Position"], 0, args)?
    } else {
        bind_args("ListRows.Add", &["Position", "AlwaysInsert"], 0, args)?
    };
    if let Some(Some(v)) = params.get(1) {
        value_truthy(v)?;
    }
    let mut table = find_table(state, name)?;
    let len = if column {
        table.columns.len()
    } else {
        table_data_body_range(&table).map_or(0, |r| r.row_count() as usize)
    };
    let position = params[0]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .unwrap_or((len + 1) as i64);
    if position < 1 || position as usize > len + 1 {
        return Err(vba_error(1004, "Invalid table position"));
    }
    let index = position as usize;
    let wb = local(state)?;
    let sheet = &table.sheet;
    let ws = wb.memory_sheet(sheet).map_err(host_error_vba)?;
    let top = table.range.top_left();
    let area = transfer::rectangle(
        top,
        table.range.row_count() + u32::from(!column),
        table.range.col_count() + u32::from(column),
    )?;
    wb.check_range(sheet, area).map_err(host_error_vba)?;
    if wb.sheet_protections.get(sheet).is_some_and(|p| p.protected)
        || wb
            .tables
            .iter()
            .any(|t| t.sheet == *sheet && t.name != table.name && transfer::overlap(t.range, area))
        || ws.merges.values().any(|r| transfer::overlap(*r, area))
        || wb
            .validations
            .keys()
            .chain(wb.format_conditions.keys())
            .any(|(s, r)| s == sheet && transfer::overlap(*r, area))
    {
        return Err(vba_error(1004, "Table expansion is blocked"));
    }
    let at = if column {
        top.col()
    } else {
        top.row() + u32::from(table.has_header)
    } + index as u32
        - 1;
    let mut next = wb.clone();
    for (r, c) in ranges::coordinates(area) {
        let axis = if column { c } else { r };
        if axis < at {
            continue;
        }
        if (if column {
            c == area.bottom_right().col()
        } else {
            r == area.bottom_right().row()
        }) && (ws.cells.contains_key(&(r, c))
            || ws.protection.contains_key(&(r, c))
            || ws.notes.contains_key(&transfer::address((r, c))?)
            || (5..=12).any(|edge| wb.borders.contains_key(&(sheet.clone(), r, c, edge)))
            || wb.interiors.contains_key(&(sheet.clone(), r, c))
            || wb.fonts.contains_key(&(sheet.clone(), r, c))
            || wb.number_formats.contains_key(&(sheet.clone(), r, c)))
        {
            return Err(vba_error(1004, "Table expansion would overwrite data"));
        }
        next.clear_slot(sheet, (r, c))?;
        if axis > at {
            let source = if column { (r, c - 1) } else { (r - 1, c) };
            next.write_slot(wb, sheet, source, sheet, (r, c), false)?;
        }
    }
    let handle = if column {
        let mut n = len + 1;
        while table
            .columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&format!("Column{n}")))
        {
            n += 1;
        }
        let header = format!("Column{n}");
        if table.has_header {
            next.memory_sheet_mut(sheet)
                .map_err(host_error_vba)?
                .cells
                .insert(
                    (top.row(), at),
                    CellSnapshot::value(CellValue::Text(header.clone())),
                );
        }
        table.columns.insert(
            index - 1,
            TableColumnInfo {
                name: header,
                index,
                calculated_formula: None,
                totals_function: None,
            },
        );
        for (i, c) in table.columns.iter_mut().enumerate() {
            c.index = i + 1;
        }
        HostObject::ListColumn {
            table: table.name.clone(),
            index,
        }
    } else {
        HostObject::ListRow {
            table: table.name.clone(),
            index,
        }
    };
    let end = table.range.bottom_right();
    let shifted = at <= if column { end.col() } else { end.row() };
    table.range = area;
    next.replace_table(&table).map_err(host_error_vba)?;
    if shifted {
        let start = if column {
            (top.row(), at)
        } else {
            (at, top.col())
        };
        let rows = end.row() - start.0 + 1;
        let cols = end.col() - start.1 + 1;
        let destination = (start.0 + u32::from(!column), start.1 + u32::from(column));
        next.redirect_references(
            sheet,
            transfer::rectangle(transfer::address(start)?, rows, cols)?,
            sheet,
            transfer::rectangle(transfer::address(destination)?, rows, cols)?,
        )?;
    }
    *wb = next;
    for obj in state.objects.iter_mut().flatten() {
        match obj {
            HostObject::ListColumn { table: t, index: i }
                if column && *t == table.name && *i >= index =>
            {
                *i += 1;
            }
            HostObject::ListRow { table: t, index: i }
                if !column && *t == table.name && *i >= index =>
            {
                *i += 1;
            }
            _ => {}
        }
    }
    Ok(Value::Object(Some(ObjectRef::HostObject(
        state.alloc(handle),
    ))))
}
