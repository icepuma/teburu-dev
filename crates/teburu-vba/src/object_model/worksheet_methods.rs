use super::{
    CallArg, CellAddr, ChartInfo, ConditionalFormatRule, HostObject, ObjectError, ObjectModelState,
    ObjectRef, RangeRef, ShapeInfo, Value, auto_filter_pane_count, bind_args,
    document_property_names, get_conditional_rules, get_window_at, host_error_vba, shapes,
    validate_validation_operator, validate_validation_type, value_to_f64, value_to_i64,
    value_to_string, vba_error,
};

pub(super) fn method_unsupported(object: &str, name: &str) -> ObjectError {
    ObjectError::unsupported(
        format!("{object}.{name}"),
        "host-object member is not supported by the sandboxed bridge",
    )
}

pub(super) fn call_format_conditions_method(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let Some(value) = args.first().and_then(|arg| arg.value.as_ref()) else {
                return Err(vba_error(9, "FormatConditions.Item requires an index"));
            };
            let position = value_to_i64(value)?;
            if position < 1 {
                return Err(vba_error(9, "format condition index must be >= 1"));
            }
            let object = HostObject::FormatCondition {
                sheet: sheet.to_string(),
                range,
                index: position as usize,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some(method @ ("add" | "addcolorscale" | "adddatabar" | "addiconsetcondition")) => {
            let mut scale = None;
            let specialized = match method {
                "addcolorscale" => {
                    let params = bind_args(method, &["ColorScaleType"], 1, args)?;
                    let n = value_to_i64(
                        params[0]
                            .as_ref()
                            .ok_or_else(|| vba_error(449, "Missing scale type"))?,
                    )?;
                    if !matches!(n, 2 | 3) {
                        return Err(vba_error(5, "Expected two or three colors"));
                    }
                    scale = Some(n as u8);
                    Some(3)
                }
                "adddatabar" | "addiconsetcondition" => {
                    bind_args(method, &[], 0, args)?;
                    Some(if method == "adddatabar" { 4 } else { 6 })
                }
                _ => None,
            };
            let bound = if let Some(code) = specialized {
                vec![Some(Value::Long(code)), None, None, None]
            } else {
                bind_args(
                    "FormatConditions.Add",
                    &["Type", "Operator", "Formula1", "Formula2"],
                    1,
                    args,
                )?
            };
            let rule_type = validate_validation_type(value_to_i64(
                bound[0]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Type is required"))?,
            )?)?;
            let visual = matches!(rule_type, 3 | 4 | 6) && bound[1..].iter().all(Option::is_none);
            if rule_type != 1 && rule_type != 2 && !visual {
                return Err(ObjectError::Unsupported {
                    code: "vba.object.format_condition_type_unsupported",
                    feature: "FormatConditions.Add".to_string(),
                    detail: format!(
                        "conditional formatting type {rule_type} is not representable with these arguments"
                    ),
                });
            }
            let operator = match bound[1].as_ref() {
                Some(value) => Some(validate_validation_operator(value_to_i64(value)?)?),
                None if rule_type == 1 => Some(1),
                None => None,
            };
            let formula1 = match bound[2].as_ref() {
                Some(value) => Some(value_to_string(value)?),
                None if rule_type == 2 || visual => None,
                None => return Err(vba_error(5, "FormatConditions.Add requires Formula1")),
            };
            let formula2 = match bound[3].as_ref() {
                Some(value) => Some(value_to_string(value)?),
                None => None,
            };
            if rule_type == 2 && formula1.as_deref().is_none_or(str::is_empty) {
                return Err(vba_error(
                    5,
                    "expression format condition requires Formula1",
                ));
            }
            let mut rules = get_conditional_rules(state, sheet, range)?;
            if rules.len() >= 64 {
                return Err(vba_error(5, "conditional formatting rule limit exceeded"));
            }
            let priority = rules.iter().map(|rule| rule.priority).max().unwrap_or(0) + 1;
            rules.push(ConditionalFormatRule {
                rule_type,
                color_scale_points: if rule_type == 3 {
                    Some(scale.unwrap_or(3))
                } else {
                    None
                },
                operator,
                formula1,
                formula2,
                enabled: true,
                stop_if_true: false,
                priority,
                interior: None,
                font: None,
                number_format: None,
            });
            let index = rules.len();
            state
                .host
                .set_format_conditions(sheet, range, &rules)
                .map_err(host_error_vba)?;
            let object = HostObject::FormatCondition {
                sheet: sheet.to_string(),
                range,
                index,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some("delete") => {
            let position = if let Some(value) = args.first().and_then(|arg| arg.value.as_ref()) {
                value_to_i64(value)? as usize
            } else {
                state
                    .host
                    .set_format_conditions(sheet, range, &[])
                    .map_err(host_error_vba)?;
                return Ok(Value::Empty);
            };
            let mut rules = get_conditional_rules(state, sheet, range)?;
            if position == 0 || position > rules.len() {
                return Err(vba_error(9, "format condition index out of range"));
            }
            rules.remove(position - 1);
            state
                .host
                .set_format_conditions(sheet, range, &rules)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        Some(other) => Err(method_unsupported("FormatConditions", other)),
    }
}

pub(super) fn call_document_properties_method(
    state: &mut ObjectModelState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let Some(value) = args.first().and_then(|arg| arg.value.as_ref()) else {
                return Err(vba_error(
                    9,
                    "DocumentProperties.Item requires a name or index",
                ));
            };
            let names = document_property_names(state)?;
            let selected = match value {
                Value::String(text) => names
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(text))
                    .cloned()
                    .ok_or_else(|| vba_error(9, format!("document property '{text}' not found")))?,
                other => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > names.len() {
                        return Err(vba_error(9, "document property index out of range"));
                    }
                    names[position as usize - 1].clone()
                }
            };
            let object = HostObject::DocumentProperty { name: selected };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some(other) => Err(method_unsupported("DocumentProperties", other)),
    }
}

