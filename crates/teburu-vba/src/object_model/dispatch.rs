use super::{
    CallArg, CollectionKind, HostObject, ObjectError, ObjectModelState, ObjectRef, RangeRef, Value,
    bind_args, call_ado_stream, call_application_method, call_chart_objects_method,
    call_clipboard_object, call_collection_method, call_dictionary,
    call_document_properties_method, call_form_method, call_format_conditions_method, call_fso,
    call_panes_method, call_range_method, call_shapes_method, call_text_stream,
    call_windows_method, call_workbook_method, call_worksheet_function, call_worksheet_method,
    call_xmlhttp, cell_from_row_col, check_size, collection_item, collection_len,
    collection_member_with_args, collection_value_id, comment_object, error_number, filter_info,
    filter_object, find_table, get_chart_record, get_conditional_rule, get_conditional_rules,
    get_list_column_member, get_list_row_member, get_member, get_name_member, host_error_vba,
    method_unsupported, names_in, ranges, set_chart_source, set_range_member, shapes, sort,
    update_conditional_rule, validate_border_edge, validate_validation_operator,
    validate_validation_type, value_to_i64, value_to_string, vba_error, write_range_values,
};

/// Dispatches a method call on a host object (`obj.Method(args)` or indexed
/// default member `obj(args)`).
#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
pub fn call_method(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    if let Some(method) = name
        && let Some(result) = super::memory::edits::call(state, object, method, args)
    {
        return result;
    }
    if let Some(method) = name
        && let Some(result) = super::output::stage(state, object, method, args)
    {
        return result;
    }
    match object {
        HostObject::OtherBook { book, slot } => super::books::call(state, *book, *slot, name, args),
        HostObject::Sort { .. } | HostObject::SortFields { .. } | HostObject::SortField { .. } => {
            sort::call(
                state,
                object,
                &name.unwrap_or("item").to_ascii_lowercase(),
                args,
            )
        }
        HostObject::SearchFormat { replace, part: "" }
            if name.is_some_and(|s| s.eq_ignore_ascii_case("clear")) =>
        {
            bind_args("Clear", &[], 0, args)?;
            state.formats[usize::from(*replace)] = Default::default();
            Ok(Value::Empty)
        }
        HostObject::Application => match name {
            Some(method) => call_application_method(state, method, args),
            None => Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: "Application is not callable as a default member".to_string(),
            }),
        },
        HostObject::Workbook => match name {
            Some(method) => call_workbook_method(state, method, args),
            None => Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: "Workbook has no default member".to_string(),
            }),
        },
        HostObject::Worksheet { name: sheet } => {
            let sheet = sheet.clone();
            call_worksheet_method(state, &sheet, name, args)
        }
        HostObject::Range(range) => call_range_method(state, range, name, args),
        HostObject::Collection { kind, .. } => {
            let kind = *kind;
            let collection = object.clone();
            call_collection_method(state, &collection, kind, name, args)
        }
        HostObject::Name { name: key, scope } => match name {
            None => get_name_member(state, key, scope.as_deref(), "value"),
            Some(method) if method.eq_ignore_ascii_case("delete") && args.is_empty() => {
                state
                    .host
                    .delete_name_full(key, scope.as_deref())
                    .map_err(host_error_vba)?;
                Ok(Value::Empty)
            }
            Some(method) => Err(method_unsupported("Name", method)),
        },
        HostObject::ListObject { name: table } => {
            let table_name = table.clone();
            match name.map(str::to_ascii_lowercase).as_deref() {
                Some("delete") => {
                    state
                        .host
                        .delete_table(&table_name)
                        .map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                Some("resize") => {
                    let bound = bind_args("ListObject.Resize", &["Range"], 1, args)?;
                    let Some(range_value) = bound[0].as_ref() else {
                        return Err(vba_error(449, "Resize requires a Range"));
                    };
                    let (new_sheet, new_range) = match range_value {
                        Value::Object(Some(ObjectRef::HostObject(id))) => match state.object(*id) {
                            Some(HostObject::Range(range)) => {
                                (range.sheet.clone(), range.primary())
                            }
                            _ => return Err(vba_error(13, "Resize requires a Range")),
                        },
                        _ => return Err(vba_error(13, "Resize requires a Range")),
                    };
                    let mut info = find_table(state, &table_name)?;
                    if !new_sheet.eq_ignore_ascii_case(&info.sheet) {
                        return Err(vba_error(5, "table resize must stay on the same worksheet"));
                    }
                    if new_range.col_count() as usize != info.columns.len() {
                        return Err(vba_error(
                            5,
                            "table column count cannot change in this bridge",
                        ));
                    }
                    info.range = new_range;
                    state.host.update_table(&info).map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                // Earlier arm handles listcolumns/listrows when Some(method)
                _ => {
                    // Reconstruct handling for listcolumns/listrows methods.
                    if let Some(method_name) = name {
                        if method_name.eq_ignore_ascii_case("listcolumns")
                            || method_name.eq_ignore_ascii_case("listrows")
                        {
                            let temp = HostObject::ListObject { name: table_name };
                            let collection =
                                get_member(state, &temp, &method_name.to_ascii_lowercase())?;
                            if args.is_empty() {
                                return Ok(collection);
                            }
                            let Some(ObjectRef::HostObject(collection_id)) =
                                collection_value_id(&collection)
                            else {
                                return Err(vba_error(424, "table collection handle is invalid"));
                            };
                            let prev = state.enter_dict_slot(collection_id);
                            let collection_object =
                                state.take_object(collection_id).ok_or_else(|| {
                                    state.leave_dict_slot(prev);
                                    vba_error(424, "table collection is missing")
                                })?;
                            let result = match &collection_object {
                                HostObject::Collection { kind, .. } => call_collection_method(
                                    state,
                                    &collection_object,
                                    *kind,
                                    None,
                                    &args[..1],
                                ),
                                _ => Err(vba_error(424, "table collection is invalid")),
                            };
                            state.leave_dict_slot(prev);
                            state.put_object(collection_id, collection_object);
                            return result;
                        }
                        Err(method_unsupported("ListObject", method_name))
                    } else {
                        Err(vba_error(
                            424,
                            format!("ListObject '{table_name}' has no default member"),
                        ))
                    }
                }
            }
        }
        HostObject::ListColumn { table, index } => {
            if let Some(method) = name {
                Err(method_unsupported("ListColumn", method))
            } else {
                let table = table.clone();
                let index = *index;
                get_list_column_member(state, &table, index, "name")
            }
        }
        HostObject::ListRow { table, index } => {
            if let Some(method) = name {
                Err(method_unsupported("ListRow", method))
            } else {
                let table = table.clone();
                let index = *index;
                get_list_row_member(state, &table, index, "index")
            }
        }
        HostObject::WorksheetFunction => call_worksheet_function(state, name, args),
        HostObject::Dictionary(dictionary) => call_dictionary(state, dictionary, name, args),
        HostObject::FileSystemObject => call_fso(state, name, args),
        HostObject::TextStream(stream) => call_text_stream(stream, name, args),
        HostObject::AdoStream(stream) => call_ado_stream(state, stream, name, args),
        HostObject::XmlHttp(http) => call_xmlhttp(state, http, name, args),
        HostObject::ClipboardObject => call_clipboard_object(state, name, args),
        HostObject::Form { name: form } => {
            let form = form.clone();
            call_form_method(state, &form, name, args)
        }
        HostObject::Validation { sheet, range } => {
            match name.map(str::to_ascii_lowercase).as_deref() {
                Some("delete") => {
                    state
                        .host
                        .delete_validation(sheet, *range)
                        .map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                Some(other) => Err(method_unsupported("Validation", other)),
                None => Err(vba_error(424, "Validation is not callable")),
            }
        }
        HostObject::FormatConditions { sheet, range } => {
            call_format_conditions_method(state, sheet, *range, name, args)
        }
        HostObject::FormatCondition {
            sheet,
            range,
            index,
        } => match name.map(str::to_ascii_lowercase).as_deref() {
            Some("delete") => {
                let mut rules = get_conditional_rules(state, sheet, *range)?;
                if *index == 0 || *index > rules.len() {
                    return Err(vba_error(9, "format condition index out of range"));
                }
                rules.remove(*index - 1);
                state
                    .host
                    .set_format_conditions(sheet, *range, &rules)
                    .map_err(host_error_vba)?;
                Ok(Value::Empty)
            }
            Some("modify") => {
                let bound = bind_args(
                    "FormatCondition.Modify",
                    &["Type", "Operator", "Formula1", "Formula2"],
                    2,
                    args,
                )?;
                let mut rule = get_conditional_rule(state, sheet, *range, *index)?;
                let rule_type = validate_validation_type(value_to_i64(
                    bound[0]
                        .as_ref()
                        .ok_or_else(|| vba_error(449, "Type is required"))?,
                )?)?;
                if rule_type != 1 && rule_type != 2 {
                    return Err(ObjectError::Unsupported {
                        code: "vba.object.format_condition_type_unsupported",
                        feature: "FormatCondition.Modify".to_string(),
                        detail: format!(
                            "conditional formatting type {rule_type} is not representable"
                        ),
                    });
                }
                rule.rule_type = rule_type;
                rule.color_scale_points = None;
                rule.operator = match bound[1].as_ref() {
                    Some(value) => Some(validate_validation_operator(value_to_i64(value)?)?),
                    None => rule.operator,
                };
                rule.formula1 = match bound[2].as_ref() {
                    Some(value) => Some(value_to_string(value)?),
                    None => rule.formula1,
                };
                rule.formula2 = match bound[3].as_ref() {
                    Some(value) => Some(value_to_string(value)?),
                    None => rule.formula2,
                };
                update_conditional_rule(state, sheet, *range, *index, &rule)?;
                Ok(Value::Empty)
            }
            Some(other) => Err(method_unsupported("FormatCondition", other)),
            None => Err(vba_error(424, "FormatCondition is not callable")),
        },
        HostObject::Comment { sheet, range } => {
            match name.map(str::to_ascii_lowercase).as_deref() {
                Some("delete") => {
                    state
                        .host
                        .delete_comment(sheet, range.top_left())
                        .map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                Some(other) => Err(method_unsupported("Comment", other)),
                None => Err(vba_error(424, "Comment is not callable")),
            }
        }
        HostObject::AutoFilter { sheet } => match name.map(str::to_ascii_lowercase).as_deref() {
            Some("filters") => collection_member_with_args(
                state,
                CollectionKind::Filters,
                Some(sheet.clone()),
                args,
            ),
            Some("showalldata") => {
                state
                    .host
                    .set_auto_filter(sheet, None)
                    .map_err(host_error_vba)?;
                Ok(Value::Empty)
            }
            Some(other) => Err(method_unsupported("AutoFilter", other)),
            None => Err(vba_error(424, "AutoFilter is not callable")),
        },
        HostObject::Windows => call_windows_method(state, name, args),
        HostObject::Window { index } => match name.map(str::to_ascii_lowercase).as_deref() {
            Some("activate") => Ok(Value::Bool(true)),
            Some("panes") => {
                if args.is_empty() {
                    let object = HostObject::Panes {
                        window_index: *index,
                    };
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(object),
                    ))))
                } else {
                    call_panes_method(state, *index, Some("item"), args)
                }
            }
            Some(other) => Err(method_unsupported("Window", other)),
            None => Err(vba_error(424, "Window is not callable")),
        },
        HostObject::Panes { window_index } => call_panes_method(state, *window_index, name, args),
        HostObject::Nodes {
            sheet,
            name: owner,
            index: None,
        } => super::nodes::call(state, sheet, owner, name, args),
        HostObject::ShapePaint(handle) => handle.call(state, name.unwrap_or("default"), args),
        HostObject::ShapeRange { sheet, names }
            if name.is_some_and(|s| s.eq_ignore_ascii_case("group")) =>
        {
            bind_args("Group", &[], 0, args)?;
            let group = state
                .host
                .group_shapes(sheet, names)
                .map_err(host_error_vba)?;
            Ok(shapes::shape(state, sheet, group))
        }
        HostObject::ShapeRange { sheet, names }
            if name.is_none_or(|s| s.eq_ignore_ascii_case("item")) =>
        {
            shapes::select(state, sheet, names, args, false)
        }
        HostObject::Hyperlink {
            sheet,
            name: anchor,
        } => super::hyperlinks::call(state, sheet, anchor.as_deref(), name, args),
        HostObject::Shapes { sheet } => call_shapes_method(state, sheet, name, args),
        HostObject::Shape {
            sheet,
            name: shape_name,
        } => {
            let sheet = sheet.clone();
            let shape_name = shape_name.clone();
            match name.map(str::to_ascii_lowercase).as_deref() {
                Some("delete") => {
                    state
                        .host
                        .delete_shape(&sheet, &shape_name)
                        .map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                Some("nodes") => super::nodes::call(state, &sheet, &shape_name, None, args),
                Some("groupitems") => {
                    let names = state
                        .host
                        .group_items(&sheet, &shape_name, false)
                        .map_err(host_error_vba)?;
                    shapes::select(state, &sheet, &names, args, false)
                }
                Some("ungroup") => {
                    bind_args("Ungroup", &[], 0, args)?;
                    let names = state
                        .host
                        .group_items(&sheet, &shape_name, true)
                        .map_err(host_error_vba)?;
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(HostObject::ShapeRange { sheet, names }),
                    ))))
                }
                Some(other) => Err(method_unsupported("Shape", other)),
                None => Err(vba_error(424, "Shape is not callable")),
            }
        }
        HostObject::ChartObjects { sheet } => {
            call_chart_objects_method(state, &sheet.clone(), name, args)
        }
        HostObject::Chart { sheet, name: chart }
            if name.is_some_and(|n| n.eq_ignore_ascii_case("refresh")) =>
        {
            super::drawing::refresh_chart(state, sheet, chart, args)
        }
        HostObject::Chart { sheet, name: chart }
            if name.is_some_and(|n| n.eq_ignore_ascii_case("setSourceData")) =>
        {
            set_chart_source(state, sheet, chart, args)
        }
        HostObject::ChartObject {
            sheet,
            name: chart_name,
        } => {
            let sheet = sheet.clone();
            let chart_name = chart_name.clone();
            match name.map(str::to_ascii_lowercase).as_deref() {
                Some("activate" | "select") => {
                    if !args.is_empty() {
                        return Err(vba_error(450, "Chart activation takes no arguments"));
                    }
                    let chart = get_chart_record(state, &sheet, &chart_name)?;
                    if !chart.visible {
                        return Err(vba_error(1004, "Cannot activate a hidden chart"));
                    }
                    state
                        .host
                        .set_active_sheet(&sheet)
                        .map_err(host_error_vba)?;
                    state.active_chart = Some(state.alloc(HostObject::Chart {
                        sheet,
                        name: chart.name,
                    }));
                    Ok(Value::Bool(true))
                }
                Some("delete") => {
                    state
                        .host
                        .delete_chart(&sheet, &chart_name)
                        .map_err(host_error_vba)?;
                    state.deselect_chart(&sheet, &chart_name);
                    Ok(Value::Empty)
                }
                Some(other) => Err(method_unsupported("ChartObject", other)),
                None => Err(vba_error(424, "ChartObject is not callable")),
            }
        }
        HostObject::DocumentProperties => call_document_properties_method(state, name, args),
        HostObject::Borders { sheet, range } => {
            match name.map(str::to_ascii_lowercase).as_deref() {
                None | Some("item") => {
                    let Some(value) = args.first().and_then(|arg| arg.value.as_ref()) else {
                        return Err(vba_error(449, "Borders.Item requires an edge constant"));
                    };
                    let edge = validate_border_edge(value_to_i64(value)?)?;
                    let object = HostObject::Border {
                        sheet: sheet.clone(),
                        range: *range,
                        edge,
                    };
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(object),
                    ))))
                }
                Some(other) => Err(method_unsupported("Borders", other)),
            }
        }
        HostObject::External { prog_id, .. } => Err(method_unsupported(
            "External",
            &format!("{prog_id}.{}", name.unwrap_or("default")),
        )),
        _ => Err(method_unsupported("object", name.unwrap_or("default"))),
    }
}

