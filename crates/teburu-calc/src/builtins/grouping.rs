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

use std::cmp::Ordering;
use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, CellRef, RangeRef};
use teburu_core::value::ExcelError;

use crate::coerce::{coerce_to_bool, coerce_to_text};
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::ir::{BoundExprKind, CallTarget};
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Reference, Value};

use super::{meta, register_native};
use crate::helpers::{arg_number, arg_raw, is_missing_slot, trunc_i64, value_into_array};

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
    value_into_array(ctx, raw)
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
        other => Ok(Some(value_into_array(ctx, other)?)),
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
    VarS,
    VarP,
    StdevS,
    StdevP,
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
            "VAR" | "VAR.S" | "_XLFN.VAR.S" => Self::VarS,
            "VARP" | "VAR.P" | "_XLFN.VAR.P" => Self::VarP,
            "STDEV" | "STDEV.S" | "_XLFN.STDEV.S" => Self::StdevS,
            "STDEVP" | "STDEV.P" | "_XLFN.STDEV.P" => Self::StdevP,
            "PERCENTOF" | "_XLFN.PERCENTOF" => Self::PercentOf,
            _ => return None,
        })
    }
}

enum Aggregator {
    Builtin(BuiltinAgg),
    Lambda(Value),
}

// A bare SUM in a function vector is a function, not a defined name.
// Resolve each stack operand here before ordinary array evaluation loses it.
fn aggregation<'a>(
    ctx: &mut dyn FunctionContext,
    arg: &CallArg<'_>,
    values: &'a Array,
) -> FunctionResult<Aggregation<'a>> {
    let (items, vertical) = if let CallArg::Lazy(expr) = arg
        && let BoundExprKind::Call {
            target: CallTarget::Function(symbol),
            args,
            ..
        } = &expr.kind
        && let name = crate::functions::canonical_function_name(&symbol.canonical_name)
        && matches!(name.as_str(), "HSTACK" | "VSTACK")
    {
        check_output_size(ctx, 1, args.len())?;
        let functions = args
            .iter()
            .map(|expr| function_value(ctx, &CallArg::Lazy(expr)))
            .collect::<FunctionResult<Vec<_>>>()?;
        (functions, name == "VSTACK")
    } else {
        match function_value(ctx, arg)? {
            Value::Array(a) if a.cols() == 1 || a.rows() == 1 => {
                let vertical = a.rows() > 1;
                (a.into_values(), vertical)
            }
            Value::Array(_) => return Err(ExcelError::Value.into()),
            other => (vec![other], false),
        }
    };
    if items.is_empty() {
        return Err(ExcelError::Value.into());
    }
    let functions = items
        .into_iter()
        .map(aggregator)
        .collect::<FunctionResult<_>>()?;
    Ok(Aggregation {
        values,
        functions,
        vertical,
    })
}

fn function_value(ctx: &mut dyn FunctionContext, arg: &CallArg<'_>) -> FunctionResult<Value> {
    if let CallArg::Lazy(expr) = arg
        && let BoundExprKind::Name(name) = &expr.kind
    {
        let canonical = crate::functions::canonical_function_name(&name.raw);
        if BuiltinAgg::from_name(&canonical).is_some() {
            return Ok(Value::Text(canonical));
        }
    }
    Ok(ctx.evaluate_value(arg)?)
}

fn aggregator(value: Value) -> FunctionResult<Aggregator> {
    match value {
        Value::Lambda(_) => Ok(Aggregator::Lambda(value)),
        Value::Text(text) => BuiltinAgg::from_name(&text)
            .map(Aggregator::Builtin)
            .ok_or_else(|| ExcelError::Value.into()),
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Value.into()),
    }
}

#[derive(Default)]
struct GroupValues {
    numbers: Vec<f64>,
    nonempty: usize,
    error: Option<ExcelError>,
}

impl GroupValues {
    fn collect(values: &Array, rows: &[usize], col: usize) -> Result<Self, ExcelError> {
        let mut group = Self::default();
        for &row in rows {
            match values.get(row, col).ok_or(ExcelError::Value)? {
                Value::Empty | Value::Missing => continue,
                Value::Number(n) if n.is_finite() => group.numbers.push(*n),
                Value::Number(_) => {
                    group.error.get_or_insert(ExcelError::Num);
                }
                Value::Error(e) => {
                    group.error.get_or_insert(*e);
                }
                _ => {}
            }
            group.nonempty += 1;
        }
        Ok(group)
    }
}

