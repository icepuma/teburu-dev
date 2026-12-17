//! Shape hyperlinks are metadata only. Following a URL is not a workbook operation.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, ObjectRef, Value, bind_args,
    get_shape_record, host_error_vba, method_unsupported, value_to_string, vba_error,
};

pub(super) fn handle(state: &mut ObjectModelState, sheet: &str, name: Option<String>) -> Value {
    Value::Object(Some(ObjectRef::HostObject(state.alloc(
        HostObject::Hyperlink {
            sheet: sheet.into(),
            name,
        },
    ))))
}

fn names(state: &ObjectModelState, sheet: &str) -> Result<Vec<String>, ObjectError> {
    Ok(state
        .host
        .shapes(sheet)
        .map_err(host_error_vba)?
        .into_iter()
        .filter(|s| s.hyperlink.is_some())
        .map(|s| s.name)
        .collect())
}

pub(super) fn get(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    member: &str,
) -> Result<Value, ObjectError> {
    let Some(name) = name else {
        if member == "count" {
            return Ok(Value::Long(names(state, sheet)?.len() as i32));
        }
        return Err(method_unsupported("Hyperlinks", member));
    };
    let shape = get_shape_record(state, sheet, name)?;
    let Some((address, sub, tip)) = shape.hyperlink else {
        return Err(vba_error(1004, "Missing hyperlink"));
    };
    match member {
        "address" => Ok(Value::String(address)),
        "subaddress" => Ok(Value::String(sub)),
        "screentip" => Ok(Value::String(tip)),
        "texttodisplay" => Ok(Value::String(shape.text)),
        "shape" | "parent" => Ok(super::shapes::shape(state, sheet, shape.name)),
        "type" => Ok(Value::Long(1)),
        _ => Err(method_unsupported("Hyperlink", member)),
    }
}

pub(super) fn set(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    member: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut shape = get_shape_record(
        state,
        sheet,
        name.ok_or_else(|| vba_error(438, "Read-only collection"))?,
    )?;
    let Some((address, sub, tip)) = &mut shape.hyperlink else {
        return Err(vba_error(1004, "Missing hyperlink"));
    };
    let text = value_to_string(value)?;
    match member {
        "address" => *address = text,
        "subaddress" => *sub = text,
        "screentip" => *tip = text,
        "texttodisplay" => shape.text = text,
        _ => return Err(method_unsupported("Hyperlink", member)),
    }
    if address.is_empty() && sub.is_empty() {
        return Err(vba_error(1004, "Empty hyperlink target"));
    }
    state
        .host
        .update_shape(sheet, &shape)
        .map_err(host_error_vba)
}

pub(super) fn call(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    member: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let member = member.unwrap_or("item").to_ascii_lowercase();
    if let Some(name) = name {
        if member != "delete" {
            return Err(method_unsupported("Hyperlink", &member));
        }
        bind_args("Delete", &[], 0, args)?;
        let mut shape = get_shape_record(state, sheet, name)?;
        if shape.hyperlink.take().is_none() {
            return Err(vba_error(1004, "Missing hyperlink"));
        }
        state
            .host
            .update_shape(sheet, &shape)
            .map_err(host_error_vba)?;
        return Ok(Value::Empty);
    }
    if member == "item" {
        let bound = bind_args("Item", &["Index"], 1, args)?;
        let index = super::value_to_i64(
            bound[0]
                .as_ref()
                .ok_or_else(|| vba_error(449, "Missing index"))?,
        )?;
        let name = names(state, sheet)?
            .get(index.saturating_sub(1) as usize)
            .cloned()
            .ok_or_else(|| vba_error(9, "Invalid hyperlink index"))?;
        return Ok(handle(state, sheet, Some(name)));
    }
    if member != "add" {
        return Err(method_unsupported("Hyperlinks", &member));
    }
    let bound = bind_args(
        "Add",
        &[
            "Anchor",
            "Address",
            "SubAddress",
            "ScreenTip",
            "TextToDisplay",
        ],
        2,
        args,
    )?;
    let Some(Value::Object(Some(ObjectRef::HostObject(id)))) = &bound[0] else {
        return Err(vba_error(13, "Expected shape"));
    };
    let Some(HostObject::Shape { sheet: owner, name }) = state.object(*id) else {
        return Err(vba_error(13, "Expected shape"));
    };
    if !owner.eq_ignore_ascii_case(sheet) {
        return Err(vba_error(1004, "Shape belongs to another sheet"));
    }
    let mut shape = get_shape_record(state, sheet, name)?;
    let arg = |i: usize| {
        bound[i]
            .as_ref()
            .map(value_to_string)
            .transpose()
            .map(Option::unwrap_or_default)
    };
    let address = arg(1)?;
    let sub = arg(2)?;
    if address.is_empty() && sub.is_empty() {
        return Err(vba_error(1004, "Empty hyperlink target"));
    }
    shape.hyperlink = Some((address, sub, arg(3)?));
    if bound[4].is_some() {
        shape.text = arg(4)?;
    }
    state
        .host
        .update_shape(sheet, &shape)
        .map_err(host_error_vba)?;
    Ok(handle(state, sheet, Some(shape.name)))
}
