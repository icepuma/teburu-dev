//! Modern dynamic-array grouping/pivot/range-trimming functions:
//! `GROUPBY`, `PIVOTBY`, and `TRIMRANGE`.
//!
//! These Microsoft 365 preview functions are implemented with deterministic,
//! documented semantics over bounded runtime arrays/references:
//!
//! * `TRIMRANGE(range, [trim_rows], [trim_cols])` scans from the edges for
//!   non-blank cells (`Value::Empty`/`Missing` are blank; empty text `""` is a
//!   value) and returns a trimmed [`Reference`] for reference input or a
//!   bounded array/scalar for value input. With at least one trim mode enabled,
//!   all-blank input yields `#CALC!`. With both modes off the range is unchanged.
//!   `trim_rows`/`trim_cols` accept `0..=3` (bit 1 leading, bit 2 trailing).
//! * `GROUPBY(row_fields, values, function, [field_headers], [total_depth],
//!   [sort_order], [filter_array], [field_relationship])` groups rows by
//!   case-insensitive field keys and aggregates each `values` column with an
//!   eta-reduced built-in name (bare `SUM`/`AVERAGE`/`COUNT`/`COUNTA`/`MAX`/
//!   `MIN`/`MEDIAN`/`PRODUCT`/`PERCENTOF`, sample or population variance and
//!   standard deviation, or text spelling) or a `LAMBDA`.
//!   `field_headers` 0/1/2/3, `filter_array` length checks, field sort vectors,
//!   measure sorting, hierarchical subtotals and grand totals are supported.
//! * `PIVOTBY(row_fields, col_fields, values, function, [field_headers],
//!   [row_total_depth], [row_sort_order], [col_total_depth], [col_sort_order],
//!   [filter_array], [relative_to])` builds a deterministic row-group by
//!   column-group aggregation matrix. Missing `col_fields` creates a single
//!   column group; `relative_to` 0..=4 selects the `PERCENTOF` denominator
//!   basis for percentages and two-argument lambdas (column, row or grand total).
//!   Parent modes restrict the denominator to siblings in the same hierarchy.
//!   The parent is available even when subtotal rows are hidden.
//!
//! Both functions accept HSTACK and VSTACK of built-ins and lambdas.
//! Ambiguous preview semantics (subtotal captions, multi-row column header
//! layouts, vector captions, header auto-detection corners) are
//! documented as `conformance_pending` in `PARITY-NOTES.md` (`NEW-002`,
//! `NEW-003`). Inputs are bounded by runtime array limits and fuel; output
//! arrays honor `FunctionContext::max_array_cells` with typed limit errors.

mod groupby;
mod keys;
mod layout;
mod pivot;

use groupby::fn_groupby;
use keys::{
    aggregation, array_arg_value, detect_headers, group_key_part, header_flags, header_mode,
    optional_array_arg, row_group_key,
};
use layout::{
    axis_groups, check_output_size, filter_rows, header_row_values, parse_sort_order,
    parse_total_depth, row_label, siblings, sort_key,
};
use pivot::fn_pivotby;

use std::cmp::Ordering;
use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, CellRef, RangeRef};
use teburu_core::value::ExcelError;

use teburu_calc::coerce::{coerce_to_bool, coerce_to_text};
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::ir::{BoundExprKind, CallTarget};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Reference, Value};

use super::{meta, register_native};
use teburu_calc::helpers::{arg_number, arg_raw, is_missing_slot, trunc_i64, value_into_array};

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
            if trim_rows == 0 && trim_cols == 0 {
                ctx.record_dynamic_reference("TRIMRANGE", &reference);
                return Ok(Value::Reference(reference));
            }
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
        Value::Array(array) => trim_array_value(ctx, array, trim_rows, trim_cols),
        Value::Empty | Value::Missing => Ok(Value::Error(ExcelError::Calc)),
        Value::Lambda(_) => Ok(Value::Error(ExcelError::Value)),
        other => Ok(other),
    }
}

fn trim_array_value(
    ctx: &mut dyn FunctionContext,
    array: Array,
    trim_rows: i64,
    trim_cols: i64,
) -> FunctionResult<Value> {
    if trim_rows == 0 && trim_cols == 0 {
        return Ok(Value::Array(array));
    }
    ctx.consume_fuel(array.values().len() as u64)?;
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
    if out_rows == rows && out_cols == cols {
        return Ok(Value::Array(array));
    }
    let mut values = Vec::with_capacity(out_rows * out_cols);
    for row in first_row..=last_row {
        let start = row * cols + first_col;
        values.extend_from_slice(&array.values()[start..start + out_cols]);
    }
    let result = ctx.make_array(out_rows, out_cols, values)?;
    Ok(Value::Array(result))
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderMode {
    Auto,
    No,
    InputHide,
    InputShow,
    Generate,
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
    VarS,
    VarP,
    StdevS,
    StdevP,
}

enum Aggregator {
    Builtin(BuiltinAgg),
    Lambda(Value),
}

#[derive(Default)]
struct GroupValues {
    numbers: Vec<f64>,
    nonempty: usize,
    error: Option<ExcelError>,
}

struct Aggregation<'a> {
    values: &'a Array,
    functions: Vec<Aggregator>,
    vertical: bool,
}

struct Basis<'a> {
    rows: &'a [usize],
    sums: Vec<Result<f64, ExcelError>>,
}

#[derive(Default)]
struct SortOrder {
    fields: Vec<(usize, bool)>,
    measure: Option<(usize, bool)>,
}

struct AxisGroup {
    // Leaf groups may only exchange positions inside one parent.
    parent: usize,
    subtotal: bool,
    rows: Vec<usize>,
    // Number of fields retained in the label. A shorter label marks a subtotal.
    level: usize,
}

// A parent column total spans sibling rows at a fixed column. A parent
// row total spans sibling columns at a fixed row. Include the level in the
// key so that a subtotal never counts the same input again as a leaf.
type ParentKey = (usize, usize, usize);
