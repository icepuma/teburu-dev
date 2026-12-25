use super::{
    CollectionKind, FontFormat, HostError, HostObject, ObjectError, ObjectModelState, ObjectRef,
    TOTAL_FUNCTIONS, Value, VbaArray, VbaType, auto_filter_pane_count, collection_member_with_args,
    document_property_names, filter_member, find_name, find_table, get_ado_stream_member,
    get_application_member, get_border_member, get_chart_member, get_chart_record,
    get_collection_member, get_comment_member, get_conditional_rule, get_conditional_rules,
    get_font_member, get_form_member, get_interior_member, get_list_column_member,
    get_list_object_member, get_list_row_member, get_name_member, get_range_member,
    get_shape_member, get_shape_record, get_text_stream_member, get_validation_member,
    get_window_at, get_window_member, get_workbook_member, get_worksheet_member,
    get_xmlhttp_member, host_error_vba, method_unsupported, set_ado_stream_member,
    set_border_property, set_chart_member, set_comment_member, set_font_member, set_form_member,
    set_interior_member, set_range_member, set_shape_member, set_text_stream_member,
    set_validation_member, set_window_member, set_xmlhttp_member, sort, update_conditional_rule,
    validate_color_index, validate_font_size, validate_pattern, validate_underline,
    validate_validation_operator, value_to_f64, value_to_i64, value_to_string, value_truthy,
    vba_error, window_state,
};

