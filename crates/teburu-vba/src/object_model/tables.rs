use super::{
    CellAddr, CollectionKind, HostError, HostObject, NameInfo, ObjectError, ObjectModelState,
    ObjectRef, RangeRef, TableInfo, Value, host_error_vba, vba_error,
};

pub(super) fn names_in<'a>(
    state: &ObjectModelState,
    sheet: Option<&'a str>,
) -> impl Iterator<Item = NameInfo> + 'a {
    state.host.names().into_iter().filter(move |info| {
        sheet.is_none_or(|sheet| {
            info.scope_sheet
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(sheet))
        })
    })
}

pub(super) fn find_name(
    state: &ObjectModelState,
    name: &str,
    scope: Option<&str>,
) -> Result<NameInfo, ObjectError> {
    state
        .host
        .names()
        .into_iter()
        .find(|info| info.matches(name, scope))
        .ok_or_else(|| vba_error(1004, format!("defined name '{name}' not found")))
}

pub(super) fn get_name_member(
    state: &ObjectModelState,
    name_text: &str,
    scope: Option<&str>,
    lower: &str,
) -> Result<Value, ObjectError> {
    let info = find_name(state, name_text, scope)?;
    match lower {
        "name" => Ok(Value::String(info.name)),
        "refersto" | "value" => Ok(Value::String(format!(
            "={}",
            info.refers_to.trim_start_matches('=')
        ))),
        "visible" => Ok(Value::Bool(!info.hidden)),
        "worksheetindex" => {
            let index = info
                .scope_sheet
                .as_deref()
                .and_then(|scope| {
                    state
                        .host
                        .sheet_names()
                        .iter()
                        .position(|name| name.eq_ignore_ascii_case(scope))
                })
                .map_or(1, |position| position + 1);
            Ok(Value::Long(index as i32))
        }
        _ => Err(ObjectError::unsupported(
            format!("Name.{lower}"),
            "Name member is not supported",
        )),
    }
}

pub(super) fn find_table(state: &ObjectModelState, name: &str) -> Result<TableInfo, ObjectError> {
    state
        .host
        .tables()
        .into_iter()
        .find(|table| table.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| ObjectError::Vba {
            number: 9,
            description: format!("table '{name}' not found"),
        })
}

pub(super) fn get_list_object_member(
    state: &mut ObjectModelState,
    table_name: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let table = find_table(state, table_name)?;
    match lower {
        "name" => Ok(Value::String(table.name)),
        "range" => Ok(Value::Object(Some(
            state.alloc_range(&table.sheet, table.range),
        ))),
        "headerrowrange" => {
            let header_rows = u32::from(table.has_header);
            if header_rows == 0 {
                return Err(ObjectError::Vba {
                    number: 1004,
                    description: format!("table '{}' has no header row", table.name),
                });
            }
            let top = table.range.top_left();
            let bottom = CellAddr::new(top.row(), table.range.bottom_right().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(top, bottom)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "databodyrange" => {
            let Some(range) = table_data_body_range(&table) else {
                return Ok(Value::Object(None));
            };
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "totalsrowrange" => {
            if !table.has_totals {
                return Ok(Value::Object(None));
            }
            let row = table.range.bottom_right().row();
            let left = CellAddr::new(row, table.range.top_left().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(left, table.range.bottom_right())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "listcolumns" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::ListColumns,
                sheet: None,
                table: Some(table.name),
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "listrows" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::ListRows,
                sheet: None,
                table: Some(table.name),
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "showheader" => Ok(Value::Bool(table.has_header)),
        "showtotals" => Ok(Value::Bool(table.has_totals)),
        _ => Err(ObjectError::unsupported(
            format!("ListObject.{lower}"),
            "ListObject member is not supported",
        )),
    }
}

pub(super) fn table_data_body_range(table: &TableInfo) -> Option<RangeRef> {
    let top = table.range.top_left();
    let bottom = table.range.bottom_right();
    let start_row = top.row() + u32::from(table.has_header);
    let end_row = bottom.row().saturating_sub(u32::from(table.has_totals));
    if start_row > end_row {
        return None;
    }
    let start = CellAddr::new(start_row, top.col()).ok()?;
    let end = CellAddr::new(end_row, bottom.col()).ok()?;
    RangeRef::from_addrs(start, end).ok()
}

// OOXML totalsRowFunction tokens in XlTotalsCalculation order.
pub(super) const TOTAL_FUNCTIONS: [&str; 10] = [
    "none",
    "sum",
    "average",
    "count",
    "countNums",
    "min",
    "max",
    "stdDev",
    "var",
    "custom",
];

pub(super) fn get_list_column_member(
    state: &mut ObjectModelState,
    table_name: &str,
    index: usize,
    lower: &str,
) -> Result<Value, ObjectError> {
    let table = find_table(state, table_name)?;
    let Some(column) = table.columns.get(index.saturating_sub(1)) else {
        return Err(ObjectError::Vba {
            number: 9,
            description: format!("column {index} not found in table '{}'", table.name),
        });
    };
    let col_addr = table.range.top_left().col() + (index as u32).saturating_sub(1);
    match lower {
        "totalscalculation" => {
            let function = column.totals_function.as_deref().unwrap_or("none");
            TOTAL_FUNCTIONS
                .iter()
                .position(|f| f.eq_ignore_ascii_case(function))
                .map(|code| Value::Long(code as i32))
                .ok_or_else(|| vba_error(1004, "unknown totals row function"))
        }
        "name" => Ok(Value::String(column.name.clone())),
        "index" => Ok(Value::Long(index as i32)),
        "databodyrange" => {
            let Some(body) = table_data_body_range(&table) else {
                return Ok(Value::Object(None));
            };
            let start = CellAddr::new(body.top_left().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let end = CellAddr::new(body.bottom_right().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(start, end)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        "range" => {
            let start = CellAddr::new(table.range.top_left().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let end = CellAddr::new(table.range.bottom_right().row(), col_addr)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(start, end)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        _ => Err(ObjectError::unsupported(
            format!("ListColumn.{lower}"),
            "ListColumn member is not supported",
        )),
    }
}

pub(super) fn get_list_row_member(
    state: &mut ObjectModelState,
    table_name: &str,
    index: usize,
    lower: &str,
) -> Result<Value, ObjectError> {
    let table = find_table(state, table_name)?;
    let body = table_data_body_range(&table).ok_or_else(|| ObjectError::Vba {
        number: 9,
        description: format!("table '{}' has no data rows", table.name),
    })?;
    let row_count = body.row_count() as usize;
    if index == 0 || index > row_count {
        return Err(ObjectError::Vba {
            number: 9,
            description: format!("row index {index} out of range 1..={row_count}"),
        });
    }
    let row = body.top_left().row() + (index as u32 - 1);
    match lower {
        "index" => Ok(Value::Long(index as i32)),
        "range" => {
            let start = CellAddr::new(row, body.top_left().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let end = CellAddr::new(row, body.bottom_right().col())
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::from_addrs(start, end)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&table.sheet, range))))
        }
        _ => Err(ObjectError::unsupported(
            format!("ListRow.{lower}"),
            "ListRow member is not supported",
        )),
    }
}
