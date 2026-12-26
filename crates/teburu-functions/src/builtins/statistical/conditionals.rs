//! Conditional statistical aggregates (`COUNTIF`, `COUNTIFS`, `AVERAGEIF`,
//! `AVERAGEIFS`, `MAXIFS`, `MINIFS`) with criteria indexing and streaming scans.

use std::collections::HashMap;

use teburu_calc::criteria::Criteria;
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::helpers::{arg_raw, is_missing_slot, value_to_array};
use teburu_calc::registry::{CallArg, CriteriaAggregateOp, FunctionContext};
use teburu_calc::value::{Area, Array, Value};
use teburu_core::value::ExcelError;

use super::{criteria_arg, finite_or_num};
use crate::builtins::extent::{
    aligned_arrays, aligned_reference_areas, clip, extent, reference_offset_addr,
};

fn countif_single(
    ctx: &mut dyn FunctionContext,
    raw: &Value,
    criteria: &Criteria,
    locale: &teburu_calc::coerce::Locale,
) -> FunctionResult<Value> {
    let mut count = 0u64;
    match raw {
        Value::Error(error) => return Err((*error).into()),
        Value::Reference(reference) => {
            if let Some(area) = reference.single_area() {
                let clipped = clip(area, extent(ctx, area));
                let omitted = area.cell_count() - clipped.cell_count();
                if let Some(value) = ctx.eval_criteria_aggregate(
                    CriteriaAggregateOp::Count,
                    None,
                    &[(&clipped, criteria)],
                    omitted,
                )? {
                    return Ok(value);
                }
                let rows = area.bounds.row_count() as usize;
                let cols = area.bounds.col_count() as usize;
                let cells = (rows as u64).saturating_mul(cols as u64);
                if cells <= ctx.max_array_cells() && cells <= 100_000 {
                    let top = area.bounds.top_left();
                    let sheet_id = area.sheet_id.clone();
                    for row in 0..rows {
                        for col in 0..cols {
                            ctx.consume_fuel(1)?;
                            let addr = reference_offset_addr(top, row, col)?;
                            let cell = ctx.cell_value(&sheet_id, addr)?;
                            if criteria.matches(&cell, locale) {
                                count = count.saturating_add(1);
                            }
                        }
                    }
                    return finite_or_num(count as f64);
                }
            }
            let matches_blank = criteria.matches(&Value::Empty, locale);
            let mut total_cells = 0u64;
            for area in reference.areas() {
                total_cells = total_cells.saturating_add(area.cell_count());
            }
            let targets = ctx.populated_cells_in_reference(reference);
            let populated = u64::try_from(targets.len()).unwrap_or(u64::MAX);
            if matches_blank {
                count = count.saturating_add(total_cells.saturating_sub(populated));
            }
            for (sheet_id, addr) in targets {
                ctx.consume_fuel(1)?;
                let cell = ctx.cell_value(&sheet_id, addr)?;
                if criteria.matches(&cell, locale) {
                    count = count.saturating_add(1);
                }
            }
        }
        Value::Array(array) => {
            for cell in array.values() {
                ctx.consume_fuel(1)?;
                if criteria.matches(cell, locale) {
                    count = count.saturating_add(1);
                }
            }
        }
        Value::Lambda(_) => return Err(ExcelError::Value.into()),
        scalar => {
            if criteria.matches(scalar, locale) {
                count = 1;
            }
        }
    }
    finite_or_num(count as f64)
}

#[derive(PartialEq, Eq, Hash)]
enum CountKey {
    Number(u64),
    Text(String),
    Bool(bool),
    Blank,
}

impl CountKey {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) if n.is_finite() => {
                let bits = if *n == 0.0 { 0 } else { n.to_bits() };
                Some(Self::Number(bits))
            }
            Value::Text(s) if s.is_empty() => Some(Self::Blank),
            Value::Text(s) => Some(Self::Text(s.to_lowercase())),
            Value::Bool(b) => Some(Self::Bool(*b)),
            Value::Empty | Value::Missing => Some(Self::Blank),
            _ => None,
        }
    }
}

