use super::{
    BTreeMap, CallArg, ExcelError, FunctionContext, FunctionResult, GroupKeyPart, Value,
    aggregation, arg_raw, array_arg_value, axis_groups, check_output_size, filter_rows,
    header_flags, header_mode, header_row_values, is_missing_slot, parse_sort_order,
    parse_total_depth, row_group_key, row_label, siblings, sort_key, trunc_i64,
};

pub(super) fn fn_groupby(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let row_fields = array_arg_value(ctx, args, 0)?;
    let values = array_arg_value(ctx, args, 1)?;
    let agg = aggregation(ctx, args.get(2).ok_or(ExcelError::Value)?, &values)?;
    if row_fields.rows() != values.rows() {
        return Err(ExcelError::Value.into());
    }
    let field_mode = header_mode(ctx, args, 3)?;
    let (has_header, show_header) =
        header_flags(field_mode, row_fields.cols().max(agg.width()), &values);
    let data_start = usize::from(has_header);
    if values.rows() <= data_start {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let mut table = false;
    let sort_order = parse_sort_order(ctx, args, 5, row_fields.cols())?;
    let filter = filter_rows(ctx, args, 6, values.rows(), data_start)?;
    if !is_missing_slot(args, 7) {
        let raw = arg_raw(ctx, args, 7)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        let locale = ctx.locale().clone();
        let number = teburu_calc::coerce::coerce_to_number(&raw, &locale)?;
        let Some(code) = trunc_i64(number) else {
            return Err(ExcelError::Value.into());
        };
        table = code == 1;
        if !matches!(code, 0 | 1) {
            return Err(ExcelError::Value.into());
        }
    }
    let row_cols = row_fields.cols();
    let value_cols = agg.width();
    let mut group_map: BTreeMap<Vec<GroupKeyPart>, Vec<usize>> = BTreeMap::new();
    for row in data_start..row_fields.rows() {
        if !filter.get(row).copied().unwrap_or(false) {
            continue;
        }
        let key = row_group_key(&row_fields, row, row_cols)?;
        group_map.entry(key).or_default().push(row);
    }
    if group_map.is_empty() {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let total_depth = parse_total_depth(ctx, args, 4, if table { 1 } else { row_cols })?;
    let groups = axis_groups(ctx, group_map, row_cols, total_depth, &sort_order, table)?;
    let out_cols = row_cols.saturating_add(value_cols);
    let out_rows = (groups.len() + usize::from(total_depth != 0))
        .saturating_mul(agg.height())
        .saturating_add(usize::from(show_header));
    check_output_size(ctx, out_rows, out_cols)?;
    if sort_order
        .measure
        .is_some_and(|(column, _)| column >= row_cols + values.cols())
    {
        return Err(ExcelError::Value.into());
    }
    let all_indices: Vec<_> = (data_start..values.rows())
        .filter(|&row| filter[row])
        .collect();
    let grand = agg.basis(&all_indices);
    let mut aggregated_rows = Vec::with_capacity(groups.len());
    let mut group_rows = |label: Vec<Value>, rows: &[usize]| -> FunctionResult<Vec<Value>> {
        let mut output = label;
        output.reserve(out_cols * agg.height() - row_cols);
        for layer in 0..agg.height() {
            if layer > 0 {
                output.extend_from_within(..row_cols);
            }
            agg.append(ctx, &mut output, rows, &grand, layer)?;
        }
        Ok(output)
    };
    for group in &groups {
        aggregated_rows.push(group_rows(group.label(&row_fields)?, &group.rows)?);
    }
    if let Some((column, descending)) = sort_order.measure {
        let column = row_cols + (column - row_cols) * agg.layer(0).len();
        let mut start = 0;
        for family in groups.chunk_by(siblings) {
            let end = start + family.len();
            aggregated_rows[start..end].sort_by(|a, b| {
                let cmp = sort_key(&a[column]).cmp(&sort_key(&b[column]));
                if descending { cmp.reverse() } else { cmp }
            });
            start = end;
        }
    }
    if total_depth != 0 {
        let total = group_rows(row_label(&row_fields, None)?, &all_indices)?;
        if total_depth < 0 {
            aggregated_rows.insert(0, total);
        } else {
            aggregated_rows.push(total);
        }
    }

    let mut header: Vec<Value> = Vec::new();
    if show_header {
        header.extend(header_row_values(
            ctx,
            &row_fields,
            has_header,
            "Row Field",
            row_cols,
        ));
        header.extend(agg.labels(ctx, has_header));
    }

    header.extend(aggregated_rows.into_iter().flatten());
    Ok(Value::Array(ctx.make_array(out_rows, out_cols, header)?))
}
