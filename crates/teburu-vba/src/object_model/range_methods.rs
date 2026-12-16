use super::{
    AutoFilterCriterion, AutoFilterInfo, CallArg, CellAddr, CellValue, CommentInfo, HostError,
    HostObject, MAX_BRIDGE_RANGE_CELLS, ObjectError, ObjectModelState, ObjectRef, RangeAxis,
    RangeObject, RangeRef, SortKeySpec, Value, bind_args, call_format_conditions_method,
    error_number, extract_sort_column, get_member, host_error_vba, method_unsupported,
    parse_range_reference, r1c1_address, range_address, ranges, single_cell_argument,
    validate_border_edge, value_to_i64, value_to_string, value_truthy, vba_error,
};

pub(super) fn cell_from_row_col(row: i64, col: i64) -> Result<CellAddr, ObjectError> {
    if row < 1 || col < 1 {
        return Err(ObjectError::Vba {
            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
            description: format!("cell index ({row}, {col}) must be positive"),
        });
    }
    let row = u32::try_from(row).map_err(|_| ObjectError::Vba {
        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
        description: "row out of range".to_string(),
    })?;
    let col = u32::try_from(col).map_err(|_| ObjectError::Vba {
        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
        description: "column out of range".to_string(),
    })?;
    CellAddr::new(row, col).map_err(|err| ObjectError::Vba {
        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
        description: err.to_string(),
    })
}