/// Reads a property member (`obj.Name`).
#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
pub fn get_member(
    state: &mut ObjectModelState,
    object: &HostObject,
    name: &str,
) -> Result<Value, ObjectError> {
    let lower = name.to_ascii_lowercase();
    match object {
        HostObject::OtherBook { book, slot } => super::books::get(state, *book, *slot, &lower),
        HostObject::SelectedSheets(names) if lower == "count" => {
            Ok(Value::Long(names.len() as i32))
        }
        HostObject::SelectedSheets(_) => Err(method_unsupported("Worksheets", &lower)),
        HostObject::Sort { .. } | HostObject::SortFields { .. } | HostObject::SortField { .. } => {
            sort::call(state, object, &lower, &[])
        }
        HostObject::SearchFormat { replace, part } => {
            super::search_format::get(state, *replace, part, &lower)
        }
        HostObject::Application => get_application_member(state, &lower),
        HostObject::Workbook => get_workbook_member(state, &lower),
        HostObject::Worksheet { name: sheet } => get_worksheet_member(state, sheet, &lower),
        HostObject::Range(range) => get_range_member(state, range, &lower),
        HostObject::Collection { kind, .. } => get_collection_member(state, object, kind, &lower),
        HostObject::Name { name, scope } => get_name_member(state, name, scope.as_deref(), &lower),
        HostObject::ListObject { name: table } => get_list_object_member(state, table, &lower),
        HostObject::ListColumn { table, index } => {
            get_list_column_member(state, table, *index, &lower)
        }
        HostObject::ListRow { table, index } => get_list_row_member(state, table, *index, &lower),
        HostObject::WorksheetFunction => Err(ObjectError::unsupported(
            "WorksheetFunction",
            "WorksheetFunction is called as a method, not read as a property",
        )),
        HostObject::Dictionary(dictionary) => {
            if lower == "count" {
                return Ok(Value::Long(dictionary.entries.len() as i32));
            }
            if lower == "comparemode" {
                return Ok(Value::Long(dictionary.compare_mode));
            }
            if lower == "keys" {
                return Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                    VbaArray::from_elements(
                        dictionary
                            .entries
                            .iter()
                            .map(|(key, _)| Value::String(key.clone()))
                            .collect(),
                        VbaType::Variant,
                    ),
                ))));
            }
            if lower == "items" {
                return Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                    VbaArray::from_elements(
                        dictionary
                            .entries
                            .iter()
                            .map(|(_, value)| value.clone())
                            .collect(),
                        VbaType::Variant,
                    ),
                ))));
            }
            if let Some(index) = state.dict_position(dictionary, name) {
                return Ok(dictionary.entries[index].1.clone());
            }
            Err(ObjectError::Vba {
                number: 5,
                description: format!("Dictionary key '{name}' not found"),
            })
        }
        HostObject::FileSystemObject => Err(ObjectError::unsupported(
            "FileSystemObject",
            "FileSystemObject members are called as methods",
        )),
        HostObject::TextStream(stream) => get_text_stream_member(stream, &lower),
        HostObject::AdoStream(stream) => get_ado_stream_member(stream, &lower),
        HostObject::XmlHttp(http) => get_xmlhttp_member(http, &lower),
        HostObject::ClipboardObject => Err(ObjectError::unsupported(
            "Clipboard",
            "Clipboard members are called as methods",
        )),
        HostObject::Form { name: form } => get_form_member(state, form, name, &lower),
        HostObject::Interior { sheet, range } => get_interior_member(state, sheet, *range, &lower),
        HostObject::Font { sheet, range } => get_font_member(state, sheet, *range, &lower),
        HostObject::Borders { sheet, range } => {
            if lower == "count" {
                return Ok(Value::Long(8));
            }
            get_border_member(state, sheet, *range, 7, &lower)
        }
        HostObject::Border { sheet, range, edge } => {
            get_border_member(state, sheet, *range, *edge, &lower)
        }
        HostObject::Validation { sheet, range } => {
            get_validation_member(state, sheet, *range, &lower)
        }
        HostObject::FormatConditions { sheet, range } => match lower.as_str() {
            "count" => Ok(Value::Long(
                get_conditional_rules(state, sheet, *range)?.len() as i32,
            )),
            _ => Err(ObjectError::unsupported(
                format!("FormatConditions.{lower}"),
                "FormatConditions member is not supported",
            )),
        },
        HostObject::FormatCondition {
            sheet,
            range,
            index,
        } => {
            let rule = get_conditional_rule(state, sheet, *range, *index)?;
            match lower.as_str() {
                "type" => Ok(Value::Long(rule.rule_type)),
                "operator" => Ok(Value::Long(rule.operator.unwrap_or(0))),
                "formula1" => Ok(Value::String(rule.formula1.unwrap_or_default())),
                "formula2" => Ok(Value::String(rule.formula2.unwrap_or_default())),
                "enabled" => Ok(Value::Bool(rule.enabled)),
                "stopiftrue" => Ok(Value::Bool(rule.stop_if_true)),
                "priority" => Ok(Value::Long(rule.priority)),
                "numberformat" => Ok(Value::String(
                    rule.number_format.unwrap_or_else(|| "General".to_string()),
                )),
                "interior" => {
                    let object = HostObject::FormatConditionInterior {
                        sheet: sheet.clone(),
                        range: *range,
                        index: *index,
                    };
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(object),
                    ))))
                }
                "font" => {
                    let object = HostObject::FormatConditionFont {
                        sheet: sheet.clone(),
                        range: *range,
                        index: *index,
                    };
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(object),
                    ))))
                }
                _ => Err(ObjectError::unsupported(
                    format!("FormatCondition.{lower}"),
                    "FormatCondition member is not supported",
                )),
            }
        }
        HostObject::FormatConditionInterior {
            sheet,
            range,
            index,
        } => {
            let rule = get_conditional_rule(state, sheet, *range, *index)?;
            let format = rule.interior.unwrap_or_default();
            match lower.as_str() {
                "color" => Ok(Value::Long(format.color.unwrap_or(0))),
                "colorindex" => Ok(Value::Long(format.color_index.unwrap_or(-4142))),
                "pattern" => Ok(Value::Long(format.pattern.unwrap_or(-4142))),
                "patterncolorindex" => Ok(Value::Long(format.pattern_color_index.unwrap_or(-4142))),
                _ => Err(ObjectError::unsupported(
                    format!("FormatCondition.Interior.{lower}"),
                    "FormatCondition interior member is not supported",
                )),
            }
        }
        HostObject::FormatConditionFont {
            sheet,
            range,
            index,
        } => {
            let rule = get_conditional_rule(state, sheet, *range, *index)?;
            let format = rule.font.unwrap_or_else(FontFormat::default_style);
            match lower.as_str() {
                "bold" => Ok(Value::Bool(format.bold.unwrap_or(false))),
                "italic" => Ok(Value::Bool(format.italic.unwrap_or(false))),
                "underline" => Ok(Value::Long(format.underline.unwrap_or(-4142))),
                "strikethrough" => Ok(Value::Bool(format.strikethrough.unwrap_or(false))),
                "color" => Ok(Value::Long(format.color.unwrap_or(0))),
                "colorindex" => Ok(Value::Long(format.color_index.unwrap_or(-4105))),
                "name" => Ok(Value::String(
                    format.name.unwrap_or_else(|| "Calibri".to_string()),
                )),
                "size" => Ok(Value::Double(format.size.unwrap_or(11.0))),
                _ => Err(ObjectError::unsupported(
                    format!("FormatCondition.Font.{lower}"),
                    "FormatCondition font member is not supported",
                )),
            }
        }
        HostObject::Comment { sheet, range } => get_comment_member(state, sheet, *range, &lower),
        HostObject::Filter { sheet, field } => filter_member(state, sheet, *field, &lower),
        HostObject::AutoFilter { sheet } => match lower.as_str() {
            "filters" => collection_member_with_args(
                state,
                CollectionKind::Filters,
                Some(sheet.clone()),
                &[],
            ),
            "range" => {
                let Some(filter) = state.host.auto_filter(sheet).map_err(host_error_vba)? else {
                    return Ok(Value::Object(None));
                };
                Ok(Value::Object(Some(state.alloc_range(sheet, filter.range))))
            }
            _ => Err(ObjectError::unsupported(
                format!("AutoFilter.{lower}"),
                "AutoFilter member is not supported",
            )),
        },
        HostObject::Windows => match lower.as_str() {
            "count" => Ok(Value::Long(
                state.host.windows().map_err(host_error_vba)?.len() as i32,
            )),
            _ => Err(ObjectError::unsupported(
                format!("Windows.{lower}"),
                "Windows member is not supported",
            )),
        },
        HostObject::Window { index } => get_window_member(state, *index, &lower),
        HostObject::Panes { window_index } => match lower.as_str() {
            "count" => {
                let info = get_window_at(state, *window_index)?;
                Ok(Value::Long(auto_filter_pane_count(&info) as i32))
            }
            _ => Err(ObjectError::unsupported(
                format!("Panes.{lower}"),
                "Panes member is not supported",
            )),
        },
        HostObject::Pane {
            window_index,
            index,
        } => {
            let info = get_window_at(state, *window_index)?;
            match lower.as_str() {
                "scrollrow" => Ok(Value::Long(
                    if *index == 0 { info.scroll_row } else { 1 } as i32
                )),
                "scrollcolumn" => Ok(Value::Long(
                    if *index == 0 { info.scroll_column } else { 1 } as i32,
                )),
                "visible" => Ok(Value::Bool(*index < auto_filter_pane_count(&info))),
                _ => Err(ObjectError::unsupported(
                    format!("Pane.{lower}"),
                    "Pane member is not supported",
                )),
            }
        }
        HostObject::Nodes { sheet, name, index } => {
            super::nodes::get(state, sheet, name, *index, &lower)
        }
        HostObject::ShapePaint(handle) => handle.get(state, &lower),
        HostObject::ShapeRange { names, .. } => match lower.as_str() {
            "count" => Ok(Value::Long(names.len() as i32)),
            _ => Err(method_unsupported("ShapeRange", &lower)),
        },
        HostObject::Shapes { sheet } => match lower.as_str() {
            "count" => Ok(Value::Long(
                state.host.shapes(sheet).map_err(host_error_vba)?.len() as i32,
            )),
            _ => Err(ObjectError::unsupported(
                format!("Shapes.{lower}"),
                "Shapes member is not supported",
            )),
        },
        HostObject::Shape { sheet, name } => get_shape_member(state, sheet, name, &lower),
        HostObject::Hyperlink { sheet, name } => {
            super::hyperlinks::get(state, sheet, name.as_deref(), &lower)
        }
        HostObject::ShapeTextFrame { sheet, name } => {
            let shape = get_shape_record(state, sheet, name)?;
            match lower.as_str() {
                "text" => Ok(Value::String(shape.text)),
                "characters" => {
                    let object = HostObject::ShapeTextFrame {
                        sheet: sheet.clone(),
                        name: name.clone(),
                    };
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(object),
                    ))))
                }
                _ => Err(ObjectError::unsupported(
                    format!("TextFrame.{lower}"),
                    "TextFrame member is not supported",
                )),
            }
        }
        HostObject::ChartObjects { sheet } => match lower.as_str() {
            "count" => Ok(Value::Long(
                state.host.charts(sheet).map_err(host_error_vba)?.len() as i32,
            )),
            _ => Err(ObjectError::unsupported(
                format!("ChartObjects.{lower}"),
                "ChartObjects member is not supported",
            )),
        },
        HostObject::ChartObject { sheet, name } => {
            let chart = get_chart_record(state, sheet, name)?;
            match lower.as_str() {
                "name" => Ok(Value::String(chart.name)),
                "left" => Ok(Value::Double(chart.left)),
                "top" => Ok(Value::Double(chart.top)),
                "width" => Ok(Value::Double(chart.width)),
                "height" => Ok(Value::Double(chart.height)),
                "visible" => Ok(Value::Bool(chart.visible)),
                "chart" => {
                    let object = HostObject::Chart {
                        sheet: sheet.clone(),
                        name: name.clone(),
                    };
                    Ok(Value::Object(Some(ObjectRef::HostObject(
                        state.alloc(object),
                    ))))
                }
                _ => Err(ObjectError::unsupported(
                    format!("ChartObject.{lower}"),
                    "ChartObject member is not supported",
                )),
            }
        }
        HostObject::Chart { sheet, name } => get_chart_member(state, sheet, name, &lower),
        HostObject::ChartTitle { sheet, name } => {
            let chart = get_chart_record(state, sheet, name)?;
            match lower.as_str() {
                "text" | "caption" => Ok(Value::String(chart.title)),
                _ => Err(ObjectError::unsupported(
                    format!("ChartTitle.{lower}"),
                    "ChartTitle member is not supported",
                )),
            }
        }
        HostObject::DocumentProperties => match lower.as_str() {
            "count" => Ok(Value::Long(document_property_names(state)?.len() as i32)),
            _ => Err(ObjectError::unsupported(
                format!("DocumentProperties.{lower}"),
                "DocumentProperties member is not supported",
            )),
        },
        HostObject::DocumentProperty { name } => {
            let properties = state.host.document_properties().map_err(host_error_vba)?;
            let Some((canonical, value)) = properties
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
            else {
                return Err(vba_error(
                    9,
                    format!("document property '{name}' not found"),
                ));
            };
            match lower.as_str() {
                "name" => Ok(Value::String(canonical.clone())),
                "value" => Ok(Value::String(value.clone())),
                _ => Err(ObjectError::unsupported(
                    format!("DocumentProperty.{lower}"),
                    "DocumentProperty member is not supported",
                )),
            }
        }
        HostObject::External {
            prog_id,
            handle,
            properties,
        } => {
            let _ = (state, handle);
            if lower == "progid" {
                return Ok(Value::String(prog_id.clone()));
            }
            if lower == "handle" {
                return Ok(Value::String(handle.clone()));
            }
            properties
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| Value::String(value.clone()))
                .ok_or_else(|| {
                    ObjectError::unsupported(
                        format!("{prog_id}.{name}"),
                        "external host object has no such property",
                    )
                })
        }
    }
}