fn builtin_aggregate(
    op: BuiltinAgg,
    values: &GroupValues,
    denominator: Option<f64>,
) -> Result<Value, ExcelError> {
    let numbers = &values.numbers;
    if let Some(error) = values.error
        && !matches!(op, BuiltinAgg::Count | BuiltinAgg::CountA)
    {
        return Err(error);
    }
    let value = match op {
        BuiltinAgg::Sum => numbers.iter().sum::<f64>(),
        BuiltinAgg::Average => {
            if numbers.is_empty() {
                return Ok(Value::Error(ExcelError::Div0));
            }
            numbers.iter().sum::<f64>() / numbers.len() as f64
        }
        BuiltinAgg::Count => numbers.len() as f64,
        BuiltinAgg::CountA => values.nonempty as f64,
        BuiltinAgg::VarS | BuiltinAgg::VarP | BuiltinAgg::StdevS | BuiltinAgg::StdevP => {
            let sample = matches!(op, BuiltinAgg::VarS | BuiltinAgg::StdevS);
            let variance = super::variance(numbers, sample).ok_or(ExcelError::Div0)?;
            if matches!(op, BuiltinAgg::StdevS | BuiltinAgg::StdevP) {
                variance.sqrt()
            } else {
                variance
            }
        }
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
            if sorted.len().is_multiple_of(2) {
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

struct Aggregation<'a> {
    values: &'a Array,
    functions: Vec<Aggregator>,
    vertical: bool,
}

struct Basis<'a> {
    rows: &'a [usize],
    sums: Vec<Result<f64, ExcelError>>,
}

impl Aggregation<'_> {
    fn height(&self) -> usize {
        if self.vertical {
            self.functions.len()
        } else {
            1
        }
    }

    fn width(&self) -> usize {
        self.values.cols().saturating_mul(self.layer(0).len())
    }

    fn layer(&self, index: usize) -> &[Aggregator] {
        if self.vertical {
            &self.functions[index..=index]
        } else {
            &self.functions
        }
    }

    fn labels(&self, ctx: &dyn FunctionContext, has_header: bool) -> Vec<Value> {
        let fields = header_row_values(ctx, self.values, has_header, "Value", self.values.cols());
        if self.layer(0).len() == 1 {
            return fields;
        }
        let mut labels = Vec::with_capacity(self.width());
        for field in fields {
            let prefix = cell_text(ctx, &field);
            for (i, op) in self.functions.iter().enumerate() {
                let name = match op {
                    Aggregator::Builtin(BuiltinAgg::VarS) => "VAR.S".into(),
                    Aggregator::Builtin(BuiltinAgg::VarP) => "VAR.P".into(),
                    Aggregator::Builtin(BuiltinAgg::StdevS) => "STDEV.S".into(),
                    Aggregator::Builtin(BuiltinAgg::StdevP) => "STDEV.P".into(),
                    Aggregator::Builtin(op) => format!("{op:?}").to_ascii_uppercase(),
                    Aggregator::Lambda(_) => format!("Lambda {}", i + 1),
                };
                labels.push(Value::Text(format!("{prefix} - {name}")));
            }
        }
        labels
    }

    // A percentage needs each sum once. A two-argument lambda needs the original rows.
    fn basis<'a>(&self, rows: &'a [usize]) -> Basis<'a> {
        let sums = if self
            .functions
            .iter()
            .any(|op| matches!(op, Aggregator::Builtin(BuiltinAgg::PercentOf)))
        {
            (0..self.values.cols())
                .map(|col| {
                    let mut sum = 0.0_f64;
                    for &row in rows {
                        match self.values.get(row, col) {
                            Some(Value::Number(n)) => sum += n,
                            Some(Value::Error(e)) => return Err(*e),
                            _ => {}
                        }
                    }
                    sum.is_finite().then_some(sum).ok_or(ExcelError::Num)
                })
                .collect()
        } else {
            Vec::new()
        };
        Basis { rows, sums }
    }

    fn append(
        &self,
        ctx: &mut dyn FunctionContext,
        output: &mut Vec<Value>,
        rows: &[usize],
        basis: &Basis<'_>,
        layer: usize,
    ) -> FunctionResult<()> {
        for col in 0..self.values.cols() {
            let select = |indices: &[usize]| {
                indices
                    .iter()
                    .map(|&row| self.values.get(row, col).cloned().ok_or(ExcelError::Value))
                    .collect::<Result<Vec<_>, _>>()
            };
            let functions = self.layer(layer);
            ctx.consume_fuel((rows.len().max(1) as u64).saturating_mul(functions.len() as u64))?;
            let mut selected = None;
            for function in functions {
                let result = match function {
                    Aggregator::Builtin(op) => {
                        let cells = match &selected {
                            Some(cells) => cells,
                            None => selected.insert(GroupValues::collect(self.values, rows, col)?),
                        };
                        let sum = if *op == BuiltinAgg::PercentOf {
                            basis.sums.get(col).copied().transpose()
                        } else {
                            Ok(None)
                        };
                        sum.and_then(|sum| builtin_aggregate(*op, cells, sum))
                            .unwrap_or_else(Value::Error)
                    }
                    Aggregator::Lambda(lambda) => {
                        let needs_basis = matches!(lambda, Value::Lambda(f) if f.arity() >= 2);
                        if needs_basis {
                            ctx.consume_fuel(basis.rows.len() as u64)?;
                        }
                        let column = |indices: &[usize]| -> FunctionResult<Value> {
                            let mut cells = select(indices)?;
                            if cells.is_empty() {
                                cells.push(Value::Empty);
                            }
                            Ok(Value::Array(ctx.make_array(cells.len(), 1, cells)?))
                        };
                        let mut args = vec![column(rows)?];
                        if needs_basis {
                            args.push(column(basis.rows)?);
                        }
                        match ctx.call_lambda(lambda, args)? {
                            Value::Array(_) => Value::Error(ExcelError::Value),
                            other => other,
                        }
                    }
                };
                output.push(result);
            }
        }
        Ok(())
    }
}

