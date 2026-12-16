use super::{
    Aggregation, Array, AxisGroup, BTreeMap, Basis, CallArg, EvalError, ExcelError,
    FunctionContext, FunctionError, FunctionResult, GroupKeyPart, Ordering, SortOrder, Value,
    arg_raw, coerce_to_bool, group_key_part, is_missing_slot, trunc_i64, value_into_array,
};

pub(super) fn row_label(fields: &Array, row: Option<usize>) -> FunctionResult<Vec<Value>> {
    let Some(row) = row else {
        let mut label = vec![Value::Empty; fields.cols()];
        if let Some(first) = label.first_mut() {
            *first = Value::Text("Total".to_owned());
        }
        return Ok(label);
    };
    (0..fields.cols())
        .map(|col| {
            fields
                .get(row, col)
                .cloned()
                .ok_or_else(|| ExcelError::Value.into())
        })
        .collect()
}

pub(super) fn check_output_size(
    ctx: &dyn FunctionContext,
    rows: usize,
    cols: usize,
) -> FunctionResult<()> {
    let cells = u64::try_from(rows)
        .ok()
        .and_then(|rows| {
            u64::try_from(cols)
                .ok()
                .and_then(|cols| rows.checked_mul(cols))
        })
        .unwrap_or(u64::MAX);
    let limit = ctx.max_array_cells();
    if cells > limit {
        return Err(FunctionError::Eval(EvalError::ArrayLimitExceeded {
            cells,
            limit,
        }));
    }
    Ok(())
}

pub(super) fn filter_rows(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    total_rows: usize,
    data_start: usize,
) -> FunctionResult<Vec<bool>> {
    if is_missing_slot(args, index) {
        return Ok(vec![true; total_rows]);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(vec![true; total_rows]);
    }
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let array = value_into_array(ctx, raw)?;
    if array.rows() > 1 && array.cols() > 1 {
        return Err(ExcelError::Value.into());
    }
    let len = array.len();
    let aligned_to_all = len == total_rows;
    let aligned_to_data = len == total_rows.saturating_sub(data_start);
    if !aligned_to_all && !aligned_to_data {
        return Err(ExcelError::Value.into());
    }
    let mut flags = vec![true; total_rows];
    for (row, flag) in flags.iter_mut().enumerate().take(total_rows) {
        let source_index = if row < data_start {
            if aligned_to_all {
                row
            } else {
                continue;
            }
        } else if aligned_to_all {
            row
        } else {
            row - data_start
        };
        let Some(value) = array.values().get(source_index) else {
            return Err(ExcelError::Value.into());
        };
        if row < data_start {
            *flag = aligned_to_all && coerce_to_bool(value).unwrap_or(true);
            continue;
        }
        let include = match value {
            Value::Error(error) => return Err((*error).into()),
            other => coerce_to_bool(other)?,
        };
        *flag = include;
    }
    Ok(flags)
}

pub(super) fn parse_sort_order(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    fields: usize,
) -> FunctionResult<SortOrder> {
    let mut order = SortOrder::default();
    if is_missing_slot(args, index) {
        return Ok(order);
    }
    let raw = ctx.evaluate_value(&args[index])?;
    let keys = match &raw {
        Value::Empty | Value::Missing => return Ok(order),
        Value::Array(a) if a.rows() == 1 || a.cols() == 1 => a.values(),
        Value::Array(_) => return Err(ExcelError::Value.into()),
        other => std::slice::from_ref(other),
    };
    let mut seen = vec![false; fields];
    for key in keys {
        let n = teburu_calc::coerce::coerce_to_number(key, ctx.locale())?;
        let code = trunc_i64(n).ok_or(ExcelError::Value)?;
        if code == 0 && keys.len() == 1 {
            return Ok(order);
        }
        let col = usize::try_from(code.unsigned_abs())
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or(ExcelError::Value)?;
        if col >= fields && keys.len() == 1 {
            order.measure = Some((col, code < 0));
        } else if col >= fields || seen[col] {
            return Err(ExcelError::Value.into());
        } else {
            seen[col] = true;
            order.fields.push((col, code < 0));
        }
    }
    Ok(order)
}

pub(super) fn parse_total_depth(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    fields: usize,
) -> FunctionResult<i64> {
    let max = fields.max(1) as i64;
    if is_missing_slot(args, index) {
        return Ok(max);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(max);
    }
    let code = teburu_calc::coerce::coerce_to_number(&raw, ctx.locale())?;
    trunc_i64(code)
        .filter(|n| (-max..=max).contains(n))
        .ok_or_else(|| ExcelError::Value.into())
}

impl AxisGroup {
    pub(super) fn label(&self, fields: &Array) -> FunctionResult<Vec<Value>> {
        let mut label = row_label(fields, Some(self.rows[0]))?;
        if self.level < fields.cols() {
            label[self.level] = Value::Text("Total".into());
            label[self.level + 1..].fill(Value::Empty);
        }
        Ok(label)
    }
}