// Flatten the rectangle in search order and visit each position exactly
// once, starting immediately after (or before) the supplied cell.
pub(super) fn call_range_method(
    state: &mut ObjectModelState,
    range: &mut RangeObject,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    // Default member `range(args)`: `Range` default member is Value for a
    // single cell, or `Item(row, col)` indexing.
    let Some(method) = name else {
        if args.is_empty() {
            let temp = HostObject::Range(range.clone());
            return get_member(state, &temp, "value");
        }
        if range.axis != RangeAxis::None && args.len() == 1 {
            let primary = range.primary();
            let index = value_to_i64(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "missing axis index".to_string(),
            })?)?;
            let axis = range.axis;
            let sliced = match axis {
                RangeAxis::Rows => {
                    if index < 1 || index > i64::from(primary.row_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "row index out of range".to_string(),
                        });
                    }
                    let row = primary.top_left().row() + (index as u32 - 1);
                    let start = CellAddr::new(row, primary.top_left().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(row, primary.bottom_right().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                }
                RangeAxis::Columns => {
                    if index < 1 || index > i64::from(primary.col_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "column index out of range".to_string(),
                        });
                    }
                    let col = primary.top_left().col() + (index as u32 - 1);
                    let start = CellAddr::new(primary.top_left().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(primary.bottom_right().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                }
                RangeAxis::None => primary,
            };
            let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, sliced)));
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        if args.len() == 1
            && let Some(Value::String(text)) = args[0].value.as_ref()
        {
            // `Range("A1")` default member access on a range returns a cell.
            let areas = parse_range_reference(&range.sheet, text)?;
            let mut ranges = Vec::new();
            for (sheet, ref_range) in areas {
                let sheet = state
                    .resolve_sheet(&sheet)
                    .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet)))?;
                if sheet != range.sheet {
                    return Err(ObjectError::Vba {
                        number: 1004,
                        description: "multi-sheet range default indexing is unsupported"
                            .to_string(),
                    });
                }
                ranges.push(ref_range);
            }
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: ranges,
                axis: RangeAxis::None,
            }));
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        let primary = range.primary();
        let (row_offset, col_offset) = match args {
            [single] => {
                let index =
                    value_to_i64(single.value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing index".to_string(),
                    })?)?;
                let cols = i64::from(primary.col_count());
                let row = (index - 1) / cols;
                let col = (index - 1) % cols;
                if index < 1 || row >= i64::from(primary.row_count()) {
                    return Err(ObjectError::Vba {
                        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                        description: "range index out of bounds".to_string(),
                    });
                }
                (row, col)
            }
            [row_arg, col_arg] => {
                let row =
                    value_to_i64(row_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing row".to_string(),
                    })?)?;
                let col =
                    value_to_i64(col_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing column".to_string(),
                    })?)?;
                if row < 1
                    || col < 1
                    || row > i64::from(primary.row_count())
                    || col > i64::from(primary.col_count())
                {
                    return Err(ObjectError::Vba {
                        number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                        description: "range index out of bounds".to_string(),
                    });
                }
                (row - 1, col - 1)
            }
            _ => {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "range index accepts 1 or 2 arguments".to_string(),
                });
            }
        };
        let sheet = range.sheet.clone();
        let row = primary.top_left().row() + row_offset as u32;
        let col = primary.top_left().col() + col_offset as u32;
        let addr = CellAddr::new(row, col)
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
        let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
        let temp = HostObject::Range(RangeObject::new(&sheet, cell_range));
        return get_member(state, &temp, "value");
    };
    let lower = method.to_ascii_lowercase();
    match lower.as_str() {
        "borders" => {
            if args.is_empty() {
                let object = HostObject::Borders {
                    sheet: range.sheet.clone(),
                    range: range.primary(),
                };
                return Ok(Value::Object(Some(ObjectRef::HostObject(
                    state.alloc(object),
                ))));
            }
            let Some(value) = args.first().and_then(|arg| arg.value.as_ref()) else {
                return Err(vba_error(449, "Borders requires an edge constant"));
            };
            let edge = validate_border_edge(value_to_i64(value)?)?;
            let object = HostObject::Border {
                sheet: range.sheet.clone(),
                range: range.primary(),
                edge,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "formatconditions" => {
            call_format_conditions_method(state, &range.sheet.clone(), range.primary(), None, args)
        }
        "item" => item(state, range, args),
        "offset" => offset(state, range, args),
        "resize" => resize(state, range, args),
        "end" => end(state, range, args),
        "address" => address(state, range, args),
        "rows" | "columns" => {
            let primary = range.primary();
            let axis = if lower == "rows" {
                RangeAxis::Rows
            } else {
                RangeAxis::Columns
            };
            let sliced = if args.is_empty() {
                primary
            } else {
                let index =
                    value_to_i64(args[0].value.as_ref().ok_or_else(|| ObjectError::Vba {
                        number: error_number::INVALID_CALL,
                        description: "missing axis index".to_string(),
                    })?)?;
                if lower == "rows" {
                    if index < 1 || index > i64::from(primary.row_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "row index out of range".to_string(),
                        });
                    }
                    let row = primary.top_left().row() + (index as u32 - 1);
                    let start = CellAddr::new(row, primary.top_left().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(row, primary.bottom_right().col()).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                } else {
                    if index < 1 || index > i64::from(primary.col_count()) {
                        return Err(ObjectError::Vba {
                            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                            description: "column index out of range".to_string(),
                        });
                    }
                    let col = primary.top_left().col() + (index as u32 - 1);
                    let start = CellAddr::new(primary.top_left().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(primary.bottom_right().row(), col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?
                }
            };
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: range.sheet.clone(),
                areas: vec![sliced],
                axis,
            }));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            if args.is_empty() {
                let index = state.alloc(HostObject::Range(range.clone()));
                return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
            }
            let bound = bind_args("Cells", &["Row", "Column"], 2, args)?;
            let row = value_to_i64(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Row".to_string(),
            })?)?;
            let col = value_to_i64(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Column".to_string(),
            })?)?;
            let primary = range.primary();
            let target_row = i64::from(primary.top_left().row()) + row - 1;
            let target_col = i64::from(primary.top_left().col()) + col - 1;
            if target_row < i64::from(primary.top_left().row())
                || target_col < i64::from(primary.top_left().col())
                || target_row > i64::from(primary.bottom_right().row())
                || target_col > i64::from(primary.bottom_right().col())
            {
                return Err(ObjectError::Vba {
                    number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                    description: "Cells index outside range".to_string(),
                });
            }
            let addr = cell_from_row_col(target_row, target_col)?;
            let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
            let index = state.alloc(HostObject::Range(RangeObject::new(
                &range.sheet,
                cell_range,
            )));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "clearcontents" | "clear" => {
            ranges::check_areas(range)?;
            for area in &range.areas {
                state
                    .host
                    .clear_range(&range.sheet, *area, lower == "clear")
                    .map_err(host_error_vba)?;
            }
            Ok(Value::Empty)
        }
        "printout" => Err(ObjectError::unsupported_code(
            "vba.object.print_unsupported",
            "Range.PrintOut",
            "printing/rendering is host UI work and is not available in the headless sandbox",
        )),
        "exportasfixedformat" => Err(ObjectError::unsupported_code(
            "vba.object.export_unsupported",
            "Range.ExportAsFixedFormat",
            "rendering/export to PDF/XPS is host UI/emission work and is not available in the headless sandbox",
        )),
        "select" | "activate" => {
            state.active_chart = None;
            Ok(Value::Bool(true))
        }
        "copy" | "cut" => Err(ObjectError::unsupported(
            format!("Range.{method}"),
            "clipboard copy/cut of ranges requires an interactive host and is not modelled",
        )),
        "addcomment" => {
            let bound = bind_args("Range.AddComment", &["Text", "Author"], 1, args)?;
            let primary = range.primary();
            if primary.cell_count() != 1 {
                return Err(vba_error(5, "AddComment requires a single-cell range"));
            }
            let text = value_to_string(
                bound[0]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "AddComment requires Text"))?,
            )?;
            if text.len() > 32_767 || text.contains('\0') {
                return Err(vba_error(5, "comment text exceeds limits"));
            }
            let author = match bound[1].as_ref() {
                Some(value) => value_to_string(value)?,
                None => "Teburu".to_string(),
            };
            let comment = CommentInfo {
                text,
                author,
                visible: false,
            };
            state
                .host
                .set_comment(&range.sheet, primary.top_left(), &comment)
                .map_err(host_error_vba)?;
            let object = HostObject::Comment {
                sheet: range.sheet.clone(),
                range: primary,
            };
            Ok(Value::Object(Some(ObjectRef::HostObject(
                state.alloc(object),
            ))))
        }
        "clearcomments" => {
            let primary = range.primary();
            if primary.cell_count() > MAX_BRIDGE_RANGE_CELLS {
                return Err(host_error_vba(HostError::RangeTooLarge {
                    cells: primary.cell_count(),
                    limit: MAX_BRIDGE_RANGE_CELLS,
                }));
            }
            for row in primary.top_left().row()..=primary.bottom_right().row() {
                for col in primary.top_left().col()..=primary.bottom_right().col() {
                    let addr = CellAddr::new(row, col).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    state
                        .host
                        .delete_comment(&range.sheet, addr)
                        .map_err(host_error_vba)?;
                }
            }
            Ok(Value::Empty)
        }
        "sort" => sort(state, range, args),
        "autofilter" => autofilter(state, range, args),
        "advancedfilter" => Err(ObjectError::Unsupported {
            code: "vba.object.advanced_filter_unsupported",
            feature: "Range.AdvancedFilter".to_string(),
            detail: "AdvancedFilter criteria ranges are not representable in the in-memory bridge"
                .to_string(),
        }),
        "find" => ranges::find_cell(state, range, args),
        "replace" => ranges::replace(state, range, args),
        "merge" | "unmerge" => {
            let across = if lower == "merge" {
                let bound = bind_args("Merge", &["Across"], 0, args)?;
                Some(
                    bound[0]
                        .as_ref()
                        .map(value_truthy)
                        .transpose()?
                        .unwrap_or(false),
                )
            } else {
                bind_args("UnMerge", &[], 0, args)?;
                None
            };
            ranges::set_merge(state, range, across)?;
            Ok(Value::Empty)
        }
        "specialcells" => ranges::special_cells(state, range, args),
        other => Err(method_unsupported("Range", other)),
    }
}

