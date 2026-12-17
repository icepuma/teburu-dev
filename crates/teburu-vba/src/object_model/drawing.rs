use super::{
    CallArg, ChartInfo, HostObject, ObjectError, ObjectModelState, ObjectRef, PaintHandle,
    ShapeInfo, Value, bind_args, host_error_vba, value_to_f64, value_to_i64, value_to_string,
    value_truthy, vba_error,
};

pub(super) fn get_shape_record(
    state: &ObjectModelState,
    sheet: &str,
    name: &str,
) -> Result<ShapeInfo, ObjectError> {
    state
        .host
        .shape(sheet, name)
        .map_err(host_error_vba)?
        .ok_or_else(|| vba_error(9, format!("shape '{name}' not found")))
}

pub(super) fn get_shape_member(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let shape = get_shape_record(state, sheet, name)?;
    match lower {
        "name" => Ok(Value::String(shape.name)),
        "type" => Ok(Value::Long(shape.shape_type)),
        "left" => Ok(Value::Double(shape.left)),
        "top" => Ok(Value::Double(shape.top)),
        "width" => Ok(Value::Double(shape.width)),
        "height" => Ok(Value::Double(shape.height)),
        "visible" => Ok(Value::Bool(shape.visible)),
        "zorderposition" => Ok(Value::Long(shape.z_order_position)),
        "alternativetext" => Ok(Value::String(shape.alternative_text)),
        "title" => Ok(Value::String(shape.title)),
        "text" => Ok(Value::String(shape.text)),
        "line" | "fill" => {
            let handle = PaintHandle::object(sheet, shape.name, lower == "line");
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(handle),
            ))))
        }
        "hyperlink" if shape.hyperlink.is_some() => {
            Ok(super::hyperlinks::handle(state, sheet, Some(shape.name)))
        }
        "hyperlink" => Err(vba_error(1004, "Missing hyperlink")),
        "nodes" if !shape.nodes.is_empty() => {
            Ok(super::nodes::handle(state, sheet, &shape.name, None))
        }
        "groupitems" => {
            let names = state
                .host
                .group_items(sheet, &shape.name, false)
                .map_err(host_error_vba)?;
            Ok(Value::Object(Some(ObjectRef::HostObject(state.alloc(
                HostObject::ShapeRange {
                    sheet: sheet.into(),
                    names,
                },
            )))))
        }
        "textframe" => {
            let object = HostObject::ShapeTextFrame {
                sheet: sheet.to_string(),
                name: shape.name,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Shape.{lower}"),
            "Shape member is not supported",
        )),
    }
}

pub(super) fn set_shape_member(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut shape = get_shape_record(state, sheet, name)?;
    match lower {
        "left" => shape.left = value_to_f64(value)?,
        "top" => shape.top = value_to_f64(value)?,
        "width" => shape.width = value_to_f64(value)?,
        "height" => shape.height = value_to_f64(value)?,
        "visible" => shape.visible = value_truthy(value)?,
        "alternativetext" => shape.alternative_text = value_to_string(value)?,
        "title" => shape.title = value_to_string(value)?,
        "text" => shape.text = value_to_string(value)?,
        "zorderposition" => {
            let z = value_to_i64(value)?;
            if !(1..=1_000_000).contains(&z) {
                return Err(vba_error(5, "ZOrderPosition out of range"));
            }
            shape.z_order_position = z as i32;
        }
        _ => {
            return Err(ObjectError::unsupported(
                format!("Shape.{lower}"),
                "Shape property is read-only or unsupported",
            ));
        }
    }
    if !shape.left.is_finite()
        || !shape.top.is_finite()
        || !shape.width.is_finite()
        || !shape.height.is_finite()
        || shape.width < 0.0
        || shape.height < 0.0
    {
        return Err(vba_error(
            5,
            "shape geometry must be finite and non-negative",
        ));
    }
    state
        .host
        .update_shape(sheet, &shape)
        .map_err(host_error_vba)
}

pub(super) fn get_chart_record(
    state: &ObjectModelState,
    sheet: &str,
    name: &str,
) -> Result<ChartInfo, ObjectError> {
    state
        .host
        .charts(sheet)
        .map_err(host_error_vba)?
        .into_iter()
        .find(|chart| chart.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| vba_error(9, format!("chart object '{name}' not found")))
}