pub(super) fn call_windows_method(
    state: &mut ObjectModelState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let windows = state.host.windows().map_err(host_error_vba)?;
            let index = match args.first().and_then(|arg| arg.value.as_ref()) {
                None => 0usize,
                Some(Value::String(caption)) => windows
                    .iter()
                    .position(|w| w.caption.eq_ignore_ascii_case(caption))
                    .or_else(|| caption.parse::<usize>().ok()?.checked_sub(1))
                    .ok_or_else(|| vba_error(9, "unknown window"))?,
                Some(value) => {
                    let position = value_to_i64(value)?;
                    if position < 1 || position as usize > windows.len() {
                        return Err(vba_error(9, "window index out of range"));
                    }
                    position as usize - 1
                }
            };
            if index >= windows.len() {
                return Err(vba_error(9, "window index out of range"));
            }
            let object = HostObject::Window { index };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some(other) => Err(method_unsupported("Windows", other)),
    }
}

pub(super) fn call_panes_method(
    state: &mut ObjectModelState,
    window_index: usize,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let info = get_window_at(state, window_index)?;
            let count = auto_filter_pane_count(&info);
            let position = match args.first().and_then(|arg| arg.value.as_ref()) {
                None => 1,
                Some(value) => value_to_i64(value)?,
            };
            if position < 1 || position as usize > count {
                return Err(vba_error(9, "pane index out of range"));
            }
            let object = HostObject::Pane {
                window_index,
                index: position as usize - 1,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some(other) => Err(method_unsupported("Panes", other)),
    }
}