fn countif_array(
    ctx: &mut dyn FunctionContext,
    raw: &Value,
    criteria_array: &Array,
    locale: &teburu_calc::coerce::Locale,
) -> FunctionResult<Value> {
    let rows = criteria_array.rows();
    let cols = criteria_array.cols();
    let out_cells = (rows as u64).saturating_mul(cols as u64);
    if out_cells > ctx.max_array_cells() {
        return Err(EvalError::ArrayLimitExceeded {
            cells: out_cells,
            limit: ctx.max_array_cells(),
        }
        .into());
    }
    let Value::Reference(reference) = raw else {
        let mut results = Vec::with_capacity(criteria_array.len());
        for crit_value in criteria_array.values() {
            ctx.consume_fuel(1)?;
            let value = match Criteria::from_value(crit_value, locale) {
                Ok(criteria) => match countif_single(ctx, raw, &criteria, locale) {
                    Ok(v) => v,
                    Err(FunctionError::Excel(e)) => Value::Error(e),
                    Err(other) => return Err(other),
                },
                Err(e) => Value::Error(e),
            };
            results.push(value);
        }
        return Ok(Value::Array(ctx.make_array(rows, cols, results)?));
    };
    let mut total_cells = 0u64;
    for area in reference.areas() {
        total_cells = total_cells.saturating_add(area.cell_count());
    }
    let targets = ctx.populated_cells_in_reference(reference);
    let populated_count = u64::try_from(targets.len()).unwrap_or(u64::MAX);
    let blank_slots = total_cells.saturating_sub(populated_count);
    let mut values = Vec::with_capacity(targets.len());
    let mut freq: HashMap<CountKey, u64> = HashMap::new();
    let mut has_numeric_text = false;
    for (sheet_id, addr) in targets {
        ctx.consume_fuel(1)?;
        let cell = ctx.cell_value(&sheet_id, addr)?;
        if let Value::Text(ref text) = cell
            && teburu_calc::coerce::parse_number_text(text, locale).is_ok()
        {
            has_numeric_text = true;
        }
        if let Some(key) = CountKey::from_value(&cell) {
            *freq.entry(key).or_default() += 1;
        }
        values.push(cell);
    }
    if blank_slots > 0 {
        *freq.entry(CountKey::Blank).or_default() += blank_slots;
    }
    let mut results = Vec::with_capacity(criteria_array.len());
    for crit_value in criteria_array.values() {
        ctx.consume_fuel(1)?;
        let criteria = match Criteria::from_value(crit_value, locale) {
            Ok(criteria) => criteria,
            Err(error) => {
                results.push(Value::Error(error));
                continue;
            }
        };
        let count = if let Some(exact) = criteria.exact_value()
            && !(has_numeric_text && matches!(exact, Value::Number(_)))
            && let Some(key) = CountKey::from_value(&exact)
        {
            freq.get(&key).copied().unwrap_or(0)
        } else {
            let mut count = if blank_slots > 0 && criteria.matches(&Value::Empty, locale) {
                blank_slots
            } else {
                0
            };
            for cell in &values {
                ctx.consume_fuel(1)?;
                if criteria.matches(cell, locale) {
                    count = count.saturating_add(1);
                }
            }
            count
        };
        results.push(match finite_or_num(count as f64) {
            Ok(v) => v,
            Err(FunctionError::Excel(e)) => Value::Error(e),
            Err(other) => return Err(other),
        });
    }
    Ok(Value::Array(ctx.make_array(rows, cols, results)?))
}

pub(super) fn fn_countif(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let crit_raw = arg_raw(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    let crit_multi = match &crit_raw {
        Value::Reference(reference) => {
            reference
                .single_area()
                .is_some_and(|area| !area.is_single_cell())
                || reference.areas().len() > 1
        }
        Value::Array(_) => true,
        _ => false,
    };
    if crit_multi {
        let criteria_array = value_to_array(ctx, &crit_raw)?;
        return countif_array(ctx, &raw, &criteria_array, &locale);
    }
    let criteria_value = match crit_raw {
        Value::Reference(reference) => {
            let array = if reference.single_area().is_some() {
                ctx.reference_to_array(&reference)?
            } else {
                return Err(ExcelError::Value.into());
            };
            array.get(0, 0).cloned().unwrap_or(Value::Empty)
        }
        other => other,
    };
    let criteria = Criteria::from_value(&criteria_value, &locale)?;
    countif_single(ctx, &raw, &criteria, &locale)
}

pub(super) struct CriteriaRanges {
    pub(super) ranges: Vec<Array>,
    pub(super) criteria: Vec<Criteria>,
    /// Positions after the last value. They are blank in every range.
    pub(super) omitted: u64,
}

impl CriteriaRanges {
    /// Returns whether the position satisfies every criterion.
    pub(super) fn matches(
        &self,
        row: usize,
        col: usize,
        locale: &teburu_calc::coerce::Locale,
    ) -> bool {
        self.ranges
            .iter()
            .zip(&self.criteria)
            .all(|(range, criteria)| {
                range
                    .get(row, col)
                    .is_some_and(|cell| criteria.matches(cell, locale))
            })
    }
}

fn range_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Value> {
    match arg_raw(ctx, args, index)? {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) if reference.single_area().is_none() => {
            Err(ExcelError::Value.into())
        }
        value => Ok(value),
    }
}