fn shift_cell(addr: CellAddr, row_offset: i64, col_offset: i64) -> Result<CellAddr, ObjectError> {
    let row = i64::from(addr.row()) + row_offset;
    let col = i64::from(addr.col()) + col_offset;
    cell_from_row_col(row, col)
}

fn range_end(
    state: &mut ObjectModelState,
    sheet: &str,
    primary: RangeRef,
    direction: i64,
) -> Result<RangeRef, ObjectError> {
    const XL_UP: i64 = -4162;
    const XL_DOWN: i64 = -4121;
    const XL_TO_LEFT: i64 = -4159;
    const XL_TO_RIGHT: i64 = -4161;
    let host = state.host.as_ref();
    let bounds = host.used_bounds(sheet).map_err(host_error_vba)?;
    let (min_row, min_col, max_row, max_col) = match bounds {
        Some((tl, br)) => (
            tl.row().min(1),
            tl.col().min(1),
            br.row().max(1),
            br.col().max(1),
        ),
        None => (1, 1, 1, 1),
    };
    let filled = |addr: CellAddr| -> bool {
        host.cell(sheet, addr)
            .ok()
            .flatten()
            .is_some_and(|cell| cell.formula.is_some() || !matches!(cell.value, CellValue::Empty))
    };
    let start = primary.top_left();
    let target = match direction {
        XL_UP => {
            let destination = if filled(start) {
                let mut r = start.row();
                while r > min_row {
                    let above = r - 1;
                    if above < 1 || !filled(CellAddr::new(above, start.col()).unwrap_or(start)) {
                        break;
                    }
                    r = above;
                }
                r
            } else {
                let mut found = 1;
                let mut r = start.row().saturating_sub(1);
                while r >= min_row && r >= 1 {
                    if filled(CellAddr::new(r, start.col()).unwrap_or(start)) {
                        found = r;
                        break;
                    }
                    if r == 1 {
                        break;
                    }
                    r -= 1;
                }
                found
            };
            (destination, start.col())
        }
        XL_DOWN => {
            let destination = if filled(start) {
                let mut r = start.row();
                while r < max_row {
                    let below = r + 1;
                    if !filled(CellAddr::new(below, start.col()).unwrap_or(start)) {
                        break;
                    }
                    r = below;
                }
                r
            } else {
                let mut r = start.row().saturating_add(1);
                while r <= max_row {
                    if filled(CellAddr::new(r, start.col()).unwrap_or(start)) {
                        break;
                    }
                    r += 1;
                }
                r
            };
            (destination, start.col())
        }
        XL_TO_LEFT => {
            let destination = if filled(start) {
                let mut c = start.col();
                while c > min_col {
                    let left = c - 1;
                    if left < 1 || !filled(CellAddr::new(start.row(), left).unwrap_or(start)) {
                        break;
                    }
                    c = left;
                }
                c
            } else {
                let mut c = start.col().saturating_sub(1);
                let mut found = 1;
                while c >= min_col && c >= 1 {
                    if filled(CellAddr::new(start.row(), c).unwrap_or(start)) {
                        found = c;
                        break;
                    }
                    if c == 1 {
                        break;
                    }
                    c -= 1;
                }
                found
            };
            (start.row(), destination)
        }
        XL_TO_RIGHT => {
            let destination = if filled(start) {
                let mut c = start.col();
                while c < max_col {
                    let right = c + 1;
                    if !filled(CellAddr::new(start.row(), right).unwrap_or(start)) {
                        break;
                    }
                    c = right;
                }
                c
            } else {
                let mut c = start.col().saturating_add(1);
                let mut found = max_col.max(start.col());
                while c <= max_col {
                    if filled(CellAddr::new(start.row(), c).unwrap_or(start)) {
                        found = c;
                        break;
                    }
                    c += 1;
                }
                found
            };
            (start.row(), destination)
        }
        other => {
            return Err(ObjectError::Vba {
                number: 5,
                description: format!("invalid End direction {other}"),
            });
        }
    };
    let addr = CellAddr::new(target.0, target.1)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    Ok(RangeRef::single(teburu_core::CellRef::new(addr)))
}

