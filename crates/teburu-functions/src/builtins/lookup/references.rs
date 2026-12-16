use super::{
    BTreeSet, CallArg, CellAddr, CellRef, ExcelError, FunctionContext, FunctionResult, MAX_COLS,
    MAX_ROWS, RangeRef, Reference, Value, arg_bool_or, arg_number, arg_number_or, arg_raw,
    arg_text, arg_value, is_missing_slot, trunc_i64,
};

pub(super) fn fn_indirect(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let raw_text = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = raw_text {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    let text = teburu_calc::coerce::coerce_to_text(&raw_text, &locale)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::Ref.into());
    }
    let a1 = arg_bool_or(ctx, args, 1, true)?;
    if !a1 {
        // R1C1 reference text is intentionally outside this parser slice.
        return Err(ExcelError::Ref.into());
    }
    let resolved = ctx.resolve_reference_text(trimmed)?;
    match resolved {
        Value::Reference(reference) => {
            ctx.record_dynamic_reference("INDIRECT", &reference);
            Ok(Value::Reference(reference))
        }
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Ref.into()),
    }
}

pub(super) fn fn_offset(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let raw_reference = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = raw_reference {
        return Err(error.into());
    }
    let Value::Reference(reference) = raw_reference else {
        return Err(ExcelError::Value.into());
    };
    let Some(base) = reference.single_area() else {
        return Err(ExcelError::Value.into());
    };
    let row_offset = trunc_i64(arg_number(ctx, args, 1)?).ok_or(ExcelError::Value)?;
    let col_offset = trunc_i64(arg_number(ctx, args, 2)?).ok_or(ExcelError::Value)?;
    let base_rows = i64::from(base.bounds.row_count());
    let base_cols = i64::from(base.bounds.col_count());
    let height = if is_missing_slot(args, 3) {
        base_rows
    } else {
        trunc_i64(arg_number(ctx, args, 3)?).ok_or(ExcelError::Value)?
    };
    let width = if is_missing_slot(args, 4) {
        base_cols
    } else {
        trunc_i64(arg_number(ctx, args, 4)?).ok_or(ExcelError::Value)?
    };
    if height <= 0 || width <= 0 {
        return Err(ExcelError::Ref.into());
    }
    let top_row = i128::from(base.top_left().row()) + i128::from(row_offset);
    let left_col = i128::from(base.top_left().col()) + i128::from(col_offset);
    let bottom_row = top_row + i128::from(height) - 1;
    let right_col = left_col + i128::from(width) - 1;
    if top_row < 1
        || left_col < 1
        || bottom_row > i128::from(MAX_ROWS)
        || right_col > i128::from(MAX_COLS)
    {
        return Err(ExcelError::Ref.into());
    }
    let top_row = u32::try_from(top_row).map_err(|_| ExcelError::Ref)?;
    let left_col = u32::try_from(left_col).map_err(|_| ExcelError::Ref)?;
    let bottom_row = u32::try_from(bottom_row).map_err(|_| ExcelError::Ref)?;
    let right_col = u32::try_from(right_col).map_err(|_| ExcelError::Ref)?;
    let top = CellAddr::new(top_row, left_col).map_err(|_| ExcelError::Ref)?;
    let bottom = CellAddr::new(bottom_row, right_col).map_err(|_| ExcelError::Ref)?;
    let bounds = if top == bottom {
        RangeRef::single(CellRef::new(top))
    } else {
        RangeRef::from_addrs(top, bottom).map_err(|_| ExcelError::Ref)?
    };
    let result = Reference::single(base.sheet_id.clone(), base.sheet_name.clone(), bounds);
    ctx.record_dynamic_reference("OFFSET", &result);
    Ok(Value::Reference(result))
}