fn collect_raw_criteria_args(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    target: Option<usize>,
    start: usize,
) -> FunctionResult<(Vec<Value>, Vec<Criteria>)> {
    let mut values = Vec::new();
    if let Some(index) = target {
        values.push(range_arg(ctx, args, index)?);
    }
    let mut criteria = Vec::new();
    let mut index = start;
    while index + 1 < args.len() {
        values.push(range_arg(ctx, args, index)?);
        criteria.push(criteria_arg(ctx, args, index + 1)?);
        index += 2;
    }
    if index != args.len() {
        return Err(ExcelError::Value.into());
    }
    Ok((values, criteria))
}

fn stream_reference_criteria(
    ctx: &mut dyn FunctionContext,
    op: CriteriaAggregateOp,
    target: Option<&Area>,
    areas: &[Area],
    criteria: &[Criteria],
    omitted: u64,
) -> FunctionResult<Option<Value>> {
    let Some(first) = target.or_else(|| areas.first()) else {
        return Ok(None);
    };
    let pair_slices: Vec<_> = areas.iter().zip(criteria).collect();
    if let Some(value) = ctx.eval_criteria_aggregate(op, target, &pair_slices, omitted)? {
        return Ok(Some(value));
    }
    let cells = first.cell_count();
    if cells > ctx.max_array_cells() {
        return Ok(None);
    }
    let range_count = areas.len() + usize::from(target.is_some());
    ctx.consume_fuel(cells.saturating_mul(u64::try_from(range_count).unwrap_or(u64::MAX)))?;
    let rows = first.bounds.row_count() as usize;
    let cols = first.bounds.col_count() as usize;
    let locale = ctx.locale().clone();
    let mut count = 0u64;
    let mut sum = 0.0;
    let mut num_count = 0u64;
    let mut best: Option<f64> = None;
    if op == CriteriaAggregateOp::Count
        && omitted > 0
        && criteria.iter().all(|c| c.matches(&Value::Empty, &locale))
    {
        count = omitted;
    }
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut matched = true;
            let mut reused_target: Option<Value> = None;
            for (area, crit) in areas.iter().zip(criteria) {
                let addr = reference_offset_addr(area.bounds.top_left(), row, col)?;
                let cell = ctx.cell_value(&area.sheet_id, addr)?;
                if !crit.matches(&cell, &locale) {
                    matched = false;
                    break;
                }
                if target == Some(area) {
                    reused_target = Some(cell);
                }
            }
            if !matched {
                continue;
            }
            match op {
                CriteriaAggregateOp::Count => count = count.saturating_add(1),
                CriteriaAggregateOp::Sum
                | CriteriaAggregateOp::Average
                | CriteriaAggregateOp::Min
                | CriteriaAggregateOp::Max => {
                    let Some(t_area) = target else {
                        return Err(ExcelError::Value.into());
                    };
                    let t_cell = if let Some(cell) = reused_target {
                        cell
                    } else {
                        let addr = reference_offset_addr(t_area.bounds.top_left(), row, col)?;
                        ctx.cell_value(&t_area.sheet_id, addr)?
                    };
                    match t_cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => match op {
                            CriteriaAggregateOp::Sum => sum += number,
                            CriteriaAggregateOp::Average => {
                                sum += number;
                                num_count = num_count.saturating_add(1);
                            }
                            CriteriaAggregateOp::Min => {
                                best = Some(best.map_or(number, |cur| cur.min(number)));
                            }
                            CriteriaAggregateOp::Max => {
                                best = Some(best.map_or(number, |cur| cur.max(number)));
                            }
                            CriteriaAggregateOp::Count => {}
                        },
                        _ => {}
                    }
                }
            }
        }
    }
    let result = match op {
        CriteriaAggregateOp::Count => finite_or_num(count as f64)?,
        CriteriaAggregateOp::Sum => finite_or_num(sum)?,
        CriteriaAggregateOp::Average => {
            if num_count == 0 {
                return Err(ExcelError::Div0.into());
            }
            finite_or_num(sum / num_count as f64)?
        }
        CriteriaAggregateOp::Min | CriteriaAggregateOp::Max => finite_or_num(best.unwrap_or(0.0))?,
    };
    Ok(Some(result))
}