fn offset(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args("Offset", &["RowOffset", "ColumnOffset"], 1, args)?;
    let row_offset = bound[0].as_ref().map_or(Ok(0), value_to_i64)?;
    let col_offset = bound
        .get(1)
        .and_then(|v| v.as_ref())
        .map_or(Ok(0), value_to_i64)?;
    let primary = range.primary();
    let top_left = shift_cell(primary.top_left(), row_offset, col_offset)?;
    let bottom_right = shift_cell(primary.bottom_right(), row_offset, col_offset)?;
    let shifted = RangeRef::from_addrs(top_left, bottom_right)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, shifted)));
    Ok(Value::Object(Some(ObjectRef::HostObject(index))))
}

fn resize(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args("Resize", &["RowSize", "ColumnSize"], 0, args)?;
    let primary = range.primary();
    let rows = match bound.first().and_then(|v| v.as_ref()) {
        Some(value) => {
            let size = value_to_i64(value)?;
            if size <= 0 {
                return Err(ObjectError::Vba {
                    number: 1004,
                    description: "Resize row size must be positive".to_string(),
                });
            }
            size as u32
        }
        None => primary.row_count(),
    };
    let cols = match bound.get(1).and_then(|v| v.as_ref()) {
        Some(value) => {
            let size = value_to_i64(value)?;
            if size <= 0 {
                return Err(ObjectError::Vba {
                    number: 1004,
                    description: "Resize column size must be positive".to_string(),
                });
            }
            size as u32
        }
        None => primary.col_count(),
    };
    let top_left = primary.top_left();
    let bottom_right = CellAddr::new(
        top_left.row().saturating_add(rows).saturating_sub(1),
        top_left.col().saturating_add(cols).saturating_sub(1),
    )
    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    let resized = RangeRef::from_addrs(top_left, bottom_right)
        .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, resized)));
    Ok(Value::Object(Some(ObjectRef::HostObject(index))))
}

