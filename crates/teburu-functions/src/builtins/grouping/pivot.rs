use super::{
    Aggregator, Array, AxisGroup, BTreeMap, BuiltinAgg, CallArg, EvalError, ExcelError,
    FunctionContext, FunctionResult, GroupKeyPart, ParentKey, Value, aggregation, arg_raw,
    array_arg_value, axis_groups, check_output_size, filter_rows, header_flags, header_mode,
    header_row_values, is_missing_slot, optional_array_arg, parse_sort_order, parse_total_depth,
    row_group_key, row_label, trunc_i64,
};

fn parse_relative_to(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    if is_missing_slot(args, index) {
        return Ok(0);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(0);
    }
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    let number = teburu_calc::coerce::coerce_to_number(&raw, &locale)?;
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if !(0..=4).contains(&code) {
        return Err(ExcelError::Value.into());
    }
    Ok(code)
}

fn parent_key(mode: i64, r: usize, c: usize, row: &AxisGroup, column: &AxisGroup) -> ParentKey {
    if mode == 3 {
        (row.level, row.parent, c)
    } else {
        (column.level, column.parent, r)
    }
}

pub(super) fn fn_pivotby(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let row_fields = array_arg_value(ctx, args, 0)?;
    let col_fields = optional_array_arg(ctx, args, 1)?;
    let values = array_arg_value(ctx, args, 2)?;
    let agg = aggregation(ctx, args.get(3).ok_or(ExcelError::Value)?, &values)?;
    if row_fields.rows() != values.rows() {
        return Err(ExcelError::Value.into());
    }
    if let Some(cols) = &col_fields
        && cols.rows() != values.rows()
    {
        return Err(ExcelError::Value.into());
    }
    let field_mode = header_mode(ctx, args, 4)?;
    let levels = row_fields
        .cols()
        .max(col_fields.as_ref().map_or(0, Array::cols));
    let (has_header, show_header) = header_flags(field_mode, levels.max(agg.width()), &values);
    let data_start = usize::from(has_header);
    if values.rows() <= data_start {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let row_total_depth = parse_total_depth(ctx, args, 5, row_fields.cols())?;
    let row_sort_order = parse_sort_order(ctx, args, 6, row_fields.cols())?;
    let col_total_depth =
        parse_total_depth(ctx, args, 7, col_fields.as_ref().map_or(0, Array::cols))?;
    let col_sort_order =
        parse_sort_order(ctx, args, 8, col_fields.as_ref().map_or(0, Array::cols))?;
    let filter = filter_rows(ctx, args, 9, values.rows(), data_start)?;
    let relative_to = parse_relative_to(ctx, args, 10)?;

    let row_cols = row_fields.cols();
    let value_cols = agg.width();
    let col_cols = col_fields.as_ref().map_or(0, Array::cols);

    let mut row_group_map: BTreeMap<Vec<GroupKeyPart>, Vec<usize>> = BTreeMap::new();
    let mut col_group_map: BTreeMap<Vec<GroupKeyPart>, Vec<usize>> = BTreeMap::new();
    let mut data_rows: Vec<usize> = Vec::new();
    for row in data_start..row_fields.rows() {
        if !filter.get(row).copied().unwrap_or(false) {
            continue;
        }
        data_rows.push(row);
        let row_key = row_group_key(&row_fields, row, row_cols)?;
        row_group_map.entry(row_key).or_default().push(row);
        let col_key = match &col_fields {
            Some(cols) => row_group_key(cols, row, col_cols)?,
            None => vec![GroupKeyPart::Blank],
        };
        col_group_map.entry(col_key).or_default().push(row);
    }
    if row_group_map.is_empty() {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let mut row_groups = axis_groups(
        ctx,
        row_group_map,
        row_cols,
        row_total_depth,
        &row_sort_order,
        false,
    )?;
    let mut col_groups = axis_groups(
        ctx,
        col_group_map,
        col_cols,
        col_total_depth,
        &col_sort_order,
        false,
    )?;
    let header_rows = if show_header {
        col_cols + usize::from(col_cols == 0 || value_cols > 1)
    } else {
        0
    };
    let out_rows = (row_groups.len() + usize::from(row_total_depth != 0))
        .saturating_mul(agg.height())
        .saturating_add(header_rows);
    let out_cols = row_cols.saturating_add(
        (col_groups.len() + usize::from(col_total_depth != 0)).saturating_mul(value_cols),
    );
    check_output_size(ctx, out_rows, out_cols)?;
    let grand = agg.basis(&data_rows);
    agg.sort_axis(
        ctx,
        &mut row_groups,
        row_cols,
        row_sort_order.measure,
        &grand,
    )?;
    agg.sort_axis(
        ctx,
        &mut col_groups,
        col_cols,
        col_sort_order.measure,
        &grand,
    )?;
    let mut flat = Vec::with_capacity(out_rows * out_cols);
    for level in 0..header_rows {
        if level + 1 == header_rows {
            flat.extend(header_row_values(
                ctx,
                &row_fields,
                has_header,
                "Row Field",
                row_cols,
            ));
        } else {
            flat.extend(std::iter::repeat_n(Value::Empty, row_cols));
        }
        let measures = (level == col_cols).then(|| agg.labels(ctx, has_header));
        let leading = (col_total_depth < 0).then_some(None);
        let trailing = (col_total_depth > 0).then_some(None);
        for group in leading
            .into_iter()
            .chain(col_groups.iter().map(Some))
            .chain(trailing)
        {
            if let Some(labels) = &measures {
                flat.extend_from_slice(labels);
                continue;
            }
            let label = match group {
                Some(g) if level < g.level => col_fields
                    .as_ref()
                    .and_then(|cols| cols.get(g.rows[0], level))
                    .cloned()
                    .ok_or(ExcelError::Value)?,
                _ if level == group.map_or(0, |g| g.level) => Value::Text("Total".into()),
                _ => Value::Empty,
            };
            flat.extend(std::iter::repeat_n(label, value_cols));
        }
    }

    let stride = col_total_depth.unsigned_abs().max(1) as usize;
    let mut column_for_row = vec![0; values.rows() * stride];
    let mut columns = Vec::with_capacity(col_groups.len());
    for (col, group) in col_groups.iter().enumerate() {
        let offset = if group.level == col_cols {
            0
        } else {
            group.level
        };
        for &row in &group.rows {
            column_for_row[row * stride + offset] = col;
        }
        columns.push(agg.basis(&group.rows));
    }
    let mut parent_rows = BTreeMap::<ParentKey, Vec<usize>>::new();
    let needs_parents = agg.functions.iter().any(|function| match function {
        Aggregator::Builtin(op) => matches!(op, BuiltinAgg::PercentOf),
        Aggregator::Lambda(f) => matches!(f,Value::Lambda(l) if l.arity()>=2),
    });
    if needs_parents && ((relative_to == 3 && row_cols > 1) || (relative_to == 4 && col_cols > 1)) {
        let memberships = (data_rows.len() as u64)
            .saturating_mul(row_total_depth.unsigned_abs().max(1))
            .saturating_mul(stride as u64);
        let margin_groups = match relative_to {
            3 if col_total_depth != 0 => &row_groups[..],
            4 if row_total_depth != 0 => &col_groups[..],
            _ => &[],
        };
        let memberships = margin_groups.iter().fold(memberships, |count, group| {
            count.saturating_add(group.rows.len() as u64)
        });
        if memberships > ctx.max_array_cells() {
            return Err(EvalError::ArrayLimitExceeded {
                cells: memberships,
                limit: ctx.max_array_cells(),
            }
            .into());
        }
        ctx.consume_fuel(memberships)?;
        // A margin has no opposite group. Collect each sibling once, even
        // when the other axis has several visible subtotal levels.
        for group in margin_groups {
            parent_rows
                .entry((group.level, group.parent, usize::MAX))
                .or_default()
                .extend_from_slice(&group.rows);
        }
        for (r, group) in row_groups.iter().enumerate() {
            for &row in &group.rows {
                for &c in &column_for_row[row * stride..(row + 1) * stride] {
                    let key = parent_key(relative_to, r, c, group, &col_groups[c]);
                    parent_rows.entry(key).or_default().push(row);
                }
            }
        }
    }
    let parents = parent_rows
        .iter_mut()
        .map(|(&key, rows)| {
            rows.sort_unstable();
            (key, agg.basis(rows))
        })
        .collect::<BTreeMap<_, _>>();
    let mut buckets = vec![Vec::new(); columns.len()];
    let empty = agg.basis(&[]);
    let mut append_row = |index: Option<usize>| -> FunctionResult<()> {
        let group = index.map(|i| &row_groups[i]);
        let rows = group.map_or(data_rows.as_slice(), |group| group.rows.as_slice());
        let row_basis = agg.basis(rows);
        if group.is_some() {
            for &row in rows {
                for &col in &column_for_row[row * stride..(row + 1) * stride] {
                    buckets[col].push(row);
                }
            }
        }
        let margin = match (relative_to, group) {
            (1 | 4, Some(_)) => &row_basis,
            (3, Some(g)) => parents
                .get(&(g.level, g.parent, usize::MAX))
                .unwrap_or(&grand),
            _ => &grand,
        };
        for layer in 0..agg.height() {
            flat.extend(match group {
                Some(group) => group.label(&row_fields)?,
                None => row_label(&row_fields, None)?,
            });
            if col_total_depth < 0 {
                agg.append(ctx, &mut flat, rows, margin, layer)?;
            }
            if let Some((r, group)) = index.zip(group) {
                for (c, (bucket, column)) in buckets.iter_mut().zip(&columns).enumerate() {
                    let basis = if parents.is_empty() {
                        match relative_to {
                            0 | 3 => column,
                            1 | 4 => &row_basis,
                            _ => &grand,
                        }
                    } else {
                        let key = parent_key(relative_to, r, c, group, &col_groups[c]);
                        parents.get(&key).unwrap_or(&empty)
                    };
                    agg.append(ctx, &mut flat, bucket, basis, layer)?;
                    if layer + 1 == agg.height() {
                        bucket.clear();
                    }
                }
            } else {
                for (column, g) in columns.iter().zip(&col_groups) {
                    let basis = match relative_to {
                        0 | 3 => column,
                        4 => parents
                            .get(&(g.level, g.parent, usize::MAX))
                            .unwrap_or(&grand),
                        _ => &grand,
                    };
                    agg.append(ctx, &mut flat, column.rows, basis, layer)?;
                }
            }
            if col_total_depth > 0 {
                agg.append(ctx, &mut flat, rows, margin, layer)?;
            }
        }
        Ok(())
    };
    if row_total_depth < 0 {
        append_row(None)?;
    }
    for index in 0..row_groups.len() {
        append_row(Some(index))?;
    }
    if row_total_depth > 0 {
        append_row(None)?;
    }
    Ok(Value::Array(ctx.make_array(out_rows, out_cols, flat)?))
}