fn row_label(fields: &Array, row: Option<usize>) -> FunctionResult<Vec<Value>> {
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

fn check_output_size(ctx: &dyn FunctionContext, rows: usize, cols: usize) -> FunctionResult<()> {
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

#[derive(Default)]
struct SortOrder {
    fields: Vec<(usize, bool)>,
    measure: Option<(usize, bool)>,
}

fn parse_sort_order(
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
        let n = crate::coerce::coerce_to_number(key, ctx.locale())?;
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

fn parse_total_depth(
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
    let code = crate::coerce::coerce_to_number(&raw, ctx.locale())?;
    trunc_i64(code)
        .filter(|n| (-max..=max).contains(n))
        .ok_or_else(|| ExcelError::Value.into())
}

struct AxisGroup {
    // Leaf groups may only exchange positions inside one parent.
    parent: usize,
    subtotal: bool,
    rows: Vec<usize>,
    // Number of fields retained in the label. A shorter label marks a subtotal.
    level: usize,
}

impl AxisGroup {
    fn label(&self, fields: &Array) -> FunctionResult<Vec<Value>> {
        let mut label = row_label(fields, Some(self.rows[0]))?;
        if self.level < fields.cols() {
            label[self.level] = Value::Text("Total".into());
            label[self.level + 1..].fill(Value::Empty);
        }
        Ok(label)
    }
}

fn axis_groups(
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

fn siblings(a: &AxisGroup, b: &AxisGroup) -> bool {
    !a.subtotal && !b.subtotal && a.parent == b.parent
}

fn sort_key(value: &Value) -> GroupKeyPart {
    group_key_part(value).unwrap_or(GroupKeyPart::Blank)
}

impl Aggregation<'_> {
    // PIVOTBY sorts an axis by the requested measure across the opposite axis,
    // even if the corresponding total is hidden.
    fn sort_axis(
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

fn fn_groupby(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let row_fields = array_arg_value(ctx, args, 0)?;
    let values = array_arg_value(ctx, args, 1)?;
    let agg = aggregation(ctx, args.get(2).ok_or(ExcelError::Value)?, &values)?;
    if row_fields.rows() != values.rows() {
        return Err(ExcelError::Value.into());
    }
    let field_mode = header_mode(ctx, args, 3)?;
    let (has_header, show_header) = header_flags(field_mode, &row_fields, &values);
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
        let number = crate::coerce::coerce_to_number(&raw, &locale)?;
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

// A parent column total spans sibling rows at a fixed column. A parent
// row total spans sibling columns at a fixed row. Include the level in the
// key so that a subtotal never counts the same input again as a leaf.
type ParentKey = (usize, usize, usize);

fn parent_key(mode: i64, r: usize, c: usize, row: &AxisGroup, column: &AxisGroup) -> ParentKey {
    if mode == 3 {
        (row.level, row.parent, c)
    } else {
        (column.level, column.parent, r)
    }
}

fn fn_pivotby(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
        if memberships > ctx.max_array_cells() {
            return Err(EvalError::ArrayLimitExceeded {
                cells: memberships,
                limit: ctx.max_array_cells(),
            }
            .into());
        }
        ctx.consume_fuel(memberships)?;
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
        for layer in 0..agg.height() {
            flat.extend(match group {
                Some(group) => group.label(&row_fields)?,
                None => row_label(&row_fields, None)?,
            });
            if col_total_depth < 0 {
                agg.append(ctx, &mut flat, rows, &grand, layer)?;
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
                for column in &columns {
                    agg.append(ctx, &mut flat, column.rows, &grand, layer)?;
                }
            }
            if col_total_depth > 0 {
                agg.append(ctx, &mut flat, rows, &grand, layer)?;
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