pub(super) fn arg_string(
    args: &[CallArg],
    method: &str,
    params: &[&str],
    index: usize,
) -> Result<String, ObjectError> {
    let bound = bind_args(method, params, index + 1, args)?;
    match bound.get(index).and_then(|value| value.as_ref()) {
        Some(value) => value_to_string(value),
        None => Err(ObjectError::Vba {
            number: error_number::ARGUMENT_NOT_OPTIONAL,
            description: format!("{method} requires argument '{}'", params[index]),
        }),
    }
}

/// Collects iterable items for `For Each` over host collections.
///
/// # Errors
///
/// Returns [`ObjectError`] when the host object is not iterable.
pub fn collect_items(
    state: &mut ObjectModelState,
    object: &HostObject,
) -> Result<Vec<Value>, ObjectError> {
    if let HostObject::OtherBook { book, slot } = object {
        return super::books::items(state, *book, *slot);
    }
    if let HostObject::SelectedSheets(names) = object {
        return Ok(names
            .iter()
            .map(|name| Value::Object(Some(state.alloc_worksheet(name))))
            .collect());
    }
    if let HostObject::SortFields { sheet } = object {
        return Ok(state
            .sorts
            .get(sheet)
            .map_or_else(Vec::new, sort::Settings::items));
    }
    if let HostObject::Shapes { sheet } | HostObject::ShapeRange { sheet, .. } = object {
        let names = if let HostObject::ShapeRange { names, .. } = object {
            names.clone()
        } else {
            shapes::names(state, sheet)?
        };
        check_size(names.len() as u64).map_err(host_error_vba)?;
        return Ok(names
            .into_iter()
            .map(|name| shapes::shape(state, sheet, name))
            .collect());
    }
    if let HostObject::Range(range) = object {
        ranges::check_areas(range)?;
        let mut items = Vec::new();
        for area in &range.areas {
            for (row, col) in ranges::coordinates(*area) {
                let addr = cell_from_row_col(i64::from(row), i64::from(col))?;
                let cell = RangeRef::single(teburu_core::CellRef::new(addr));
                items.push(Value::Object(Some(state.alloc_range(&range.sheet, cell))));
            }
        }
        return Ok(items);
    }
    let HostObject::Collection { kind, sheet, .. } = object else {
        return Err(ObjectError::unsupported(
            "For Each",
            "object is not iterable; only collection objects are supported",
        ));
    };
    if *kind == CollectionKind::Names {
        return Ok(names_in(state, sheet.as_deref())
            .map(|info| {
                let id = state.alloc(HostObject::Name {
                    name: info.name,
                    scope: info.scope_sheet,
                });
                Value::Object(Some(ObjectRef::HostObject(id)))
            })
            .collect());
    }
    if let Some(sheet) = sheet {
        match kind {
            CollectionKind::Comments => {
                let cells = state.host.comment_cells(sheet).map_err(host_error_vba)?;
                return Ok(cells
                    .into_iter()
                    .map(|addr| comment_object(state, sheet, addr))
                    .collect());
            }
            CollectionKind::Filters => {
                let columns = filter_info(state, sheet)?.range.col_count();
                return Ok((1..=columns)
                    .map(|field| filter_object(state, sheet, field as i32))
                    .collect());
            }
            _ => {}
        }
    }
    let length = collection_len(state, object)?;
    let mut items = Vec::with_capacity(length);
    for index in 1..=length {
        let value = collection_item(state, object, *kind, &Value::Long(index as i32))?;
        items.push(value);
    }
    Ok(items)
}