// A leading text category axis is not a data series. Skip the corner
// when labels and series names meet. Empty sources retain their shape.
fn set_plot_direction(
    state: &ObjectModelState,
    chart: &mut ChartInfo,
    code: i64,
) -> Result<(), ObjectError> {
    use super::CellValue;
    chart.plot_by_rows = match code {
        1 => true,
        2 => false,
        _ => return Err(vba_error(5, "PlotBy must be xlRows or xlColumns")),
    };
    if let Some((sheet, range)) = &chart.source {
        let mut series = if chart.plot_by_rows {
            range.row_count()
        } else {
            range.col_count()
        };
        if series > 256 {
            return Err(vba_error(1004, "Too many chart series"));
        }
        if series > 1 {
            let values = state
                .host
                .range_values(sheet, *range)
                .map_err(host_error_vba)?;
            let mut labels = false;
            let mut numeric = false;
            let mut data = false;
            for (r, row) in values.iter().enumerate() {
                for (c, value) in row.iter().enumerate() {
                    let (axis, point) = if chart.plot_by_rows { (r, c) } else { (c, r) };
                    if axis == 0 && point != 0 {
                        labels |= matches!(value, CellValue::Text(s) if !s.is_empty());
                        numeric |= matches!(value, CellValue::Number(_));
                    } else if axis > 0 {
                        data |= matches!(value, CellValue::Number(_));
                    }
                }
            }
            if labels && !numeric && data {
                series -= 1;
            }
        }
        if series > 255 {
            return Err(vba_error(1004, "Too many chart series"));
        }
        chart.series_count = series as usize;
    }
    Ok(())
}

pub(super) fn set_chart_source(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args("SetSourceData", &["Source", "PlotBy"], 1, args)?;
    let Some(Value::Object(Some(ObjectRef::HostObject(id)))) = &bound[0] else {
        return Err(vba_error(13, "Source must be a Range"));
    };
    let Some(HostObject::Range(source)) = state.object(*id) else {
        return Err(vba_error(13, "Source must be a Range"));
    };
    let [range] = source.areas.as_slice() else {
        return Err(vba_error(1004, "Expected one chart source area"));
    };
    let direction = bound[1].as_ref().map(value_to_i64).transpose()?.unwrap_or(
        if range.row_count() < range.col_count() {
            1
        } else {
            2
        },
    );
    let mut chart = get_chart_record(state, sheet, name)?;
    chart.source = Some((source.sheet.clone(), *range));
    set_plot_direction(state, &mut chart, direction)?;
    state
        .host
        .update_chart(sheet, &chart)
        .map_err(host_error_vba)?;
    Ok(Value::Empty)
}

pub(super) fn refresh_chart(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    bind_args("Refresh", &[], 0, args)?;
    let mut chart = get_chart_record(state, sheet, name)?;
    let direction = if chart.plot_by_rows { 1 } else { 2 };
    set_plot_direction(state, &mut chart, direction)?;
    state
        .host
        .update_chart(sheet, &chart)
        .map_err(host_error_vba)?;
    Ok(Value::Empty)
}

pub(super) fn get_chart_member(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let chart = get_chart_record(state, sheet, name)?;
    match lower {
        "name" => Ok(Value::String(chart.name)),
        "plotby" => Ok(Value::Long(if chart.plot_by_rows { 1 } else { 2 })),
        "charttype" => Ok(Value::Long(chart.chart_type)),
        "hastitle" => Ok(Value::Bool(chart.has_title)),
        "title" => Ok(Value::String(chart.title.clone())),
        "charttitle" => {
            let object = HostObject::ChartTitle {
                sheet: sheet.to_string(),
                name: chart.name,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "left" => Ok(Value::Double(chart.left)),
        "top" => Ok(Value::Double(chart.top)),
        "width" => Ok(Value::Double(chart.width)),
        "height" => Ok(Value::Double(chart.height)),
        "visible" => Ok(Value::Bool(chart.visible)),
        "seriescollection" => Ok(Value::Long(chart.series_count as i32)),
        _ => Err(ObjectError::unsupported(
            format!("Chart.{lower}"),
            "Chart member is not supported",
        )),
    }
}

pub(super) fn set_chart_member(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut chart = get_chart_record(state, sheet, name)?;
    match lower {
        "plotby" => set_plot_direction(state, &mut chart, value_to_i64(value)?)?,
        "charttype" => {
            let chart_type = value_to_i64(value)?;
            chart.chart_type =
                i32::try_from(chart_type).map_err(|_| vba_error(5, "ChartType out of range"))?;
        }
        "hastitle" => chart.has_title = value_truthy(value)?,
        "title" | "charttitle" => {
            chart.title = value_to_string(value)?;
            chart.has_title = true;
        }
        "left" => chart.left = value_to_f64(value)?,
        "top" => chart.top = value_to_f64(value)?,
        "width" => chart.width = value_to_f64(value)?,
        "height" => chart.height = value_to_f64(value)?,
        "visible" => chart.visible = value_truthy(value)?,
        _ => {
            return Err(ObjectError::unsupported(
                format!("Chart.{lower}"),
                "Chart property is read-only or unsupported",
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