pub(super) fn axis_groups(
    ctx: &mut dyn FunctionContext,
    groups: BTreeMap<Vec<GroupKeyPart>, Vec<usize>>,
    fields: usize,
    depth: i64,
    order: &SortOrder,
    table: bool,
) -> FunctionResult<Vec<AxisGroup>> {
    let levels = depth.unsigned_abs().saturating_sub(1) as usize;
    let mut leaves: Vec<_> = groups.into_iter().collect();
    if !order.fields.is_empty() {
        // A hierarchy always compares parents first, even if the caller omits them.
        let mut hierarchy = Vec::new();
        let keys = if table {
            &order.fields
        } else {
            hierarchy.extend((0..fields).map(|col| (col, false)));
            for &(col, descending) in &order.fields {
                hierarchy[col].1 = descending;
            }
            &hierarchy
        };
        leaves.sort_by(|(a, _), (b, _)| {
            for &(col, descending) in keys {
                let cmp = a[col].cmp(&b[col]);
                if !cmp.is_eq() {
                    return if descending { cmp.reverse() } else { cmp };
                }
            }
            Ordering::Equal
        });
    }
    // Visit each parent before its children. Reverse both traversals for trailing totals.
    if depth > 1 {
        leaves.reverse();
    }
    let mut output: Vec<AxisGroup> = Vec::with_capacity(leaves.len());
    let mut active: Vec<usize> = Vec::with_capacity(levels);
    let mut previous = Vec::new();
    let mut parent = 0;
    for (key, rows) in leaves {
        if !table && fields > 1 && key[..fields - 1] != previous[..previous.len().saturating_sub(1)]
        {
            parent += 1;
        }
        if levels != 0 {
            ctx.consume_fuel((levels * rows.len()) as u64)?;
            let common = key
                .iter()
                .zip(&previous)
                .take(levels)
                .take_while(|(a, b)| a == b)
                .count();
            active.truncate(common);
            for level in common + 1..=levels {
                let ancestor = active.last().map_or(0, |i| i + 1);
                active.push(output.len());
                output.push(AxisGroup {
                    parent: ancestor,
                    subtotal: true,
                    rows: Vec::new(),
                    level,
                });
            }
            for &index in &active {
                output[index].rows.extend_from_slice(&rows);
            }
        }
        previous = key;
        output.push(AxisGroup {
            parent,
            subtotal: false,
            rows,
            level: fields,
        });
    }
    if depth > 1 {
        output.reverse();
    }
    // Lambdas see the original source order, independent of display sorting.
    for group in &mut output {
        if group.level < fields {
            group.rows.sort_unstable();
        }
    }
    Ok(output)
}

pub(super) fn siblings(a: &AxisGroup, b: &AxisGroup) -> bool {
    !a.subtotal && !b.subtotal && a.parent == b.parent
}

pub(super) fn sort_key(value: &Value) -> GroupKeyPart {
    group_key_part(value).unwrap_or(GroupKeyPart::Blank)
}

impl Aggregation<'_> {
    // PIVOTBY sorts an axis by the requested measure across the opposite axis,
    // even if the corresponding total is hidden.
    pub(super) fn sort_axis(
        &self,
        ctx: &mut dyn FunctionContext,
        groups: &mut [AxisGroup],
        fields: usize,
        order: Option<(usize, bool)>,
        grand: &Basis<'_>,
    ) -> FunctionResult<()> {
        let Some((col, descending)) = order.filter(|&(col, _)| col >= fields) else {
            return Ok(());
        };
        let measure = col - fields;
        if measure >= self.values.cols() {
            return Err(ExcelError::Value.into());
        }
        let mut keys = vec![GroupKeyPart::Blank; self.values.rows()];
        let mut row = Vec::new();
        for family in groups
            .chunk_by_mut(siblings)
            .filter(|family| family.len() > 1)
        {
            for group in family.iter() {
                row.clear();
                self.append(ctx, &mut row, &group.rows, grand, 0)?;
                keys[group.rows[0]] = sort_key(&row[measure * self.layer(0).len()]);
            }
            family.sort_by(|a, b| {
                let cmp = keys[a.rows[0]].cmp(&keys[b.rows[0]]);
                if descending { cmp.reverse() } else { cmp }
            });
        }
        Ok(())
    }
}

pub(super) fn header_row_values(
    ctx: &dyn FunctionContext,
    array: &Array,
    has_header: bool,
    prefix: &str,
    count: usize,
) -> Vec<Value> {
    let mut values = Vec::with_capacity(count);
    for col in 0..count {
        if has_header && let Some(value) = array.get(0, col) {
            values.push(value.clone());
        } else {
            values.push(Value::Text(format!("{prefix} {}", col + 1)));
        }
    }
    let _ = ctx;
    values
}