/// Sets a property member (`obj.Name = value`, `Set obj.Name = value`).
#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
pub fn set_member(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    name: &str,
    value: Value,
) -> Result<(), ObjectError> {
    let lower = name.to_ascii_lowercase();
    match object {
        HostObject::OtherBook { book, slot } => {
            super::books::set(state, *book, *slot, &lower, value)
        }
        HostObject::SelectedSheets(_) => Err(method_unsupported("Worksheets", &lower)),
        HostObject::Sort { .. } | HostObject::SortFields { .. } | HostObject::SortField { .. } => {
            sort::set(state, object, &lower, &value)
        }
        HostObject::SearchFormat { replace, part } => {
            state.formats[usize::from(*replace)].set(part, &lower, &value)
        }
        HostObject::Application => match lower.as_str() {
            "enablecancelkey" if state.services.cancel_mode.is_some() => {
                let mode = super::value_to_i64(&value)?;
                if !(0..=2).contains(&mode) {
                    return Err(super::vba_error(5, "Invalid cancel mode"));
                }
                state.services.cancel_mode = Some(mode as i32);
                Ok(())
            }
            "enableevents" => {
                let flag = value_truthy(&value)?;
                state.set_events_enabled(flag);
                Ok(())
            }
            "visible" => {
                state.visible = value_truthy(&value)?;
                Ok(())
            }
            "windowstate" => {
                state.window_state = window_state(&value)?;
                Ok(())
            }
            "screenupdating" => {
                state.app.screen_updating = value_truthy(&value)?;
                Ok(())
            }
            "displayalerts" => {
                state.app.display_alerts = value_truthy(&value)?;
                Ok(())
            }
            "interactive" => {
                state.app.interactive = value_truthy(&value)?;
                Ok(())
            }
            "statusbar" => {
                state.app.status_bar = value_to_string(&value)?;
                Ok(())
            }
            "calculation" => {
                let mode = match value {
                    Value::String(text) => text.to_ascii_lowercase(),
                    other => match value_to_i64(&other)? {
                        -4105 | 0 => "automatic".to_string(),
                        -4135 | 1 => "manual".to_string(),
                        2 => "automatic_except_tables".to_string(),
                        _ => {
                            return Err(ObjectError::Vba {
                                number: 5,
                                description: "invalid Calculation mode".to_string(),
                            });
                        }
                    },
                };
                state
                    .host
                    .set_calculation_mode(&mode)
                    .map_err(host_error_vba)
            }
            _ => Err(ObjectError::unsupported(
                format!("Application.{name}"),
                "property is read-only or unsupported by the deterministic host",
            )),
        },
        HostObject::Workbook => Err(ObjectError::unsupported(
            format!("Workbook.{name}"),
            "workbook property is read-only or unsupported in this bridge",
        )),
        HostObject::Worksheet { name: sheet } => {
            let resolved = state
                .resolve_sheet(sheet)
                .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet.clone())))?;
            match lower.as_str() {
                "name" => {
                    let new_name = value_to_string(&value)?;
                    if new_name.trim().is_empty() {
                        return Err(ObjectError::Vba {
                            number: 1004,
                            description: "worksheet name cannot be empty".to_string(),
                        });
                    }
                    if state.host.local_edits().is_some() {
                        super::memory::edits::rename(state, &resolved, &new_name)?;
                        *sheet = new_name;
                        return Ok(());
                    }
                    Err(ObjectError::unsupported(
                        "Worksheet.Name",
                        format!(
                            "renaming worksheet '{sheet}' is a structural edit unsupported until F3"
                        ),
                    ))
                }
                "visible" => {
                    let code = match &value {
                        Value::Bool(true) | Value::Empty | Value::Missing => -1,
                        Value::Bool(false) => 0,
                        other => value_to_i64(other)?,
                    };
                    let visibility = match code {
                        -1 | 1 => "visible",
                        0 => "hidden",
                        2 => "very_hidden",
                        _ => {
                            return Err(vba_error(
                                5,
                                "Worksheet.Visible must be xlSheetVisible (-1), xlSheetHidden (0), or xlSheetVeryHidden (2)",
                            ));
                        }
                    };
                    state
                        .host
                        .set_sheet_visibility(&resolved, visibility)
                        .map_err(host_error_vba)
                }
                "tabcolor" => {
                    let color = match &value {
                        Value::Empty | Value::Missing => None,
                        other => {
                            let number = value_to_i64(other)?;
                            if number == -4142 {
                                None
                            } else {
                                Some(
                                    i32::try_from(number)
                                        .map_err(|_| vba_error(5, "tab color out of range"))?,
                                )
                            }
                        }
                    };
                    state
                        .host
                        .set_sheet_tab_color(&resolved, color)
                        .map_err(host_error_vba)
                }
                "displayrighttoleft" => {
                    let flag = value_truthy(&value)?;
                    state
                        .host
                        .set_sheet_right_to_left(&resolved, flag)
                        .map_err(host_error_vba)
                }
                _ => Err(ObjectError::unsupported(
                    format!("Worksheet.{name}"),
                    "worksheet property is read-only or unsupported",
                )),
            }
        }
        HostObject::Range(range) => set_range_member(state, range, &lower, &value),
        HostObject::Name { name, scope } => {
            let mut info = find_name(state, name, scope.as_deref())?;
            match lower.as_str() {
                "refers_to" | "refersto" | "value" => info.refers_to = value_to_string(&value)?,
                "visible" => info.hidden = !value_truthy(&value)?,
                _ => {
                    return Err(ObjectError::unsupported(
                        format!("Name.{lower}"),
                        "name property is read-only or unsupported",
                    ));
                }
            }
            state
                .host
                .define_name_full(
                    &info.name,
                    &info.refers_to,
                    info.scope_sheet.as_deref(),
                    info.hidden,
                )
                .map_err(host_error_vba)
        }
        HostObject::ListColumn { table, index } if lower == "totalscalculation" => {
            let mut info = find_table(state, table)?;
            let column = info
                .columns
                .get_mut(index.wrapping_sub(1))
                .ok_or_else(|| vba_error(9, "table column no longer exists"))?;
            let code = value_to_i64(&value)?;
            let function = usize::try_from(code)
                .ok()
                .and_then(|i| TOTAL_FUNCTIONS.get(i))
                .ok_or_else(|| vba_error(1004, "invalid TotalsCalculation"))?;
            column.totals_function = (code != 0).then(|| (*function).to_owned());
            state.host.update_table(&info).map_err(host_error_vba)
        }
        HostObject::ListObject { name: table } => {
            let mut info = find_table(state, table)?;
            match lower.as_str() {
                "name" => {
                    let new_name = value_to_string(&value)?;
                    if new_name.trim().is_empty() || new_name.len() > 255 {
                        return Err(vba_error(5, "table name must be 1..=255 characters"));
                    }
                    state
                        .host
                        .rename_table(table, &new_name)
                        .map_err(host_error_vba)?;
                    *table = new_name;
                    Ok(())
                }
                "showheader" => {
                    info.has_header = value_truthy(&value)?;
                    state.host.update_table(&info).map_err(host_error_vba)
                }
                "showtotals" => {
                    let flag = value_truthy(&value)?;
                    if flag && info.range.row_count() < 2 {
                        return Err(vba_error(5, "table range is too small for a totals row"));
                    }
                    info.has_totals = flag;
                    state.host.update_table(&info).map_err(host_error_vba)
                }
                _ => Err(ObjectError::unsupported(
                    format!("ListObject.{name}"),
                    "table property is read-only or unsupported",
                )),
            }
        }
        HostObject::Dictionary(dictionary) => {
            if lower == "comparemode" {
                let mode = value_to_i64(&value)?;
                if mode != 0 && mode != 1 {
                    return Err(ObjectError::Vba {
                        number: 5,
                        description: "Dictionary.CompareMode must be 0 (binary) or 1 (text)"
                            .to_string(),
                    });
                }
                dictionary.compare_mode = mode as i32;
                state.dict_invalidate();
                return Ok(());
            }
            let key = name.to_string();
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
        HostObject::AdoStream(stream) => set_ado_stream_member(stream, &lower, &value),
        HostObject::XmlHttp(http) => set_xmlhttp_member(http, &lower, &value),
        HostObject::TextStream(stream) => set_text_stream_member(stream, &lower, &value),
        HostObject::Form { name: form } => {
            let form = form.clone();
            let control = name.to_string();
            set_form_member(state, &form, &control, &value)
        }
        HostObject::Interior { sheet, range } => {
            set_interior_member(state, sheet, *range, &lower, &value)
        }
        HostObject::Font { sheet, range } => set_font_member(state, sheet, *range, &lower, &value),
        HostObject::Borders { sheet, range } => {
            let edges = [7, 8, 9, 10, 11, 12];
            set_border_property(state, sheet, *range, &edges, &lower, &value)
        }
        HostObject::Border { sheet, range, edge } => {
            set_border_property(state, sheet, *range, &[*edge], &lower, &value)
        }
        HostObject::Validation { sheet, range } => {
            set_validation_member(state, sheet, *range, &lower, &value)
        }
        HostObject::FormatCondition {
            sheet,
            range,
            index,
        } => {
            let mut rule = get_conditional_rule(state, sheet, *range, *index)?;
            match lower.as_str() {
                "operator" => {
                    rule.operator = Some(validate_validation_operator(value_to_i64(&value)?)?);
                }
                "formula1" => rule.formula1 = Some(value_to_string(&value)?),
                "formula2" => rule.formula2 = Some(value_to_string(&value)?),
                "enabled" => rule.enabled = value_truthy(&value)?,
                "stopiftrue" => rule.stop_if_true = value_truthy(&value)?,
                "priority" => {
                    let priority = value_to_i64(&value)?;
                    if !(1..=1_000_000).contains(&priority) {
                        return Err(vba_error(5, "Priority must be >= 1"));
                    }
                    rule.priority = priority as i32;
                }
                "numberformat" => {
                    let text = value_to_string(&value)?;
                    if text.is_empty() || text.len() > 255 || text.contains('\0') {
                        return Err(vba_error(5, "number format must be 1..=255 characters"));
                    }
                    rule.number_format = Some(text);
                }
                _ => {
                    return Err(ObjectError::unsupported(
                        format!("FormatCondition.{lower}"),
                        "FormatCondition property is read-only or unsupported",
                    ));
                }
            }
            update_conditional_rule(state, sheet, *range, *index, &rule)
        }
        HostObject::FormatConditionInterior {
            sheet,
            range,
            index,
        } => {
            let mut rule = get_conditional_rule(state, sheet, *range, *index)?;
            let mut format = rule.interior.unwrap_or_default();
            match lower.as_str() {
                "color" => {
                    format.color = Some(
                        i32::try_from(value_to_i64(&value)?)
                            .map_err(|_| vba_error(5, "color out of range"))?,
                    );
                }
                "colorindex" => {
                    format.color_index = Some(validate_color_index(value_to_i64(&value)?)?);
                }
                "pattern" => format.pattern = Some(validate_pattern(value_to_i64(&value)?)?),
                "patterncolorindex" => {
                    format.pattern_color_index = Some(validate_color_index(value_to_i64(&value)?)?);
                }
                _ => {
                    return Err(ObjectError::unsupported(
                        format!("FormatCondition.Interior.{lower}"),
                        "FormatCondition interior property is read-only or unsupported",
                    ));
                }
            }
            rule.interior = Some(format);
            update_conditional_rule(state, sheet, *range, *index, &rule)
        }
        HostObject::FormatConditionFont {
            sheet,
            range,
            index,
        } => {
            let mut rule = get_conditional_rule(state, sheet, *range, *index)?;
            let mut format = rule.font.unwrap_or_else(FontFormat::default_style);
            match lower.as_str() {
                "bold" => format.bold = Some(value_truthy(&value)?),
                "italic" => format.italic = Some(value_truthy(&value)?),
                "underline" => {
                    format.underline = Some(validate_underline(value_to_i64(&value)?)?);
                }
                "strikethrough" => format.strikethrough = Some(value_truthy(&value)?),
                "color" => {
                    format.color = Some(
                        i32::try_from(value_to_i64(&value)?)
                            .map_err(|_| vba_error(5, "color out of range"))?,
                    );
                }
                "colorindex" => {
                    format.color_index = Some(validate_color_index(value_to_i64(&value)?)?);
                }
                "name" => {
                    let text = value_to_string(&value)?;
                    if text.trim().is_empty() || text.len() > 255 {
                        return Err(vba_error(5, "font name must be non-empty"));
                    }
                    format.name = Some(text);
                }
                "size" => format.size = Some(validate_font_size(value_to_f64(&value)?)?),
                _ => {
                    return Err(ObjectError::unsupported(
                        format!("FormatCondition.Font.{lower}"),
                        "FormatCondition font property is read-only or unsupported",
                    ));
                }
            }
            rule.font = Some(format);
            update_conditional_rule(state, sheet, *range, *index, &rule)
        }
        HostObject::Comment { sheet, range } => {
            set_comment_member(state, sheet, *range, &lower, &value)
        }
        HostObject::Window { index } => set_window_member(state, *index, &lower, &value),
        HostObject::Shape { sheet, name } => {
            set_shape_member(state, sheet, &name.clone(), &lower, &value)
        }
        HostObject::ShapePaint(handle) => handle.set(state, &lower, &value),
        HostObject::Hyperlink { sheet, name } => {
            super::hyperlinks::set(state, sheet, name.as_deref(), &lower, &value)
        }
        HostObject::ShapeTextFrame { sheet, name } => match lower.as_str() {
            "text" => {
                let mut shape = get_shape_record(state, sheet, name)?;
                shape.text = value_to_string(&value)?;
                state
                    .host
                    .update_shape(sheet, &shape)
                    .map_err(host_error_vba)
            }
            _ => Err(ObjectError::unsupported(
                format!("TextFrame.{lower}"),
                "TextFrame property is read-only or unsupported",
            )),
        },
        HostObject::ChartObject { sheet, name } => {
            let mut chart = get_chart_record(state, sheet, name)?;
            match lower.as_str() {
                "left" => chart.left = value_to_f64(&value)?,
                "top" => chart.top = value_to_f64(&value)?,
                "width" => chart.width = value_to_f64(&value)?,
                "height" => chart.height = value_to_f64(&value)?,
                "visible" => chart.visible = value_truthy(&value)?,
                _ => {
                    return Err(ObjectError::unsupported(
                        format!("ChartObject.{lower}"),
                        "ChartObject property is read-only or unsupported",
                    ));
                }
            }
            if !chart.left.is_finite()
                || !chart.top.is_finite()
                || !chart.width.is_finite()
                || !chart.height.is_finite()
                || chart.width < 0.0
                || chart.height < 0.0
            {
                return Err(vba_error(
                    5,
                    "chart geometry must be finite and non-negative",
                ));
            }
            state
                .host
                .update_chart(sheet, &chart)
                .map_err(host_error_vba)?;
            if !chart.visible {
                state.deselect_chart(sheet, name);
            }
            Ok(())
        }
        HostObject::Chart { sheet, name } => set_chart_member(state, sheet, name, &lower, &value),
        HostObject::ChartTitle { sheet, name } => match lower.as_str() {
            "text" | "caption" => {
                let mut chart = get_chart_record(state, sheet, name)?;
                chart.title = value_to_string(&value)?;
                chart.has_title = true;
                state
                    .host
                    .update_chart(sheet, &chart)
                    .map_err(host_error_vba)
            }
            _ => Err(ObjectError::unsupported(
                format!("ChartTitle.{lower}"),
                "ChartTitle property is read-only or unsupported",
            )),
        },
        HostObject::DocumentProperty { name } => match lower.as_str() {
            "value" => {
                let value = value_to_string(&value)?;
                state
                    .host
                    .set_document_property(name, &value)
                    .map_err(host_error_vba)
            }
            _ => Err(ObjectError::unsupported(
                format!("DocumentProperty.{lower}"),
                "DocumentProperty property is read-only or unsupported",
            )),
        },
        HostObject::External {
            prog_id,
            properties,
            ..
        } => {
            let _ = prog_id;
            let text = value_to_string(&value)?;
            if let Some((_, slot)) = properties
                .iter_mut()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                *slot = text;
            } else {
                properties.insert(name.to_string(), text);
            }
            Ok(())
        }
        HostObject::FileSystemObject
        | HostObject::ClipboardObject
        | HostObject::WorksheetFunction => Err(ObjectError::unsupported(
            "object",
            "property assignment is not supported on this host object",
        )),
        HostObject::Collection { .. }
        | HostObject::ListColumn { .. }
        | HostObject::ListRow { .. }
        | HostObject::Filter { .. }
        | HostObject::AutoFilter { .. }
        | HostObject::FormatConditions { .. }
        | HostObject::Windows
        | HostObject::Panes { .. }
        | HostObject::Pane { .. }
        | HostObject::Nodes { .. }
        | HostObject::ShapeRange { .. }
        | HostObject::Shapes { .. }
        | HostObject::ChartObjects { .. }
        | HostObject::DocumentProperties => Err(ObjectError::unsupported(
            "object",
            "property is read-only or unsupported",
        )),
    }
}
