use super::{
    CallArg, CellAddr, CollectionKind, HostError, HostObject, ObjectError, ObjectModelState,
    ObjectRef, RangeRef, TableInfo, Value, bind_args, cell_from_row_col, cell_to_display_text,
    collection_sheet, comment_object, error_number, filter_info, filter_object, find_table,
    host_error_vba, method_unsupported, names_in, parse_range_reference, table_data_body_range,
    value_to_i64, value_to_string, value_truthy, vba_error,
};

pub(super) fn call_collection_method(
    state: &mut ObjectModelState,
    collection: &HostObject,
    kind: CollectionKind,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("item") | None => {
            if args.len() != 1 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "collection Item requires one index or name".to_string(),
                });
            }
            let value = args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "collection index cannot be omitted".to_string(),
            })?;
            collection_item(state, collection, kind, value)
        }
        Some("add") => match kind {
            CollectionKind::Names => {
                let bound = bind_args(
                    "Names.Add",
                    &["Name", "RefersTo", "Visible", "Scope"],
                    2,
                    args,
                )?;
                let name = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                    number: error_number::ARGUMENT_NOT_OPTIONAL,
                    description: "Names.Add requires Name".to_string(),
                })?)?;
                let refers_to =
                    value_to_string(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::ARGUMENT_NOT_OPTIONAL,
                        description: "Names.Add requires RefersTo".to_string(),
                    })?)?;
                let visible = bound[2]
                    .as_ref()
                    .map(value_truthy)
                    .transpose()?
                    .unwrap_or(true);
                let scope_sheet = match bound[3].as_ref() {
                    None => match collection {
                        HostObject::Collection { sheet, .. } => sheet.clone(),
                        _ => None,
                    },
                    Some(Value::String(text)) if text.is_empty() => None,
                    Some(Value::String(text)) => Some(text.clone()),
                    Some(Value::Object(Some(ObjectRef::HostObject(id)))) => {
                        match state.object(*id) {
                            Some(HostObject::Worksheet { name }) => Some(name.clone()),
                            _ => {
                                return Err(vba_error(
                                    13,
                                    "Names.Add Scope must be a worksheet object or sheet name",
                                ));
                            }
                        }
                    }
                    Some(_) => {
                        return Err(vba_error(
                            13,
                            "Names.Add Scope must be a worksheet object or sheet name",
                        ));
                    }
                };
                state
                    .host
                    .define_name_full(&name, &refers_to, scope_sheet.as_deref(), !visible)
                    .map_err(host_error_vba)?;
                let index = state.alloc(HostObject::Name {
                    name,
                    scope: scope_sheet,
                });
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            CollectionKind::ListObjects => {
                let sheet = match collection {
                    HostObject::Collection {
                        sheet: Some(sheet), ..
                    } => sheet.clone(),
                    _ => state.active_sheet_name(),
                };
                let bound = bind_args(
                    "ListObjects.Add",
                    &[
                        "SourceType",
                        "Source",
                        "LinkSource",
                        "XlListObjectHasHeaders",
                        "Destination",
                    ],
                    2,
                    args,
                )?;
                let source = bound[1]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "ListObjects.Add requires Source"))?;
                let (source_sheet, source_range) = match source {
                    Value::Object(Some(ObjectRef::HostObject(id))) => match state.object(*id) {
                        Some(HostObject::Range(range)) => (range.sheet.clone(), range.primary()),
                        _ => return Err(vba_error(13, "ListObjects.Add Source must be a Range")),
                    },
                    Value::String(text) => {
                        let areas = parse_range_reference(&sheet, text)?;
                        let (area_sheet, range) = areas
                            .first()
                            .cloned()
                            .ok_or_else(|| vba_error(5, "empty ListObjects.Add source"))?;
                        let resolved = state
                            .resolve_sheet(&area_sheet)
                            .ok_or_else(|| vba_error(1004, "source sheet not found"))?;
                        (resolved, range)
                    }
                    _ => {
                        return Err(vba_error(
                            13,
                            "ListObjects.Add Source must be a Range or address",
                        ));
                    }
                };
                let destination_range = match bound[4].as_ref() {
                    Some(Value::Object(Some(ObjectRef::HostObject(id)))) => match state.object(*id)
                    {
                        Some(HostObject::Range(range)) => {
                            Some((range.sheet.clone(), range.primary()))
                        }
                        _ => return Err(vba_error(13, "Destination must be a Range")),
                    },
                    Some(Value::String(text)) => {
                        let areas = parse_range_reference(&source_sheet, text)?;
                        let (area_sheet, range) = areas
                            .first()
                            .cloned()
                            .ok_or_else(|| vba_error(5, "empty ListObjects.Add destination"))?;
                        let resolved = state
                            .resolve_sheet(&area_sheet)
                            .ok_or_else(|| vba_error(1004, "destination sheet not found"))?;
                        Some((resolved, range))
                    }
                    _ => None,
                };
                let (target_sheet, target_range) = match destination_range {
                    Some((dest_sheet, dest_range)) => {
                        if !dest_sheet.eq_ignore_ascii_case(&source_sheet) {
                            return Err(vba_error(
                                5,
                                "ListObjects.Add Destination must be on the same sheet",
                            ));
                        }
                        if dest_range.cell_count() == 1 {
                            let top_left = dest_range.top_left();
                            let bottom_right = CellAddr::new(
                                top_left
                                    .row()
                                    .saturating_add(source_range.row_count())
                                    .saturating_sub(1),
                                top_left
                                    .col()
                                    .saturating_add(source_range.col_count())
                                    .saturating_sub(1),
                            )
                            .map_err(|err| {
                                host_error_vba(HostError::InvalidReference(err.to_string()))
                            })?;
                            let expanded =
                                RangeRef::from_addrs(top_left, bottom_right).map_err(|err| {
                                    host_error_vba(HostError::InvalidReference(err.to_string()))
                                })?;
                            (dest_sheet, expanded)
                        } else if dest_range.row_count() != source_range.row_count()
                            || dest_range.col_count() != source_range.col_count()
                        {
                            return Err(vba_error(
                                5,
                                "ListObjects.Add Destination size must match Source",
                            ));
                        } else {
                            (dest_sheet, dest_range)
                        }
                    }
                    None => (source_sheet, source_range),
                };
                let has_header = match bound[3].as_ref() {
                    Some(value) => match value_to_i64(value)? {
                        1 | 0 => true,
                        2 => false,
                        _ => {
                            return Err(vba_error(5, "hasHeaders must be xlYes, xlNo, or xlGuess"));
                        }
                    },
                    None => true,
                };
                let existing = state.host.tables();
                let mut counter = existing.len() + 1;
                let mut table_name = format!("Table{counter}");
                while existing
                    .iter()
                    .any(|table| table.name.eq_ignore_ascii_case(&table_name))
                {
                    counter += 1;
                    table_name = format!("Table{counter}");
                }
                let info = state
                    .host
                    .add_table(&target_sheet, &table_name, target_range, has_header)
                    .map_err(host_error_vba)?;
                let index = state.alloc(HostObject::ListObject { name: info.name });
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            _ => Err(method_unsupported("Collection", "Add")),
        },
        Some("delete") => match kind {
            CollectionKind::Names => {
                let value = args
                    .first()
                    .and_then(|arg| arg.value.as_ref())
                    .ok_or_else(|| ObjectError::Vba {
                        number: error_number::ARGUMENT_NOT_OPTIONAL,
                        description: "Names.Delete requires a name".to_string(),
                    })?;
                let name = value_to_string(value)?;
                let scope = match collection {
                    HostObject::Collection { sheet, .. } => sheet.as_deref(),
                    _ => None,
                };
                state
                    .host
                    .delete_name_full(&name, scope)
                    .map_err(host_error_vba)?;
                Ok(Value::Empty)
            }
            _ => Err(method_unsupported("Collection", "Delete")),
        },
        Some(other) => Err(method_unsupported("Collection", other)),
    }
}