/// Writes to a default indexed member (`dict(key) = value`, `names(name).RefersTo = ...`).
///
/// # Errors
///
/// Returns [`ObjectError`] for unsupported indexed writes, including VBA
/// structural/collection writes that need missing host APIs.
pub fn set_default_indexed(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    args: &[CallArg],
    value: Value,
) -> Result<(), ObjectError> {
    match object {
        HostObject::Dictionary(dictionary) => {
            if args.len() != 1 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "Dictionary index assignment requires one key".to_string(),
                });
            }
            let key = value_to_string(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "Dictionary key omitted".to_string(),
            })?)?;
            if let Some(index) = state.dict_position(dictionary, &key) {
                dictionary.entries[index].1 = value;
            } else {
                if dictionary.entries.len() >= dictionary.max_entries {
                    return Err(ObjectError::Vba {
                        number: 7,
                        description: format!(
                            "Dictionary entry limit {} exceeded",
                            dictionary.max_entries
                        ),
                    });
                }
                let pos = dictionary.entries.len();
                dictionary.entries.push((key.clone(), value));
                state.dict_record_insert(dictionary, &key, pos);
            }
            Ok(())
        }
        HostObject::Range(range) => {
            if args.len() == 2 {
                let row =
                    value_to_i64(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "row omitted".to_string(),
                    })?)?;
                let col =
                    value_to_i64(args[1].value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "column omitted".to_string(),
                    })?)?;
                let primary = range.primary();
                let addr = cell_from_row_col(
                    i64::from(primary.top_left().row()) + row - 1,
                    i64::from(primary.top_left().col()) + col - 1,
                )?;
                let cell = RangeRef::single(teburu_core::CellRef::new(addr));
                return write_range_values(state, &range.sheet, cell, &value);
            }
            set_range_member(state, range, "value", &value)
        }
        HostObject::Worksheet { name } => {
            // `Sheets(name).Range(...) =` is not an indexed write; reject.
            Err(ObjectError::Vba {
                number: error_number::OBJECT_REQUIRED,
                description: format!("worksheet '{name}' does not support indexed assignment"),
            })
        }
        HostObject::Name { name, .. } => Err(ObjectError::Vba {
            number: error_number::OBJECT_REQUIRED,
            description: format!("Name '{name}' does not support indexed assignment"),
        }),
        HostObject::Form { name } => {
            let form = name.clone();
            if args.len() != 1 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "form control assignment requires one control name".to_string(),
                });
            }
            let control =
                value_to_string(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                    number: error_number::INVALID_CALL,
                    description: "control name omitted".to_string(),
                })?)?;
            let text = value_to_string(&value)?;
            if state
                .form(&form)
                .and_then(|definition| definition.spec.field(&control))
                .is_none()
            {
                return Err(ObjectError::Vba {
                    number: 9,
                    description: format!("form '{form}' has no control '{control}'"),
                });
            }
            state.form_state_mut(&form).values.insert(control, text);
            Ok(())
        }
        _ => Err(ObjectError::unsupported(
            "indexed assignment",
            "indexed/default-member assignment is not supported on this object",
        )),
    }
}
