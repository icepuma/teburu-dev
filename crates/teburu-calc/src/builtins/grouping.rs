//! Modern dynamic-array grouping/pivot/range-trimming functions:
//! `GROUPBY`, `PIVOTBY`, and `TRIMRANGE`.
//!
//! These Microsoft 365 preview functions are implemented with deterministic,
//! documented semantics over bounded runtime arrays/references:
//!
//! * `TRIMRANGE(range, [trim_rows], [trim_cols])` scans from the edges for
//!   non-blank cells (`Value::Empty`/`Missing` are blank; empty text `""` is a
//!   value) and returns a trimmed [`Reference`] for reference input or a
//!   bounded array/scalar for value input. All-blank input yields `#CALC!`;
//!   `trim_rows`/`trim_cols` accept `0..=3` (bit 1 leading, bit 2 trailing).
//! * `GROUPBY(row_fields, values, function, [field_headers], [total_depth],
//!   [sort_order], [filter_array], [field_relationship])` groups rows by
//!   case-insensitive field keys and aggregates each `values` column with an
//!   eta-reduced built-in name (bare `SUM`/`AVERAGE`/`COUNT`/`COUNTA`/`MAX`/
//!   `MIN`/`MEDIAN`/`PRODUCT`/`PERCENTOF`, or text spelling) or a `LAMBDA`.
//!   `field_headers` 0/1/2/3, `filter_array` length checks, scalar
//!   `sort_order`, and grand-total rows (`total_depth`) are supported.
//! * `PIVOTBY(row_fields, col_fields, values, function, [field_headers],
//!   [row_total_depth], [row_sort_order], [col_total_depth], [col_sort_order],
//!   [filter_array], [relative_to])` builds a deterministic row-group by
//!   column-group aggregation matrix. Missing `col_fields` creates a single
//!   column group; `relative_to` 0..=4 selects the `PERCENTOF` denominator
//!   basis (column total, row total, grand total; parent modes use the same
//!   flat-set totals because subtotal hierarchies are not materialized).
//!
//! Ambiguous preview semantics (subtotal hierarchies, multi-row column header
//! layouts, vector aggregators/lambdas, header auto-detection corners) are
//! documented as `conformance_pending` in `PARITY-NOTES.md` (`NEW-002`,
//! `NEW-003`). Inputs are bounded by runtime array limits and fuel; output
//! arrays honor `FunctionContext::max_array_cells` with typed limit errors.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, CellRef, RangeRef};
use teburu_core::value::ExcelError;

use crate::coerce::{coerce_to_bool, coerce_to_text};
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::ir::BoundExprKind;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Reference, Value};

