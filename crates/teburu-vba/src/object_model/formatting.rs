use super::{
    FontFormat, ObjectError, ObjectModelState, RangeRef, Value, host_error_vba, value_to_f64,
    value_to_i64, value_to_string, value_truthy, vba_error,
};

pub(super) fn validate_color_index(value: i64) -> Result<i32, ObjectError> {
    if value == -4142 || value == -4105 || (1..=56).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(
            5,
            "color index must be 1..=56, xlColorIndexNone (-4142), or xlColorIndexAutomatic (-4105)",
        ))
    }
}

pub(super) fn validate_pattern(value: i64) -> Result<i32, ObjectError> {
    if matches!(value, -4142 | -4105 | -4124 | -4125 | -4126) || (1..=18).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(5, "interior pattern must be -4142 or 1..=18"))
    }
}

pub(super) fn validate_border_edge(value: i64) -> Result<i32, ObjectError> {
    if (5..=12).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(
            5,
            "border edge must be xlDiagonalDown (5), xlDiagonalUp (6), xlEdgeLeft..Right (7..10), or xlInsideVertical/Horizontal (11..12)",
        ))
    }
}

pub(super) fn validate_border_line_style(value: i64) -> Result<i32, ObjectError> {
    if value == -4142 || (1..=13).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(
            5,
            "border LineStyle must be xlNone (-4142) or 1..=13",
        ))
    }
}

pub(super) fn validate_border_weight(value: i64) -> Result<i32, ObjectError> {
    if value == -4138 || (1..=4).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(5, "border Weight must be 1..=4"))
    }
}

pub(super) fn validate_underline(value: i64) -> Result<i32, ObjectError> {
    match value {
        0 => Ok(-4142),
        -4142 | 2 | -4119 | 4 | 5 => Ok(value as i32),
        _ => Err(vba_error(
            5,
            "underline style must be -4142, 2, -4119, 4, or 5",
        )),
    }
}

pub(super) fn validate_font_size(value: f64) -> Result<f64, ObjectError> {
    if value.is_finite() && value > 0.0 && value <= 409.0 {
        Ok(value)
    } else {
        Err(vba_error(5, "font size must be finite and in (0, 409]"))
    }
}

pub(super) fn validate_validation_type(value: i64) -> Result<i32, ObjectError> {
    if (0..=7).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(5, "validation type must be 0..=7"))
    }
}

pub(super) fn validate_validation_operator(value: i64) -> Result<i32, ObjectError> {
    if (1..=8).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(5, "validation operator must be 1..=8"))
    }
}

pub(super) fn validate_error_style(value: i64) -> Result<i32, ObjectError> {
    if (0..=3).contains(&value) {
        Ok(value as i32)
    } else {
        Err(vba_error(5, "validation ErrorStyle must be 0..=3"))
    }
}

pub(super) fn get_interior_member(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
) -> Result<Value, ObjectError> {
    let format = state.host.interior(sheet, range).map_err(host_error_vba)?;
    match lower {
        "color" => Ok(Value::Long(format.color.unwrap_or(0))),
        "colorindex" => Ok(Value::Long(format.color_index.unwrap_or(-4142))),
        "pattern" => Ok(Value::Long(format.pattern.unwrap_or(-4142))),
        "patterncolorindex" => Ok(Value::Long(format.pattern_color_index.unwrap_or(-4142))),
        _ => Err(ObjectError::unsupported(
            format!("Interior.{lower}"),
            "Interior member is not supported",
        )),
    }
}

pub(super) fn set_interior_member(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut format = state.host.interior(sheet, range).map_err(host_error_vba)?;
    match lower {
        "color" => {
            let number = value_to_i64(value)?;
            format.color =
                Some(i32::try_from(number).map_err(|_| vba_error(5, "color out of range"))?);
        }
        "colorindex" => {
            format.color_index = Some(validate_color_index(value_to_i64(value)?)?);
        }
        "pattern" => {
            format.pattern = Some(validate_pattern(value_to_i64(value)?)?);
        }
        "patterncolorindex" => {
            format.pattern_color_index = Some(validate_color_index(value_to_i64(value)?)?);
        }
        _ => {
            return Err(ObjectError::unsupported(
                format!("Interior.{lower}"),
                "Interior property is read-only or unsupported",
            ));
        }
    }
    state
        .host
        .set_interior(sheet, range, &format)
        .map_err(host_error_vba)
}