pub(super) fn collection_item(
    state: &mut ObjectModelState,
    collection: &HostObject,
    kind: CollectionKind,
    index: &Value,
) -> Result<Value, ObjectError> {
    let HostObject::Collection {
        sheet,
        table,
        areas,
        area_sheet,
        ..
    } = collection
    else {
        return Err(ObjectError::Vba {
            number: error_number::OBJECT_REQUIRED,
            description: "object is not a collection".to_string(),
        });
    };
    match kind {
        CollectionKind::Workbooks => super::books::item(state, index),
        CollectionKind::Worksheets | CollectionKind::Sheets => {
            if let Value::Array(values) = index
                && state.host.local_edits().is_some()
            {
                let mut selected: Vec<String> = Vec::new();
                let names = state.host.sheet_names();
                let values = values.borrow();
                if values.elements.is_empty() || values.elements.len() > names.len() {
                    return Err(vba_error(9, "Invalid worksheet selection"));
                }
                for value in &values.elements {
                    let selected_name = match value {
                        Value::String(s) => names.iter().find(|n| n.eq_ignore_ascii_case(s)),
                        Value::Array(_) => None,
                        v => names.get(value_to_i64(v)?.saturating_sub(1) as usize),
                    }
                    .ok_or_else(|| vba_error(9, "Unknown sheet"))?;
                    if selected.contains(selected_name) {
                        return Err(vba_error(9, "Duplicate worksheet"));
                    }
                    selected.push(selected_name.clone());
                }
                let ordered = names.into_iter().filter(|n| selected.contains(n)).collect();
                return Ok(Value::Object(Some(ObjectRef::HostObject(
                    state.alloc(HostObject::SelectedSheets(ordered)),
                ))));
            }
            let names = state.host.sheet_names();
            let selected = match index {
                Value::String(text) => names
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(text))
                    .cloned()
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("worksheet '{text}' not found"),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > names.len() {
                        return Err(ObjectError::Vba {
                            number: 9,
                            description: format!("worksheet index {position} out of range"),
                        });
                    }
                    names[position as usize - 1].clone()
                }
            };
            let object = state.alloc_worksheet(&selected);
            Ok(Value::Object(Some(object)))
        }
        CollectionKind::Names => {
            let mut names = names_in(state, sheet.as_deref());
            let selected = match index {
                Value::String(text) => {
                    let (scope, key) = text
                        .rsplit_once('!')
                        .map_or((sheet.as_deref(), text.as_str()), |(s, n)| {
                            (Some(s.trim_matches('\'')), n)
                        });
                    names.find(|info| info.matches(key, scope))
                }
                other => {
                    let pos = value_to_i64(other)?;
                    if pos < 1 {
                        return Err(vba_error(9, "Names index out of range"));
                    }
                    names.nth((pos - 1) as usize)
                }
            }
            .ok_or_else(|| vba_error(9, "Defined name not found"))?;
            let object = state.alloc(HostObject::Name {
                name: selected.name,
                scope: selected.scope_sheet,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::ListObjects => {
            let filter = sheet.clone();
            let tables: Vec<TableInfo> = state
                .host
                .tables()
                .into_iter()
                .filter(|table| {
                    filter
                        .as_deref()
                        .is_none_or(|sheet| table.sheet.eq_ignore_ascii_case(sheet))
                })
                .collect();
            let selected = match index {
                Value::String(text) => tables
                    .iter()
                    .find(|table| table.name.eq_ignore_ascii_case(text))
                    .map(|table| table.name.clone())
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("table '{text}' not found"),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > tables.len() {
                        return Err(ObjectError::Vba {
                            number: 9,
                            description: format!("table index {position} out of range"),
                        });
                    }
                    tables[position as usize - 1].name.clone()
                }
            };
            let object = state.alloc(HostObject::ListObject { name: selected });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::ListColumns => {
            let table = table.clone().unwrap_or_default();
            let info = find_table(state, &table)?;
            let index = match index {
                Value::String(name) => info
                    .columns
                    .iter()
                    .find(|column| column.name.eq_ignore_ascii_case(name))
                    .map(|column| column.index)
                    .ok_or_else(|| ObjectError::Vba {
                        number: 9,
                        description: format!("column '{name}' not found in table '{}'", info.name),
                    })?,
                other => {
                    let position = value_to_i64(other)?;
                    collection_positive_index(position, info.columns.len())?
                }
            };
            let object = state.alloc(HostObject::ListColumn {
                table: info.name,
                index,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::ListRows => {
            let table = table.clone().unwrap_or_default();
            let info = find_table(state, &table)?;
            let row_count =
                table_data_body_range(&info).map_or(0, |range| range.row_count() as usize);
            let position = value_to_i64(index)?;
            let index = collection_positive_index(position, row_count)?;
            let object = state.alloc(HostObject::ListRow {
                table: info.name,
                index,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        CollectionKind::Comments => {
            let sheet = collection_sheet(sheet.as_deref())?;
            let cells = state.host.comment_cells(sheet).map_err(host_error_vba)?;
            let pos = collection_positive_index(value_to_i64(index)?, cells.len())?;
            Ok(comment_object(state, sheet, cells[pos - 1]))
        }
        CollectionKind::Filters => {
            let sheet = collection_sheet(sheet.as_deref())?;
            let range = filter_info(state, sheet)?.range;
            let position = if let Value::String(title) = index {
                let first = range.top_left();
                let mut found = None;
                for col in first.col()..=range.bottom_right().col() {
                    let addr = cell_from_row_col(first.row().into(), col.into())?;
                    if let Some(cell) = state.host.cell(sheet, addr).map_err(host_error_vba)?
                        && cell_to_display_text(&cell.value).eq_ignore_ascii_case(title)
                    {
                        found = Some(col - first.col() + 1);
                        break;
                    }
                }
                found.ok_or_else(|| vba_error(9, "Unknown filter field"))? as i32
            } else {
                collection_positive_index(value_to_i64(index)?, range.col_count() as usize)? as i32
            };
            Ok(filter_object(state, sheet, position))
        }
        CollectionKind::Areas => {
            let position = collection_positive_index(value_to_i64(index)?, areas.len())?;
            let sheet_name = area_sheet.clone().unwrap_or_default();
            let area = areas[position - 1];
            let object = state.alloc_range(&sheet_name, area);
            Ok(Value::Object(Some(object)))
        }
    }
}

pub(super) fn collection_value_id(value: &Value) -> Option<ObjectRef> {
    match value {
        Value::Object(Some(reference)) => Some(reference.clone()),
        _ => None,
    }
}

pub(super) fn collection_positive_index(position: i64, max: usize) -> Result<usize, ObjectError> {
    if position < 1 || position as u64 > max as u64 {
        return Err(ObjectError::Vba {
            number: 9,
            description: format!("collection index {position} out of range 1..={max}"),
        });
    }
    Ok(position as usize)
}