use super::{
    arg_number, arg_raw, is_missing_slot, meta, register_native, trunc_i64, value_to_array,
};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Lookup;
    register_native(
        registry,
        meta("GROUPBY", 3, Some(8), cat)
            .with_prefix("_xlfn.")
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "GROUPBY",
        fn_groupby,
    )?;
    register_native(
        registry,
        meta("PIVOTBY", 4, Some(11), cat)
            .with_prefix("_xlfn.")
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "PIVOTBY",
        fn_pivotby,
    )?;
    register_native(
        registry,
        meta("TRIMRANGE", 1, Some(3), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "TRIMRANGE",
        fn_trimrange,
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// TRIMRANGE
// ---------------------------------------------------------------------------

fn trim_code(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    if is_missing_slot(args, index) {
        return Ok(3);
    }
    let value = arg_number(ctx, args, index)?;
    let Some(code) = trunc_i64(value) else {
        return Err(ExcelError::Value.into());
    };
    if !(0..=3).contains(&code) {
        return Err(ExcelError::Value.into());
    }
    Ok(code)
}

fn trimmed_axis(
    original_start: usize,
    original_end: usize,
    nonblank_start: usize,
    nonblank_end: usize,
    code: i64,
) -> (usize, usize) {
    let start = if code & 1 != 0 {
        nonblank_start
    } else {
        original_start
    };
    let end = if code & 2 != 0 {
        nonblank_end
    } else {
        original_end
    };
    (start, end)
}

fn fn_trimrange(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let trim_rows = trim_code(ctx, args, 1)?;
    let trim_cols = trim_code(ctx, args, 2)?;
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Ok(Value::Error(ExcelError::Value));
            };
            let sheet_id = area.sheet_id.clone();
            let sheet_name = area.sheet_name.clone();
            let bounds = area.bounds;
            let top = bounds.top_left();
            let bottom = bounds.bottom_right();
            let mut min_row = u32::MAX;
            let mut max_row = 0u32;
            let mut min_col = u32::MAX;
            let mut max_col = 0u32;
            let targets = ctx.populated_cells_in_reference(&reference);
            for (target_sheet, addr) in targets {
                ctx.consume_fuel(1)?;
                if target_sheet != sheet_id {
                    continue;
                }
                let value = ctx.cell_value(&target_sheet, addr)?;
                if matches!(value, Value::Empty | Value::Missing) {
                    continue;
                }
                min_row = min_row.min(addr.row());
                max_row = max_row.max(addr.row());
                min_col = min_col.min(addr.col());
                max_col = max_col.max(addr.col());
            }
            if min_row == u32::MAX {
                return Ok(Value::Error(ExcelError::Calc));
            }
            let (first_row, last_row) = trimmed_axis(
                top.row() as usize,
                bottom.row() as usize,
                min_row as usize,
                max_row as usize,
                trim_rows,
            );
            let (first_col, last_col) = trimmed_axis(
                top.col() as usize,
                bottom.col() as usize,
                min_col as usize,
                max_col as usize,
                trim_cols,
            );
            let first_row = u32::try_from(first_row).map_err(|_| ExcelError::Value)?;
            let last_row = u32::try_from(last_row).map_err(|_| ExcelError::Value)?;
            let first_col = u32::try_from(first_col).map_err(|_| ExcelError::Value)?;
            let last_col = u32::try_from(last_col).map_err(|_| ExcelError::Value)?;
            let top_left = CellAddr::new(first_row, first_col).map_err(|_| ExcelError::Value)?;
            let bottom_right = CellAddr::new(last_row, last_col).map_err(|_| ExcelError::Value)?;
            let new_bounds = if top_left == bottom_right {
                RangeRef::single(CellRef::new(top_left))
            } else {
                RangeRef::from_addrs(top_left, bottom_right).map_err(|_| ExcelError::Value)?
            };
            let result = Reference::single(sheet_id, sheet_name, new_bounds);
            ctx.record_dynamic_reference("TRIMRANGE", &result);
            Ok(Value::Reference(result))
        }
        Value::Array(array) => trim_array_value(ctx, &array, trim_rows, trim_cols),
        Value::Empty | Value::Missing => Ok(Value::Error(ExcelError::Calc)),
        Value::Lambda(_) => Ok(Value::Error(ExcelError::Value)),
        other => {
            if matches!(other, Value::Empty | Value::Missing) {
                Ok(Value::Error(ExcelError::Calc))
            } else {
                Ok(other)
            }
        }
    }
}

fn trim_array_value(
    ctx: &mut dyn FunctionContext,
    array: &Array,
    trim_rows: i64,
    trim_cols: i64,
) -> FunctionResult<Value> {
    let rows = array.rows();
    let cols = array.cols();
    let mut min_row = usize::MAX;
    let mut max_row = 0usize;
    let mut min_col = usize::MAX;
    let mut max_col = 0usize;
    for row in 0..rows {
        for col in 0..cols {
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if matches!(value, Value::Empty | Value::Missing) {
                continue;
            }
            min_row = min_row.min(row);
            max_row = max_row.max(row);
            min_col = min_col.min(col);
            max_col = max_col.max(col);
        }
    }
    if min_row == usize::MAX {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let (first_row, last_row) = trimmed_axis(0, rows - 1, min_row, max_row, trim_rows);
    let (first_col, last_col) = trimmed_axis(0, cols - 1, min_col, max_col, trim_cols);
    let out_rows = last_row - first_row + 1;
    let out_cols = last_col - first_col + 1;
    let mut values = Vec::with_capacity(out_rows.saturating_mul(out_cols));
    for row in first_row..=last_row {
        for col in first_col..=last_col {
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(value.clone());
        }
    }
    let result = ctx.make_array(out_rows, out_cols, values)?;
    Ok(Value::Array(result))
}

// ---------------------------------------------------------------------------
// Shared grouping helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum GroupKeyPart {
    Blank,
    Number(f64),
    Text(String),
    Bool(bool),
}

impl PartialEq for GroupKeyPart {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Blank, Self::Blank) => true,
            (Self::Number(left), Self::Number(right)) => left == right,
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            _ => false,
        }
    }
}

impl Eq for GroupKeyPart {}

