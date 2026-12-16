use super::{
    AutoFilterInfo, CellAddr, HostObject, ObjectError, ObjectModelState, ObjectRef, RangeRef,
    Value, host_error_vba, method_unsupported, shapes, value_to_string, value_truthy, vba_error,
};

pub(super) fn collection_sheet(sheet: Option<&str>) -> Result<&str, ObjectError> {
    sheet.ok_or_else(|| vba_error(9, "Missing collection worksheet"))
}

pub(super) fn comment_object(state: &mut ObjectModelState, sheet: &str, addr: CellAddr) -> Value {
    let range = RangeRef::single(teburu_core::CellRef::new(addr));
    Value::Object(Some(ObjectRef::HostObject(state.alloc(
        HostObject::Comment {
            sheet: sheet.into(),
            range,
        },
    ))))
}

pub(super) fn filter_info(
    state: &ObjectModelState,
    sheet: &str,
) -> Result<AutoFilterInfo, ObjectError> {
    state
        .host
        .auto_filter(sheet)
        .map_err(host_error_vba)?
        .ok_or_else(|| vba_error(1004, "No active AutoFilter"))
}

pub(super) fn filter_object(state: &mut ObjectModelState, sheet: &str, field: i32) -> Value {
    Value::Object(Some(ObjectRef::HostObject(state.alloc(
        HostObject::Filter {
            sheet: sheet.into(),
            field,
        },
    ))))
}

pub(super) fn filter_member(
    state: &ObjectModelState,
    sheet: &str,
    field: i32,
    lower: &str,
) -> Result<Value, ObjectError> {
    let info = filter_info(state, sheet)?;
    if field < 1 || field as u32 > info.range.col_count() {
        return Err(vba_error(9, "Invalid filter field"));
    }
    let condition = info.criteria.into_iter().find(|c| c.field == field);
    match lower {
        "on" => Ok(Value::Bool(condition.is_some_and(|c| {
            c.criteria1.is_some() || c.criteria2.is_some() || c.operator.is_some_and(|op| op != 0)
        }))),
        "operator" => Ok(Value::Long(condition.and_then(|c| c.operator).unwrap_or(0))),
        "criteria1" | "criteria2" => condition
            .and_then(|c| {
                if lower == "criteria1" {
                    c.criteria1
                } else {
                    c.criteria2
                }
            })
            .map(Value::String)
            .ok_or_else(|| vba_error(1004, "Filter criterion is not set")),
        _ => Err(method_unsupported("Filter", lower)),
    }
}

pub(super) fn get_comment_member(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
) -> Result<Value, ObjectError> {
    let addr = range.top_left();
    if lower == "shape" {
        let name = state
            .host
            .comment_shape_name(sheet, addr)
            .map_err(host_error_vba)?
            .ok_or_else(|| vba_error(9, "comment shape not found"))?;
        return Ok(shapes::shape(state, sheet, name));
    }
    let comment = state
        .host
        .comment(sheet, addr)
        .map_err(host_error_vba)?
        .ok_or_else(|| vba_error(9, "comment not found"))?;
    match lower {
        "parent" => Ok(Value::Object(Some(state.alloc_range(sheet, range)))),
        "text" => Ok(Value::String(comment.text)),
        "author" => Ok(Value::String(comment.author)),
        "visible" => Ok(Value::Bool(comment.visible)),
        _ => Err(ObjectError::unsupported(
            format!("Comment.{lower}"),
            "Comment member is not supported",
        )),
    }
}

pub(super) fn set_comment_member(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let addr = range.top_left();
    let mut comment = state
        .host
        .comment(sheet, addr)
        .map_err(host_error_vba)?
        .ok_or_else(|| vba_error(9, "comment not found"))?;
    match lower {
        "text" => comment.text = value_to_string(value)?,
        "author" => comment.author = value_to_string(value)?,
        "visible" => comment.visible = value_truthy(value)?,
        _ => {
            return Err(ObjectError::unsupported(
                format!("Comment.{lower}"),
                "Comment property is read-only or unsupported",
            ));
        }
    }
    state
        .host
        .set_comment(sheet, addr, &comment)
        .map_err(host_error_vba)
}