pub(super) fn fn_countifs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    if args.len() < 2 || !args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let (values, criteria) = collect_raw_criteria_args(ctx, args, None, 0)?;
    if let Some((areas, omitted)) = aligned_reference_areas(ctx, &values)?
        && let Some(result) = stream_reference_criteria(
            ctx,
            CriteriaAggregateOp::Count,
            None,
            &areas,
            &criteria,
            omitted,
        )?
    {
        return Ok(result);
    }
    let (ranges, omitted) = aligned_arrays(ctx, values)?;
    let pairs = CriteriaRanges {
        ranges,
        criteria,
        omitted,
    };
    let Some(first) = pairs.ranges.first() else {
        return Err(ExcelError::Value.into());
    };
    let (rows, cols) = (first.rows(), first.cols());
    let locale = ctx.locale().clone();
    let mut count = 0u64;
    if pairs.omitted > 0
        && pairs
            .criteria
            .iter()
            .all(|criteria| criteria.matches(&Value::Empty, &locale))
    {
        count = pairs.omitted;
    }
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            if pairs.matches(row, col, &locale) {
                count = count.saturating_add(1);
            }
        }
    }
    finite_or_num(count as f64)
}

pub(super) fn fn_averageif(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let criteria = criteria_arg(ctx, args, 1)?;
    let avg_missing = is_missing_slot(args, 2);
    let mut values = vec![range_arg(ctx, args, 0)?];
    if !avg_missing {
        values.push(range_arg(ctx, args, 2)?);
    }
    if let Some((areas, _)) = aligned_reference_areas(ctx, &values)? {
        let c_areas = &areas[0..1];
        let target = if avg_missing { &areas[0] } else { &areas[1] };
        let crits = std::slice::from_ref(&criteria);
        if let Some(result) = stream_reference_criteria(
            ctx,
            CriteriaAggregateOp::Average,
            Some(target),
            c_areas,
            crits,
            0,
        )? {
            return Ok(result);
        }
    }
    let (mut arrays, omitted) = aligned_arrays(ctx, values)?;
    let range = arrays.remove(0);
    let target = arrays.pop().unwrap_or_else(|| range.clone());
    let pairs = CriteriaRanges {
        ranges: vec![range],
        criteria: vec![criteria],
        omitted,
    };
    average_matches(ctx, &target, &pairs)
}

pub(super) fn fn_averageifs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let (values, criteria) = collect_raw_criteria_args(ctx, args, Some(0), 1)?;
    if let Some((areas, _)) = aligned_reference_areas(ctx, &values)?
        && let Some(result) = stream_reference_criteria(
            ctx,
            CriteriaAggregateOp::Average,
            Some(&areas[0]),
            &areas[1..],
            &criteria,
            0,
        )?
    {
        return Ok(result);
    }
    let (mut ranges, omitted) = aligned_arrays(ctx, values)?;
    let target = ranges.remove(0);
    let pairs = CriteriaRanges {
        ranges,
        criteria,
        omitted,
    };
    average_matches(ctx, &target, &pairs)
}

pub(super) fn conditional_extremum(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    maximum: bool,
) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let op = if maximum {
        CriteriaAggregateOp::Max
    } else {
        CriteriaAggregateOp::Min
    };
    let (values, criteria) = collect_raw_criteria_args(ctx, args, Some(0), 1)?;
    if let Some((areas, _)) = aligned_reference_areas(ctx, &values)?
        && let Some(result) =
            stream_reference_criteria(ctx, op, Some(&areas[0]), &areas[1..], &criteria, 0)?
    {
        return Ok(result);
    }
    let (mut ranges, omitted) = aligned_arrays(ctx, values)?;
    let target = ranges.remove(0);
    let pairs = CriteriaRanges {
        ranges,
        criteria,
        omitted,
    };
    let locale = ctx.locale().clone();
    let mut best: Option<f64> = None;
    for row in 0..target.rows() {
        for col in 0..target.cols() {
            ctx.consume_fuel(1)?;
            if !pairs.matches(row, col, &locale) {
                continue;
            }
            let Some(cell) = target.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => {
                    best = Some(match best {
                        Some(current) => {
                            if maximum {
                                current.max(*number)
                            } else {
                                current.min(*number)
                            }
                        }
                        None => *number,
                    });
                }
                _ => {}
            }
        }
    }
    finite_or_num(best.unwrap_or(0.0))
}

fn average_matches(
    ctx: &mut dyn FunctionContext,
    target: &Array,
    pairs: &CriteriaRanges,
) -> FunctionResult<Value> {
    let locale = ctx.locale().clone();
    let mut sum = 0.0;
    let mut count = 0u64;
    for row in 0..target.rows() {
        for col in 0..target.cols() {
            ctx.consume_fuel(1)?;
            if !pairs.matches(row, col, &locale) {
                continue;
            }
            match target.get(row, col) {
                Some(Value::Error(error)) => return Err((*error).into()),
                Some(Value::Number(number)) => {
                    sum += number;
                    count = count.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    if count == 0 {
        return Err(ExcelError::Div0.into());
    }
    finite_or_num(sum / count as f64)
}