impl PartialOrd for GroupKeyPart {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for GroupKeyPart {
    fn cmp(&self, other: &Self) -> Ordering {
        let rank = |part: &Self| match part {
            Self::Blank => 0u8,
            Self::Number(_) => 1,
            Self::Text(_) => 2,
            Self::Bool(_) => 3,
        };
        match (self, other) {
            (Self::Blank, Self::Blank) => Ordering::Equal,
            (Self::Number(left), Self::Number(right)) => left.total_cmp(right),
            (Self::Text(left), Self::Text(right)) => left.cmp(right),
            (Self::Bool(left), Self::Bool(right)) => left.cmp(right),
            _ => rank(self).cmp(&rank(other)),
        }
    }
}

fn group_key_part(value: &Value) -> Result<GroupKeyPart, ExcelError> {
    match value {
        Value::Error(error) => Err(*error),
        Value::Number(number) => {
            if !number.is_finite() {
                return Err(ExcelError::Num);
            }
            let normalized = if *number == 0.0 { 0.0 } else { *number };
            Ok(GroupKeyPart::Number(normalized))
        }
        Value::Text(text) => Ok(GroupKeyPart::Text(text.to_lowercase())),
        Value::Bool(boolean) => Ok(GroupKeyPart::Bool(*boolean)),
        Value::Empty | Value::Missing => Ok(GroupKeyPart::Blank),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

fn row_group_key(array: &Array, row: usize, cols: usize) -> Result<Vec<GroupKeyPart>, ExcelError> {
    let mut key = Vec::with_capacity(cols);
    for col in 0..cols {
        let Some(value) = array.get(row, col) else {
            return Err(ExcelError::Value);
        };
        key.push(group_key_part(value)?);
    }
    Ok(key)
}

fn cell_text(ctx: &dyn FunctionContext, value: &Value) -> String {
    let locale = ctx.locale().clone();
    match value {
        Value::Empty | Value::Missing => String::new(),
        other => coerce_to_text(other, &locale).unwrap_or_default(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderMode {
    Auto,
    No,
    InputHide,
    InputShow,
    Generate,
}

fn header_mode(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<HeaderMode> {
    if is_missing_slot(args, index) {
        return Ok(HeaderMode::Auto);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(HeaderMode::Auto);
    }
    let value = match raw {
        Value::Error(error) => return Err(error.into()),
        other => other,
    };
    let locale = ctx.locale().clone();
    let number = crate::coerce::coerce_to_number(&value, &locale)?;
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    Ok(match code {
        0 => HeaderMode::No,
        1 => HeaderMode::InputHide,
        2 => HeaderMode::Generate,
        3 => HeaderMode::InputShow,
        _ => return Err(ExcelError::Value.into()),
    })
}

fn detect_headers(values: &Array) -> bool {
    if values.rows() < 2 || values.cols() == 0 {
        return false;
    }
    matches!(values.get(0, 0), Some(Value::Text(_)))
        && matches!(values.get(1, 0), Some(Value::Number(_)))
}

fn header_flags(mode: HeaderMode, row_fields: &Array, values: &Array) -> (bool, bool) {
    match mode {
        HeaderMode::Auto => {
            let has_header = detect_headers(values);
            let show = has_header && (row_fields.cols() > 1 || values.cols() > 1);
            (has_header, show)
        }
        HeaderMode::No => (false, false),
        HeaderMode::InputHide => (true, false),
        HeaderMode::InputShow => (true, true),
        HeaderMode::Generate => (false, true),
    }
}

fn array_arg_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Array> {
    let raw = arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    value_to_array(ctx, &raw)
}

fn optional_array_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Option<Array>> {
    if is_missing_slot(args, index) {
        return Ok(None);
    }
    let raw = arg_raw(ctx, args, index)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Empty | Value::Missing => Ok(None),
        other => Ok(Some(value_to_array(ctx, &other)?)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinAgg {
    Sum,
    Average,
    Count,
    CountA,
    Max,
    Min,
    Median,
    Product,
    PercentOf,
}

impl BuiltinAgg {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_uppercase().as_str() {
            "SUM" | "_XLFN.SUM" => Self::Sum,
            "AVERAGE" | "_XLFN.AVERAGE" => Self::Average,
            "COUNT" | "_XLFN.COUNT" => Self::Count,
            "COUNTA" | "_XLFN.COUNTA" => Self::CountA,
            "MAX" | "_XLFN.MAX" => Self::Max,
            "MIN" | "_XLFN.MIN" => Self::Min,
            "MEDIAN" | "_XLFN.MEDIAN" => Self::Median,
            "PRODUCT" | "_XLFN.PRODUCT" => Self::Product,
            "PERCENTOF" | "_XLFN.PERCENTOF" => Self::PercentOf,
            _ => return None,
        })
    }
}

enum Aggregator {
    Builtin(BuiltinAgg),
    Lambda(Value),
}

fn aggregator_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Aggregator> {
    if let Some(CallArg::Lazy(expr)) = args.get(index)
        && let BoundExprKind::Name(name) = &expr.kind
    {
        let canonical = crate::functions::canonical_function_name(&name.raw);
        if let Some(op) = BuiltinAgg::from_name(&canonical) {
            return Ok(Aggregator::Builtin(op));
        }
    }
    let value = arg_raw(ctx, args, index)?;
    match value {
        Value::Lambda(_) => Ok(Aggregator::Lambda(value)),
        Value::Text(text) => BuiltinAgg::from_name(&text)
            .map(Aggregator::Builtin)
            .ok_or_else(|| ExcelError::Value.into()),
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Value.into()),
    }
}

fn numeric_values(values: &[Value]) -> Result<Vec<f64>, ExcelError> {
    let mut numbers = Vec::new();
    for value in values {
        match value {
            Value::Error(error) => return Err(*error),
            Value::Number(number) => {
                if !number.is_finite() {
                    return Err(ExcelError::Num);
                }
                numbers.push(*number);
            }
            _ => {}
        }
    }
    Ok(numbers)
}

fn builtin_aggregate(
    op: BuiltinAgg,
    values: &[Value],
    denominator: Option<f64>,
) -> Result<Value, ExcelError> {
    let numbers = numeric_values(values)?;
    let value = match op {
        BuiltinAgg::Sum => numbers.iter().sum::<f64>(),
        BuiltinAgg::Average => {
            if numbers.is_empty() {
                return Ok(Value::Error(ExcelError::Div0));
            }
            numbers.iter().sum::<f64>() / numbers.len() as f64
        }
        BuiltinAgg::Count => numbers.len() as f64,
        BuiltinAgg::CountA => values
            .iter()
            .filter(|value| !matches!(value, Value::Empty | Value::Missing))
            .count() as f64,
        BuiltinAgg::Max => {
            if numbers.is_empty() {
                0.0
            } else {
                numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            }
        }
        BuiltinAgg::Min => {
            if numbers.is_empty() {
                0.0
            } else {
                numbers.iter().copied().fold(f64::INFINITY, f64::min)
            }
        }
        BuiltinAgg::Median => {
            if numbers.is_empty() {
                return Ok(Value::Error(ExcelError::Num));
            }
            let mut sorted = numbers.clone();
            sorted.sort_by(f64::total_cmp);
            let middle = sorted.len() / 2;
            if sorted.len() % 2 == 0 {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            } else {
                sorted[middle]
            }
        }
        BuiltinAgg::Product => {
            if numbers.is_empty() {
                0.0
            } else {
                numbers.iter().product::<f64>()
            }
        }
        BuiltinAgg::PercentOf => {
            let total = denominator.unwrap_or(0.0);
            if total == 0.0 {
                return Ok(Value::Error(ExcelError::Div0));
            }
            numbers.iter().sum::<f64>() / total
        }
    };
    if value.is_finite() {
        Ok(Value::Number(value))
    } else {
        Ok(Value::Error(ExcelError::Num))
    }
}

fn aggregate_values(
    ctx: &mut dyn FunctionContext,
    aggregator: &Aggregator,
    values: &[Value],
    totals: Option<&[Value]>,
    denominator: Option<f64>,
) -> FunctionResult<Value> {
    for _ in 0..values.len() {
        ctx.consume_fuel(1)?;
    }
    match aggregator {
        Aggregator::Builtin(op) => {
            Ok(builtin_aggregate(*op, values, denominator).unwrap_or_else(Value::Error))
        }
        Aggregator::Lambda(lambda) => {
            let count = values.len().max(1);
            let mut column = if values.is_empty() {
                vec![Value::Empty]
            } else {
                values.to_vec()
            };
            if values.is_empty() {
                column.truncate(1);
            }
            let group_array = ctx.make_array(count, 1, column)?;
            let mut call_args = vec![Value::Array(group_array)];
            let arity = match lambda {
                Value::Lambda(closure) => closure.arity(),
                _ => 1,
            };
            if arity >= 2 {
                let total_values: Vec<Value> = totals.unwrap_or(values).to_vec();
                let total_count = total_values.len().max(1);
                let total_column = if total_values.is_empty() {
                    vec![Value::Empty]
                } else {
                    total_values
                };
                let total_array = ctx.make_array(total_count, 1, total_column)?;
                call_args.push(Value::Array(total_array));
            }
            let result = ctx.call_lambda(lambda, call_args)?;
            match result {
                Value::Array(_) => Ok(Value::Error(ExcelError::Value)),
                other => Ok(other),
            }
        }
    }
}

fn output_array(
    ctx: &dyn FunctionContext,
    rows: usize,
    cols: usize,
    values: Vec<Value>,
) -> FunctionResult<Value> {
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
    let array = ctx.make_array(rows, cols, values)?;
    Ok(Value::Array(array))
}

fn filter_rows(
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
    let array = value_to_array(ctx, &raw)?;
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

fn parse_sort_order(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Option<(usize, bool)>> {
    if is_missing_slot(args, index) {
        return Ok(None);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(None);
    }
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    let number = crate::coerce::coerce_to_number(&raw, &locale)?;
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if code == 0 {
        return Ok(None);
    }
    let descending = code < 0;
    let column = usize::try_from(code.unsigned_abs()).map_err(|_| ExcelError::Value)?;
    Ok(Some((column.saturating_sub(1), descending)))
}

fn parse_total_depth(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    if is_missing_slot(args, index) {
        return Ok(1);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(1);
    }
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    let number = crate::coerce::coerce_to_number(&raw, &locale)?;
    trunc_i64(number).ok_or_else(|| ExcelError::Value.into())
}

fn compare_value_rows(left: &[Value], right: &[Value]) -> Ordering {
    for (left_value, right_value) in left.iter().zip(right.iter()) {
        let left_part = group_key_part(left_value).unwrap_or(GroupKeyPart::Blank);
        let right_part = group_key_part(right_value).unwrap_or(GroupKeyPart::Blank);
        let ordering = left_part.cmp(&right_part);
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn sort_rows_by_column(rows: &mut [Vec<Value>], column: Option<(usize, bool)>) {
    let Some((column, descending)) = column else {
        rows.sort_by(|left, right| compare_value_rows(left, right));
        return;
    };
    rows.sort_by(|left, right| {
        let left_part = left
            .get(column)
            .map(|value| group_key_part(value).unwrap_or(GroupKeyPart::Blank))
            .unwrap_or(GroupKeyPart::Blank);
        let right_part = right
            .get(column)
            .map(|value| group_key_part(value).unwrap_or(GroupKeyPart::Blank))
            .unwrap_or(GroupKeyPart::Blank);
        let ordering = left_part.cmp(&right_part);
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });
}

fn header_row_values(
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

// ---------------------------------------------------------------------------
// GROUPBY
// ---------------------------------------------------------------------------

#[allow(clippy::needless_range_loop)]
fn fn_groupby(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let row_fields = array_arg_value(ctx, args, 0)?;
    let values = array_arg_value(ctx, args, 1)?;
    let aggregator = aggregator_arg(ctx, args, 2)?;
    if row_fields.rows() != values.rows() {
        return Err(ExcelError::Value.into());
    }
    let field_mode = header_mode(ctx, args, 3)?;
    let (has_header, show_header) = header_flags(field_mode, &row_fields, &values);
    let data_start = usize::from(has_header);
    if values.rows() <= data_start {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let total_depth = parse_total_depth(ctx, args, 4)?;
    let sort_order = parse_sort_order(ctx, args, 5)?;
    let filter = filter_rows(ctx, args, 6, values.rows(), data_start)?;
    if !is_missing_slot(args, 7) {
        let raw = arg_raw(ctx, args, 7)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        let locale = ctx.locale().clone();
        let number = crate::coerce::coerce_to_number(&raw, &locale)?;
        let Some(code) = trunc_i64(number) else {
            return Err(ExcelError::Value.into());
        };
        if !matches!(code, 0 | 1) {
            return Err(ExcelError::Value.into());
        }
    }
    let row_cols = row_fields.cols();
    let value_cols = values.cols();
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
    let mut groups: Vec<(Vec<GroupKeyPart>, Vec<usize>)> = group_map.into_iter().collect();
    groups.sort_by(|left, right| left.0.cmp(&right.0));

    let all_indices: Vec<usize> = (data_start..row_fields.rows())
        .filter(|row| filter.get(*row).copied().unwrap_or(false))
        .collect();

    let mut aggregated_rows: Vec<Vec<Value>> = Vec::new();
    for (key, rows) in &groups {
        let mut output_row = Vec::with_capacity(row_cols + value_cols);
        for col in 0..row_cols {
            let Some(representative) = row_fields.get(rows[0], col) else {
                return Err(ExcelError::Value.into());
            };
            output_row.push(representative.clone());
        }
        let mut all_values_for_group: Vec<Value> = Vec::new();
        for value_col in 0..value_cols {
            let mut selected = Vec::with_capacity(rows.len());
            for row in rows {
                let Some(value) = values.get(*row, value_col) else {
                    return Err(ExcelError::Value.into());
                };
                selected.push(value.clone());
            }
            all_values_for_group.extend(selected.clone());
            let denominator = if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
                let mut total = 0.0;
                for row in &all_indices {
                    if let Some(Value::Number(number)) = values.get(*row, value_col) {
                        total += *number;
                    }
                }
                Some(total)
            } else {
                None
            };
            let result = aggregate_values(ctx, &aggregator, &selected, None, denominator)?;
            output_row.push(result);
        }
        let _ = key;
        aggregated_rows.push(output_row);
    }

    if let Some((column, _descending)) = sort_order {
        let total_columns = row_cols + value_cols;
        if column >= total_columns {
            return Err(ExcelError::Value.into());
        }
        sort_rows_by_column(&mut aggregated_rows, Some((column, _descending)));
    }

    let mut total_row = Vec::with_capacity(row_cols + value_cols);
    for col in 0..row_cols {
        total_row.push(if col == 0 {
            Value::Text("Total".to_owned())
        } else {
            Value::Empty
        });
    }
    for value_col in 0..value_cols {
        let mut selected = Vec::with_capacity(all_indices.len());
        for row in &all_indices {
            if let Some(value) = values.get(*row, value_col) {
                selected.push(value.clone());
            }
        }
        let denominator = if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
            let mut total = 0.0;
            for value in &selected {
                if let Value::Number(number) = value {
                    total += *number;
                }
            }
            Some(total)
        } else {
            None
        };
        total_row.push(aggregate_values(
            ctx,
            &aggregator,
            &selected,
            None,
            denominator,
        )?);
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
        header.extend(header_row_values(
            ctx, &values, has_header, "Value", value_cols,
        ));
    }

    let mut output_rows: Vec<Vec<Value>> = Vec::new();
    if show_header {
        output_rows.push(header);
    }
    match total_depth {
        0 => {
            output_rows.extend(aggregated_rows);
        }
        1.. => {
            output_rows.extend(aggregated_rows);
            output_rows.push(total_row);
        }
        _ => {
            output_rows.push(total_row);
            output_rows.extend(aggregated_rows);
        }
    }
    let out_rows = output_rows.len();
    let out_cols = row_cols + value_cols;
    let mut values_flat = Vec::with_capacity(out_rows.saturating_mul(out_cols));
    for row in output_rows {
        if row.len() != out_cols {
            return Err(ExcelError::Value.into());
        }
        values_flat.extend(row);
    }
    output_array(ctx, out_rows, out_cols, values_flat)
}

// ---------------------------------------------------------------------------
// PIVOTBY
// ---------------------------------------------------------------------------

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
    let number = crate::coerce::coerce_to_number(&raw, &locale)?;
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if !(0..=4).contains(&code) {
        return Err(ExcelError::Value.into());
    }
    Ok(code)
}

fn group_sort_column(
    sort_order: Option<(usize, bool)>,
    field_cols: usize,
) -> Option<(usize, bool)> {
    sort_order.and_then(|(column, descending)| {
        if column < field_cols {
            Some((column, descending))
        } else {
            None
        }
    })
}

#[allow(clippy::needless_range_loop)]
fn fn_pivotby(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let row_fields = array_arg_value(ctx, args, 0)?;
    let col_fields = optional_array_arg(ctx, args, 1)?;
    let values = array_arg_value(ctx, args, 2)?;
    let aggregator = aggregator_arg(ctx, args, 3)?;
    if row_fields.rows() != values.rows() {
        return Err(ExcelError::Value.into());
    }
    if let Some(cols) = &col_fields
        && cols.rows() != values.rows()
    {
        return Err(ExcelError::Value.into());
    }
    let field_mode = header_mode(ctx, args, 4)?;
    let (has_header, mut show_header) = header_flags(field_mode, &row_fields, &values);
    if field_mode == HeaderMode::Auto && col_fields.as_ref().is_some_and(|c| c.cols() > 1) {
        show_header = detect_headers(&values);
    } else if matches!(field_mode, HeaderMode::Generate | HeaderMode::InputShow) {
        show_header = true;
    }
    let data_start = usize::from(has_header);
    if values.rows() <= data_start {
        return Ok(Value::Error(ExcelError::Calc));
    }
    let row_total_depth = parse_total_depth(ctx, args, 5)?;
    let row_sort_order = parse_sort_order(ctx, args, 6)?;
    let col_total_depth = parse_total_depth(ctx, args, 7)?;
    let col_sort_order = parse_sort_order(ctx, args, 8)?;
    let filter = filter_rows(ctx, args, 9, values.rows(), data_start)?;
    let relative_to = parse_relative_to(ctx, args, 10)?;

    let row_cols = row_fields.cols();
    let value_cols = values.cols();
    let col_cols = col_fields.as_ref().map(Array::cols).unwrap_or(0);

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
    let mut row_groups: Vec<(Vec<GroupKeyPart>, Vec<usize>)> = row_group_map.into_iter().collect();
    let mut col_groups: Vec<(Vec<GroupKeyPart>, Vec<usize>)> = col_group_map.into_iter().collect();
    row_groups.sort_by(|left, right| left.0.cmp(&right.0));
    col_groups.sort_by(|left, right| left.0.cmp(&right.0));

    let row_sort = group_sort_column(row_sort_order, row_cols);
    let col_sort = group_sort_column(col_sort_order, col_cols);

    // Sort group keys by field column when requested; otherwise key order.
    if let Some((column, descending)) = row_sort {
        row_groups.sort_by(|left, right| {
            let ordering = left.0.get(column).cmp(&right.0.get(column));
            if descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    if let Some((column, descending)) = col_sort {
        col_groups.sort_by(|left, right| {
            let ordering = left.0.get(column).cmp(&right.0.get(column));
            if descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }

    // Helper closures via local fns not possible borrowing ctx; compute sums in loops.
    let sum_for = |rows: &[usize], value_col: usize| -> Result<f64, ExcelError> {
        let mut total = 0.0;
        for row in rows {
            match values.get(*row, value_col) {
                Some(Value::Number(number)) => total += *number,
                Some(Value::Error(error)) => return Err(*error),
                _ => {}
            }
        }
        if total.is_finite() {
            Ok(total)
        } else {
            Err(ExcelError::Num)
        }
    };

    let mut grand_totals = Vec::with_capacity(value_cols);
    for value_col in 0..value_cols {
        grand_totals.push(sum_for(&data_rows, value_col)?);
    }

    let mut matrix: Vec<Vec<Value>> = Vec::with_capacity(row_groups.len());
    for (row_key, row_indices) in &row_groups {
        let mut output_row = Vec::with_capacity(row_cols + col_groups.len() * value_cols);
        for col in 0..row_cols {
            let Some(representative) = row_fields.get(row_indices[0], col) else {
                return Err(ExcelError::Value.into());
            };
            output_row.push(representative.clone());
        }
        let _ = row_key;
        for (col_key, col_indices) in &col_groups {
            let _ = col_key;
            let mut cell_indices: Vec<usize> = Vec::new();
            for row in row_indices {
                if col_indices.contains(row) {
                    cell_indices.push(*row);
                }
            }
            let mut row_total_values = Vec::with_capacity(value_cols);
            for value_col in 0..value_cols {
                let mut selected = Vec::with_capacity(cell_indices.len());
                for row in &cell_indices {
                    if let Some(value) = values.get(*row, value_col) {
                        selected.push(value.clone());
                    }
                }
                let denominator =
                    if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
                        match relative_to {
                            0 | 3 => Some(sum_for(col_indices, value_col)?),
                            1 | 4 => Some(sum_for(row_indices, value_col)?),
                            _ => Some(grand_totals[value_col]),
                        }
                    } else {
                        None
                    };
                let result =
                    aggregate_values(ctx, &aggregator, &selected, Some(&selected), denominator)?;
                row_total_values.push(result.clone());
                output_row.push(result);
            }
        }
        matrix.push(output_row);
    }

    // Row totals (grand total rows) and column totals (grand total columns).
    let mut total_row: Vec<Value> = Vec::with_capacity(row_cols + col_groups.len() * value_cols);
    for col in 0..row_cols {
        total_row.push(if col == 0 {
            Value::Text("Total".to_owned())
        } else {
            Value::Empty
        });
    }
    for (col_key, col_indices) in &col_groups {
        let _ = col_key;
        for value_col in 0..value_cols {
            let mut selected = Vec::with_capacity(col_indices.len());
            for row in col_indices {
                if let Some(value) = values.get(*row, value_col) {
                    selected.push(value.clone());
                }
            }
            let denominator = if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
                Some(grand_totals[value_col])
            } else {
                None
            };
            total_row.push(aggregate_values(
                ctx,
                &aggregator,
                &selected,
                Some(&selected),
                denominator,
            )?);
        }
    }

    if row_total_depth != 0 {
        if row_total_depth > 0 {
            matrix.push(total_row);
        } else {
            matrix.insert(0, total_row);
        }
    }

    if col_total_depth != 0 {
        let row_offset = if row_total_depth < 0 { 1 } else { 0 };
        for (group_index, (row_key, row_indices)) in row_groups.iter().enumerate() {
            let row_index = group_index + row_offset;
            let _ = row_key;
            let mut total_cells = Vec::with_capacity(value_cols);
            for value_col in 0..value_cols {
                let mut selected = Vec::with_capacity(row_indices.len());
                for row in row_indices {
                    if let Some(value) = values.get(*row, value_col) {
                        selected.push(value.clone());
                    }
                }
                let denominator =
                    if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
                        Some(grand_totals[value_col])
                    } else {
                        None
                    };
                total_cells.push(aggregate_values(
                    ctx,
                    &aggregator,
                    &selected,
                    Some(&selected),
                    denominator,
                )?);
            }
            if let Some(target) = matrix.get_mut(row_index) {
                if col_total_depth > 0 {
                    target.extend(total_cells);
                } else {
                    let insert_at = row_cols;
                    for (offset, cell) in total_cells.into_iter().enumerate() {
                        target.insert(insert_at + offset, cell);
                    }
                }
            }
        }
        if row_total_depth != 0
            && let Some(total_row_target) = match row_total_depth > 0 {
                true => matrix.last_mut(),
                false => matrix.first_mut(),
            }
        {
            if col_total_depth > 0 {
                let mut grand_cells = Vec::with_capacity(value_cols);
                for value_col in 0..value_cols {
                    let mut selected = Vec::with_capacity(data_rows.len());
                    for row in &data_rows {
                        if let Some(value) = values.get(*row, value_col) {
                            selected.push(value.clone());
                        }
                    }
                    let denominator =
                        if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
                            Some(grand_totals[value_col])
                        } else {
                            None
                        };
                    grand_cells.push(aggregate_values(
                        ctx,
                        &aggregator,
                        &selected,
                        Some(&selected),
                        denominator,
                    )?);
                }
                total_row_target.extend(grand_cells);
            } else {
                let insert_at = row_cols;
                let mut grand_cells = Vec::with_capacity(value_cols);
                for value_col in 0..value_cols {
                    let mut selected = Vec::with_capacity(data_rows.len());
                    for row in &data_rows {
                        if let Some(value) = values.get(*row, value_col) {
                            selected.push(value.clone());
                        }
                    }
                    let denominator =
                        if matches!(aggregator, Aggregator::Builtin(BuiltinAgg::PercentOf)) {
                            Some(grand_totals[value_col])
                        } else {
                            None
                        };
                    grand_cells.push(aggregate_values(
                        ctx,
                        &aggregator,
                        &selected,
                        Some(&selected),
                        denominator,
                    )?);
                }
                for (offset, cell) in grand_cells.into_iter().enumerate() {
                    total_row_target.insert(insert_at + offset, cell);
                }
            }
        }
    }

    let mut output_rows: Vec<Vec<Value>> = Vec::new();
    if show_header {
        let mut header = Vec::new();
        header.extend(header_row_values(
            ctx,
            &row_fields,
            has_header,
            "Row Field",
            row_cols,
        ));
        let value_labels = header_row_values(ctx, &values, has_header, "Value", value_cols);
        for (col_key, col_rows) in &col_groups {
            let _ = col_key;
            let key_label = if col_cols == 0 {
                String::new()
            } else if let Some(cols) = &col_fields {
                let first_row = col_rows.first().copied().unwrap_or(0);
                let mut parts = Vec::with_capacity(col_cols);
                for col in 0..col_cols {
                    if let Some(value) = cols.get(first_row, col) {
                        parts.push(cell_text(ctx, value));
                    }
                }
                parts.join(" | ")
            } else {
                String::new()
            };
            for value_col in 0..value_cols {
                let value_label = cell_text(ctx, &value_labels[value_col]);
                let label = if col_cols == 0 {
                    value_label
                } else if value_cols == 1 {
                    key_label.clone()
                } else {
                    format!("{key_label} - {value_label}")
                };
                header.push(Value::Text(label));
            }
        }
        if col_total_depth != 0 {
            let total_labels: Vec<Value> = (0..value_cols)
                .map(|_| Value::Text("Total".to_owned()))
                .collect();
            if col_total_depth > 0 {
                header.extend(total_labels);
            } else {
                let insert_at = row_cols;
                for (offset, cell) in total_labels.into_iter().enumerate() {
                    header.insert(insert_at + offset, cell);
                }
            }
        }
        output_rows.push(header);
    }
    output_rows.extend(matrix);

    let out_rows = output_rows.len();
    let out_cols = output_rows.first().map(Vec::len).unwrap_or(0);
    let mut flat = Vec::with_capacity(out_rows.saturating_mul(out_cols));
    for row in output_rows {
        if row.len() != out_cols {
            return Err(ExcelError::Value.into());
        }
        flat.extend(row);
    }
    output_array(ctx, out_rows, out_cols, flat)
}
