use super::{
    CellAddr, HostError, HostObject, ObjectError, ObjectModelState, ObjectRef, RangeRef, Value,
    WindowInfo, host_error_vba, value_to_i64, value_to_string, value_truthy, vba_error,
};

pub(super) fn get_window_at(
    state: &ObjectModelState,
    index: usize,
) -> Result<WindowInfo, ObjectError> {
    let windows = state.host.windows().map_err(host_error_vba)?;
    windows
        .get(index)
        .cloned()
        .ok_or_else(|| vba_error(9, format!("window index {} out of range", index + 1)))
}

pub(super) fn get_window_member(
    state: &mut ObjectModelState,
    index: usize,
    lower: &str,
) -> Result<Value, ObjectError> {
    let info = get_window_at(state, index)?;
    match lower {
        "caption" => Ok(Value::String(info.caption)),
        "visible" => Ok(Value::Bool(info.visible)),
        "windowstate" => Ok(Value::Long(info.window_state)),
        "freezepanes" => Ok(Value::Bool(info.freeze_panes)),
        "split" => Ok(Value::Bool(info.split)),
        "splitrow" => Ok(Value::Long(info.split_row as i32)),
        "splitcolumn" => Ok(Value::Long(info.split_column as i32)),
        "zoom" => Ok(Value::Long(info.zoom)),
        "scrollrow" => Ok(Value::Long(info.scroll_row as i32)),
        "scrollcolumn" => Ok(Value::Long(info.scroll_column as i32)),
        "activesheet" => {
            let sheet = if info.active_sheet.is_empty() {
                state.active_sheet_name()
            } else {
                info.active_sheet
            };
            let object = state.alloc_worksheet(&sheet);
            Ok(Value::Object(Some(object)))
        }
        "activecell" => {
            let sheet = if info.active_sheet.is_empty() {
                state.active_sheet_name()
            } else {
                info.active_sheet.clone()
            };
            let addr = CellAddr::parse_a1(&info.active_cell)
                .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            let range = RangeRef::single(teburu_core::CellRef::new(addr));
            Ok(Value::Object(Some(state.alloc_range(&sheet, range))))
        }
        "panes" => {
            let object = HostObject::Panes {
                window_index: index,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "parent" => {
            let object = state.alloc(HostObject::Workbook);
            Ok(Value::Object(Some(ObjectRef::HostObject(object))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Window.{lower}"),
            "Window member is not supported",
        )),
    }
}

pub(super) fn window_state(value: &Value) -> Result<i32, ObjectError> {
    match value_to_i64(value)? {
        code @ (-4143 | -4140 | -4137) => Ok(code as i32),
        _ => Err(vba_error(
            5,
            "WindowState must be xlNormal, xlMinimized, or xlMaximized",
        )),
    }
}

pub(super) fn set_window_member(
    state: &mut ObjectModelState,
    index: usize,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut info = get_window_at(state, index)?;
    match lower {
        "caption" => info.caption = value_to_string(value)?,
        "visible" => info.visible = value_truthy(value)?,
        "windowstate" => info.window_state = window_state(value)?,
        "freezepanes" => info.freeze_panes = value_truthy(value)?,
        "split" => info.split = value_truthy(value)?,
        "splitrow" => {
            let row = value_to_i64(value)?;
            if row < 0 || row > i64::from(teburu_core::MAX_ROWS) {
                return Err(vba_error(5, "SplitRow out of range"));
            }
            info.split_row = row as u32;
        }
        "splitcolumn" => {
            let col = value_to_i64(value)?;
            if col < 0 || col > i64::from(teburu_core::MAX_COLS) {
                return Err(vba_error(5, "SplitColumn out of range"));
            }
            info.split_column = col as u32;
        }
        "zoom" => {
            let zoom = value_to_i64(value)?;
            if !(10..=400).contains(&zoom) {
                return Err(vba_error(5, "Zoom must be 10..=400"));
            }
            info.zoom = zoom as i32;
        }
        "scrollrow" => {
            let row = value_to_i64(value)?;
            if row < 1 || row > i64::from(teburu_core::MAX_ROWS) {
                return Err(vba_error(5, "ScrollRow out of range"));
            }
            info.scroll_row = row as u32;
        }
        "scrollcolumn" => {
            let col = value_to_i64(value)?;
            if col < 1 || col > i64::from(teburu_core::MAX_COLS) {
                return Err(vba_error(5, "ScrollColumn out of range"));
            }
            info.scroll_column = col as u32;
        }
        "activecell" => {
            let reference = value_to_string(value)?;
            let addr = CellAddr::parse_a1(&reference)
                .map_err(|_| vba_error(5, "ActiveCell must be an A1 address"))?;
            info.active_cell = addr.to_string();
        }
        _ => {
            return Err(ObjectError::unsupported(
                format!("Window.{lower}"),
                "Window property is read-only or unsupported",
            ));
        }
    }
    state.host.set_window(index, &info).map_err(host_error_vba)
}

/// Core and document hosts expose one virtual window. Only its title is mutable.
/// The caption belongs to the host session and never dirties the document.
pub(super) fn session_caption(
    index: usize,
    window: &WindowInfo,
    active_sheet: &str,
) -> Result<String, HostError> {
    let expected = WindowInfo {
        caption: window.caption.clone(),
        active_sheet: active_sheet.to_owned(),
        ..Default::default()
    };
    if index != 0 || window != &expected {
        return Err(HostError::Unrepresentable(
            "only the session window caption can change".to_owned(),
        ));
    }
    Ok(expected.caption)
}