fn end(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let direction = value_to_i64(args.first().and_then(|arg| arg.value.as_ref()).ok_or_else(
        || {
            ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description:
                    "End requires a direction (-4162 up, -4121 down, -4159 left, -4161 right)"
                        .to_string(),
            }
        },
    )?)?;
    let primary = range.primary();
    let target = range_end(state, &range.sheet, primary, direction)?;
    let index = state.alloc(HostObject::Range(RangeObject::new(&range.sheet, target)));
    Ok(Value::Object(Some(ObjectRef::HostObject(index))))
}

fn address(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args(
        "Address",
        &[
            "RowAbsolute",
            "ColumnAbsolute",
            "ReferenceStyle",
            "External",
            "RelativeTo",
        ],
        0,
        args,
    )?;
    let row_abs = match bound[0].as_ref() {
        Some(value) => value_truthy(value)?,
        None => true,
    };
    let col_abs = match bound[1].as_ref() {
        Some(value) => value_truthy(value)?,
        None => true,
    };
    let external = bound[3]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(false);
    match bound[2]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .unwrap_or(1)
    {
        1 => Ok(Value::String(range_address(
            range, row_abs, col_abs, external,
        ))),
        -4150 => {
            let origin = match bound[4].as_ref() {
                None => CellAddr::new(1, 1).map_err(|_| vba_error(5, "Invalid origin"))?,
                Some(value) => single_cell_argument(state, value)?.1,
            };
            Ok(Value::String(r1c1_address(
                range, row_abs, col_abs, origin, external,
            )))
        }
        _ => Err(vba_error(
            5,
            "ReferenceStyle must be xlA1 (1) or xlR1C1 (-4150)",
        )),
    }
}

fn sort(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args(
        "Range.Sort",
        &[
            "Key1",
            "Order1",
            "Key2",
            "Type",
            "Order2",
            "Key3",
            "Order3",
            "Header",
            "OrderCustom",
            "MatchCase",
            "Orientation",
            "SortMethod",
            "DataOption1",
            "DataOption2",
            "DataOption3",
        ],
        0,
        args,
    )?;
    let primary = range.primary();
    let has_header = match bound[7].as_ref() {
        Some(value) => match value_to_i64(value)? {
            1 => true,
            2 | 0 => false,
            _ => {
                return Err(vba_error(
                    5,
                    "Header must be xlYes (1), xlNo (2), or xlGuess (0)",
                ));
            }
        },
        None => false,
    };
    let match_case = bound[9]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(false);
    let mut keys = Vec::new();
    for (key_index, order_index) in [(0usize, 1usize), (2, 4), (5, 6)] {
        if let Some(key_value) = bound[key_index].as_ref() {
            let column_offset = extract_sort_column(state, key_value, &range.sheet, primary)?;
            let ascending = match bound[order_index].as_ref() {
                Some(value) => match value_to_i64(value)? {
                    1 => true,
                    2 => false,
                    _ => {
                        return Err(vba_error(
                            5,
                            "Order must be xlAscending (1) or xlDescending (2)",
                        ));
                    }
                },
                None => true,
            };
            keys.push(SortKeySpec {
                column_offset,
                ascending,
                match_case,
            });
        }
    }
    if keys.is_empty() {
        return Err(vba_error(5, "Range.Sort requires Key1"));
    }
    state
        .host
        .sort_range(&range.sheet, primary, &keys, has_header)
        .map_err(host_error_vba)?;
    Ok(Value::Empty)
}