pub(super) fn get_font_member(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
) -> Result<Value, ObjectError> {
    let format = state.host.font(sheet, range).map_err(host_error_vba)?;
    let style_default = FontFormat::default_style();
    match lower {
        "name" => Ok(Value::String(
            format
                .name
                .or(style_default.name)
                .unwrap_or_else(|| "Calibri".to_string()),
        )),
        "size" => Ok(Value::Double(
            format.size.or(style_default.size).unwrap_or(11.0),
        )),
        "bold" => Ok(Value::Bool(format.bold.unwrap_or(false))),
        "italic" => Ok(Value::Bool(format.italic.unwrap_or(false))),
        "underline" => Ok(Value::Long(format.underline.unwrap_or(-4142))),
        "strikethrough" => Ok(Value::Bool(format.strikethrough.unwrap_or(false))),
        "color" => Ok(Value::Long(format.color.unwrap_or(0))),
        "colorindex" => Ok(Value::Long(format.color_index.unwrap_or(-4105))),
        "superscript" => Ok(Value::Bool(format.superscript.unwrap_or(false))),
        "subscript" => Ok(Value::Bool(format.subscript.unwrap_or(false))),
        _ => Err(ObjectError::unsupported(
            format!("Font.{lower}"),
            "Font member is not supported",
        )),
    }
}

pub(super) fn set_font_member(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut format = state.host.font(sheet, range).map_err(host_error_vba)?;
    match lower {
        "name" => {
            let name = value_to_string(value)?;
            if name.trim().is_empty() || name.len() > 255 || name.contains('\0') {
                return Err(vba_error(
                    5,
                    "font name must be 1..=255 characters without NUL",
                ));
            }
            format.name = Some(name);
        }
        "size" => {
            let size = validate_font_size(value_to_f64(value)?)?;
            format.size = Some(size);
        }
        "bold" => format.bold = Some(value_truthy(value)?),
        "italic" => format.italic = Some(value_truthy(value)?),
        "underline" => format.underline = Some(validate_underline(value_to_i64(value)?)?),
        "strikethrough" => format.strikethrough = Some(value_truthy(value)?),
        "color" => {
            let number = value_to_i64(value)?;
            format.color =
                Some(i32::try_from(number).map_err(|_| vba_error(5, "color out of range"))?);
        }
        "colorindex" => format.color_index = Some(validate_color_index(value_to_i64(value)?)?),
        "superscript" => format.superscript = Some(value_truthy(value)?),
        "subscript" => format.subscript = Some(value_truthy(value)?),
        _ => {
            return Err(ObjectError::unsupported(
                format!("Font.{lower}"),
                "Font property is read-only or unsupported",
            ));
        }
    }
    state
        .host
        .set_font(sheet, range, &format)
        .map_err(host_error_vba)
}

pub(super) fn get_border_member(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
    edge: i32,
    lower: &str,
) -> Result<Value, ObjectError> {
    let format = state
        .host
        .border(sheet, range, edge)
        .map_err(host_error_vba)?;
    match lower {
        "linestyle" => Ok(Value::Long(format.line_style.unwrap_or(-4142))),
        "weight" => Ok(Value::Long(format.weight.unwrap_or(2))),
        "color" => Ok(Value::Long(format.color.unwrap_or(0))),
        "colorindex" => Ok(Value::Long(format.color_index.unwrap_or(-4105))),
        _ => Err(ObjectError::unsupported(
            format!("Border.{lower}"),
            "Border member is not supported",
        )),
    }
}

pub(super) fn set_border_property(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    edges: &[i32],
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    for edge in edges {
        let mut format = state
            .host
            .border(sheet, range, *edge)
            .map_err(host_error_vba)?;
        match lower {
            "linestyle" => {
                format.line_style = Some(validate_border_line_style(value_to_i64(value)?)?);
            }
            "weight" => format.weight = Some(validate_border_weight(value_to_i64(value)?)?),
            "color" => {
                let number = value_to_i64(value)?;
                format.color = Some(
                    i32::try_from(number).map_err(|_| vba_error(5, "border color out of range"))?,
                );
            }
            "colorindex" => {
                format.color_index = Some(validate_color_index(value_to_i64(value)?)?);
            }
            _ => {
                return Err(ObjectError::unsupported(
                    format!("Border.{lower}"),
                    "Border property is read-only or unsupported",
                ));
            }
        }
        state
            .host
            .set_border(sheet, range, *edge, &format)
            .map_err(host_error_vba)?;
    }
    Ok(())
}