pub(super) fn call_shapes_method(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        method @ (None | Some("item" | "range")) => {
            let names = shapes::names(state, sheet)?;
            shapes::select(state, sheet, &names, args, method == Some("range"))
        }
        Some("addpolyline") => super::nodes::add(state, sheet, args),
        Some("addshape") => {
            let bound = bind_args(
                "Shapes.AddShape",
                &["Type", "Left", "Top", "Width", "Height"],
                5,
                args,
            )?;
            let shape_type = value_to_i64(
                bound[0]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Shape Type is required"))?,
            )?;
            if shape_type <= 0 {
                return Err(vba_error(5, "shape type must be positive"));
            }
            let left = value_to_f64(
                bound[1]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Left is required"))?,
            )?;
            let top = value_to_f64(
                bound[2]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Top is required"))?,
            )?;
            let width = value_to_f64(
                bound[3]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Width is required"))?,
            )?;
            let height = value_to_f64(
                bound[4]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Height is required"))?,
            )?;
            if !left.is_finite()
                || !top.is_finite()
                || !width.is_finite()
                || !height.is_finite()
                || width < 0.0
                || height < 0.0
            {
                return Err(vba_error(
                    5,
                    "shape geometry must be finite and non-negative",
                ));
            }
            let existing = state.host.shapes(sheet).map_err(host_error_vba)?;
            let mut counter = existing.len() + 1;
            let mut shape_name = format!("Shape{counter}");
            while state
                .host
                .shape(sheet, &shape_name)
                .map_err(host_error_vba)?
                .is_some()
            {
                counter += 1;
                shape_name = format!("Shape{counter}");
            }
            let mut shape = ShapeInfo::new(shape_name.clone(), shape_type as i32);
            shape.left = left;
            shape.top = top;
            shape.width = width;
            shape.height = height;
            shape.z_order_position = existing.len() as i32 + 1;
            state
                .host
                .add_shape(sheet, &shape)
                .map_err(host_error_vba)?;
            let object = HostObject::Shape {
                sheet: sheet.to_string(),
                name: shape_name,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some(other) => Err(method_unsupported("Shapes", other)),
    }
}

pub(super) fn call_chart_objects_method(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let charts = state.host.charts(sheet).map_err(host_error_vba)?;
            let selected = match args.first().and_then(|arg| arg.value.as_ref()) {
                Some(Value::String(text)) => charts
                    .iter()
                    .find(|chart| chart.name.eq_ignore_ascii_case(text))
                    .map(|chart| chart.name.clone())
                    .ok_or_else(|| vba_error(9, format!("chart object '{text}' not found")))?,
                Some(other) => {
                    let position = value_to_i64(other)?;
                    if position < 1 || position as usize > charts.len() {
                        return Err(vba_error(9, "chart object index out of range"));
                    }
                    charts[position as usize - 1].name.clone()
                }
                None => return Err(vba_error(9, "ChartObjects.Item requires a name or index")),
            };
            let object = HostObject::ChartObject {
                sheet: sheet.to_string(),
                name: selected,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some("add") => {
            let bound = bind_args(
                "ChartObjects.Add",
                &["Left", "Top", "Width", "Height"],
                4,
                args,
            )?;
            let left = value_to_f64(
                bound[0]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Left is required"))?,
            )?;
            let top = value_to_f64(
                bound[1]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Top is required"))?,
            )?;
            let width = value_to_f64(
                bound[2]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Width is required"))?,
            )?;
            let height = value_to_f64(
                bound[3]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Height is required"))?,
            )?;
            if !left.is_finite()
                || !top.is_finite()
                || !width.is_finite()
                || !height.is_finite()
                || width < 0.0
                || height < 0.0
            {
                return Err(vba_error(
                    5,
                    "chart geometry must be finite and non-negative",
                ));
            }
            let existing = state.host.charts(sheet).map_err(host_error_vba)?;
            let mut counter = existing.len() + 1;
            let mut chart_name = format!("Chart {counter}");
            while existing
                .iter()
                .any(|chart| chart.name.eq_ignore_ascii_case(&chart_name))
            {
                counter += 1;
                chart_name = format!("Chart {counter}");
            }
            let mut chart = ChartInfo::new(chart_name.clone());
            chart.left = left;
            chart.top = top;
            chart.width = width;
            chart.height = height;
            state
                .host
                .add_chart(sheet, &chart)
                .map_err(host_error_vba)?;
            let object = HostObject::ChartObject {
                sheet: sheet.to_string(),
                name: chart_name,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        Some(other) => Err(method_unsupported("ChartObjects", other)),
    }
}

pub(super) fn extract_sort_column(
    state: &ObjectModelState,
    value: &Value,
    sheet: &str,
    target_range: RangeRef,
) -> Result<u32, ObjectError> {
    let top_left = target_range.top_left();
    let cols = target_range.col_count();
    match value {
        Value::Object(Some(ObjectRef::HostObject(id))) => {
            let Some(HostObject::Range(range)) = state.object(*id) else {
                return Err(vba_error(
                    13,
                    "Sort key must be a Range, column index, or address",
                ));
            };
            let key_sheet = state
                .resolve_sheet(&range.sheet)
                .unwrap_or_else(|| range.sheet.clone());
            let target_sheet = state
                .resolve_sheet(sheet)
                .unwrap_or_else(|| sheet.to_string());
            if !key_sheet.eq_ignore_ascii_case(&target_sheet) {
                return Err(vba_error(5, "Sort key must be on the same worksheet"));
            }
            let key_range = range.primary();
            let key_col = key_range.top_left().col();
            if key_col < top_left.col() || key_col >= top_left.col() + cols {
                return Err(vba_error(5, "Sort key column is outside the sort range"));
            }
            Ok(key_col - top_left.col())
        }
        Value::String(text) => {
            let text = text.trim();
            let column = if let Ok(col_num) = text.parse::<u32>() {
                col_num
            } else {
                let reference = format!("{text}1");
                let addr = CellAddr::parse_a1(&reference)
                    .map_err(|_| vba_error(5, "invalid sort key column reference"))?;
                addr.col()
            };
            if column == 0 || column > cols {
                return Err(vba_error(5, "sort key column out of range"));
            }
            Ok(column - 1)
        }
        other => {
            let column = value_to_i64(other)?;
            if column < 1 || column as u32 > cols {
                return Err(vba_error(5, "sort key column out of range"));
            }
            Ok(column as u32 - 1)
        }
    }
}