fn autofilter(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args(
        "Range.AutoFilter",
        &[
            "Field",
            "Criteria1",
            "Operator",
            "Criteria2",
            "VisibleDropDown",
        ],
        0,
        args,
    )?;
    let primary = range.primary();
    let existing = state
        .host
        .auto_filter(&range.sheet)
        .map_err(host_error_vba)?;
    let mut criteria = existing
        .filter(|filter| filter.range == primary)
        .map(|filter| filter.criteria)
        .unwrap_or_default();
    if let Some(field_value) = bound[0].as_ref() {
        let field = value_to_i64(field_value)?;
        if field < 1 || field > i64::from(primary.col_count()) {
            return Err(vba_error(5, "AutoFilter Field out of range"));
        }
        let criteria1 = match bound[1].as_ref() {
            Some(value) if !matches!(value, Value::Missing) => Some(value_to_string(value)?),
            _ => None,
        };
        let operator = match bound[2].as_ref() {
            Some(value) if !matches!(value, Value::Missing) => {
                let op = value_to_i64(value)?;
                if op != 0 && !(1..=8).contains(&op) {
                    return Err(vba_error(5, "AutoFilter operator out of range"));
                }
                Some(op as i32)
            }
            _ => None,
        };
        let criteria2 = match bound[3].as_ref() {
            Some(value) if !matches!(value, Value::Missing) => Some(value_to_string(value)?),
            _ => None,
        };
        let visible_dropdown = bound[4]
            .as_ref()
            .map(value_truthy)
            .transpose()?
            .unwrap_or(true);
        criteria.retain(|existing| existing.field != field as i32);
        criteria.push(AutoFilterCriterion {
            field: field as i32,
            criteria1,
            operator,
            criteria2,
            visible_dropdown,
        });
    }
    let info = AutoFilterInfo {
        range: primary,
        criteria,
    };
    state
        .host
        .set_auto_filter(&range.sheet, Some(&info))
        .map_err(host_error_vba)?;
    Ok(Value::Empty)
}

fn item(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let primary = range.primary();
    let (row_offset, col_offset) = match args {
        [single] => {
            let index = value_to_i64(single.value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "missing index".to_string(),
            })?)?;
            let cols = i64::from(primary.col_count());
            let row = (index - 1) / cols;
            let col = (index - 1) % cols;
            if index < 1 || row >= i64::from(primary.row_count()) {
                return Err(ObjectError::Vba {
                    number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                    description: "range index out of bounds".to_string(),
                });
            }
            (row, col)
        }
        [row_arg, col_arg] => {
            let row = value_to_i64(row_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "missing row".to_string(),
            })?)?;
            let col = value_to_i64(col_arg.value.as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::INVALID_CALL,
                description: "missing column".to_string(),
            })?)?;
            if row < 1
                || col < 1
                || row > i64::from(primary.row_count())
                || col > i64::from(primary.col_count())
            {
                return Err(ObjectError::Vba {
                    number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                    description: "range index out of bounds".to_string(),
                });
            }
            (row - 1, col - 1)
        }
        _ => {
            return Err(ObjectError::Vba {
                number: error_number::WRONG_ARGUMENT_COUNT,
                description: "Range.Item accepts 1 or 2 arguments".to_string(),
            });
        }
    };
    let addr = CellAddr::new(
        primary.top_left().row() + row_offset as u32,
        primary.top_left().col() + col_offset as u32,
    )
    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
    let cell_range = RangeRef::single(teburu_core::CellRef::new(addr));
    let index = state.alloc(HostObject::Range(RangeObject::new(
        &range.sheet,
        cell_range,
    )));
    Ok(Value::Object(Some(ObjectRef::HostObject(index))))
}