fn sheet_needs_quotes(sheet: &str) -> bool {
    let mut chars = sheet.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first.is_ascii_digit() {
        return true;
    }
    if !(first.is_ascii_alphabetic() || first == '_') {
        return true;
    }
    !sheet
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

fn quote_sheet_name(sheet: &str) -> String {
    if !sheet_needs_quotes(sheet) {
        return sheet.to_owned();
    }
    let quote = '\'';
    let mut result = String::with_capacity(sheet.len() + 2);
    result.push(quote);
    for ch in sheet.chars() {
        if ch == quote {
            result.push(quote);
        }
        result.push(ch);
    }
    result.push(quote);
    result
}

pub(super) fn fn_address(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let row_number = arg_number(ctx, args, 0)?;
    let column_number = arg_number(ctx, args, 1)?;
    let abs_number = arg_number_or(ctx, args, 2, 1.0)?;
    let a1 = arg_bool_or(ctx, args, 3, true)?;
    let Some(row) = trunc_i64(row_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(col) = trunc_i64(column_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(abs_num) = trunc_i64(abs_number) else {
        return Err(ExcelError::Value.into());
    };
    if !(1..=i64::from(MAX_ROWS)).contains(&row)
        || !(1..=i64::from(MAX_COLS)).contains(&col)
        || !(1..=4).contains(&abs_num)
    {
        return Err(ExcelError::Value.into());
    }
    let row = u32::try_from(row).map_err(|_| ExcelError::Value)?;
    let col = u32::try_from(col).map_err(|_| ExcelError::Value)?;
    let addr = CellAddr::new(row, col).map_err(|_| ExcelError::Value)?;
    let row_absolute = abs_num == 1 || abs_num == 2;
    let col_absolute = abs_num == 1 || abs_num == 3;
    let address = if a1 {
        CellRef::with_absolute(addr, col_absolute, row_absolute).to_a1()
    } else {
        let row_part = if row_absolute {
            format!("R{row}")
        } else {
            format!("R[{row}]")
        };
        let col_part = if col_absolute {
            format!("C{col}")
        } else {
            format!("C[{col}]")
        };
        format!("{row_part}{col_part}")
    };
    let result = if args.len() > 4 && !is_missing_slot(args, 4) {
        let sheet = arg_text(ctx, args, 4)?;
        if sheet.is_empty() {
            address
        } else {
            format!("{}!{}", quote_sheet_name(&sheet), address)
        }
    } else {
        address
    };
    Ok(Value::Text(result))
}

pub(super) fn fn_areas(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            if reference.is_empty() {
                Err(ExcelError::Ref.into())
            } else {
                Ok(Value::Number(reference.areas().len() as f64))
            }
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn sheet_position(
    ctx: &dyn FunctionContext,
    sheet_id: &teburu_core::ids::SheetId,
) -> Option<usize> {
    ctx.workbook()
        .sheets()
        .iter()
        .position(|sheet| sheet.id() == sheet_id)
        .map(|index| index + 1)
}

pub(super) fn fn_sheet(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    if args.is_empty() || is_missing_slot(args, 0) {
        return match sheet_position(ctx, ctx.current_sheet_id()) {
            Some(position) => Ok(Value::Number(position as f64)),
            None => Err(ExcelError::Ref.into()),
        };
    }
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.first_area() else {
                return Err(ExcelError::Ref.into());
            };
            match sheet_position(ctx, &area.sheet_id) {
                Some(position) => Ok(Value::Number(position as f64)),
                None => Err(ExcelError::Ref.into()),
            }
        }
        Value::Text(name) => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(ExcelError::Value.into());
            }
            match ctx
                .workbook()
                .sheets()
                .iter()
                .position(|sheet| sheet.name().as_str().eq_ignore_ascii_case(trimmed))
            {
                Some(index) => Ok(Value::Number((index + 1) as f64)),
                None => Err(ExcelError::Na.into()),
            }
        }
        Value::Empty | Value::Missing => match sheet_position(ctx, ctx.current_sheet_id()) {
            Some(position) => Ok(Value::Number(position as f64)),
            None => Err(ExcelError::Ref.into()),
        },
        _ => Err(ExcelError::Value.into()),
    }
}

pub(super) fn fn_sheets(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    if args.is_empty() || is_missing_slot(args, 0) {
        return Ok(Value::Number(ctx.workbook().sheets().len() as f64));
    }
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            if reference.is_empty() {
                return Err(ExcelError::Ref.into());
            }
            let mut sheets = BTreeSet::new();
            for area in reference.areas() {
                sheets.insert(area.sheet_id.clone());
            }
            Ok(Value::Number(sheets.len() as f64))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

pub(super) fn fn_formulatext(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Err(ExcelError::Value.into());
            };
            let addr = area.top_left();
            match ctx.formula_text(&area.sheet_id, addr) {
                Some(text) => Ok(Value::Text(text)),
                None => Err(ExcelError::Na.into()),
            }
        }
        _ => Err(ExcelError::Value.into()),
    }
}
