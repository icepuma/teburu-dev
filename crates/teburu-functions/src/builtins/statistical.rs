//! M6-10 statistical aggregates, conditional aggregates, ranking,
//! percentiles, and distribution-free descriptive functions.
//!
//! Hot numerical aggregations (`AVERAGE`, `COUNT`, `MAX`, `MIN`, `STDEV`,
//! `VAR`, `GEOMEAN`, `HARMEAN`, ...) stream sparse worksheet references
//! through [`super::stat_helpers::for_each_number`] and use Welford online
//! updates where a mean/variance is needed, avoiding extra passes and value
//! copies. Functions that inherently require ordering (`MEDIAN`, `LARGE`,
//! `PERCENTILE`, `MODE`, `TRIMMEAN`, `SKEW`, `KURT`) collect numbers once and
//! sort deterministically.
//!
//! Compatibility names (`STDEV`, `STDEVP`, `VAR`, `VARP`, `MODE`,
//! `PERCENTILE`, `QUARTILE`, `PERCENTRANK`, `RANK`, `COVAR`) are registered as
//! distinct worksheet entries because the inventory treats them as separate
//! catalog functions and some modern siblings differ in arity/semantics.

mod moments;
mod ranking;

use moments::{
    fn_avedev, fn_correl, fn_covariance_p, fn_covariance_s, fn_devsq, fn_frequency, fn_geomean,
    fn_harmean, fn_kurt, fn_skew, fn_skew_p, fn_stdev_population, fn_stdev_sample, fn_stdeva,
    fn_stdevpa, fn_trimmean, fn_var_population, fn_var_sample, fn_vara, fn_varpa,
};
use ranking::{
    fn_large, fn_maxa, fn_maxifs, fn_median, fn_mina, fn_minifs, fn_mode_mult, fn_mode_sngl,
    fn_percentile_exc, fn_percentile_inc, fn_percentrank_exc, fn_percentrank_inc, fn_quartile_exc,
    fn_quartile_inc, fn_rank_avg, fn_rank_eq, fn_small, sorted_numbers,
};

use teburu_core::value::ExcelError;

use super::criteria_arg;
use teburu_calc::error::FunctionResult;
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::stat_helpers::{
    NumberMode, array_arg, array_numbers, collect_numbers, finite_or_num, for_each_number,
    paired_arrays, paired_numbers,
};
use super::{meta, reference_aggregation_metadata, register_native};
use teburu_calc::helpers::{arg_number, arg_number_or, is_missing_slot, trunc_i64};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Statistical;
    let reference_aggregation =
        |name: &'static str, min: usize| reference_aggregation_metadata(name, min, cat);

    register_native(
        registry,
        reference_aggregation("AVERAGE", 1),
        "AVERAGE",
        fn_average,
    )?;
    register_native(
        registry,
        reference_aggregation("AVERAGEA", 1),
        "AVERAGEA",
        fn_averagea,
    )?;
    register_native(
        registry,
        reference_aggregation("COUNT", 1),
        "COUNT",
        fn_count,
    )?;
    register_native(
        registry,
        reference_aggregation("COUNTA", 1),
        "COUNTA",
        fn_counta,
    )?;
    register_native(
        registry,
        meta("COUNTBLANK", 1, Some(1), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "COUNTBLANK",
        fn_countblank,
    )?;
    register_native(
        registry,
        meta("COUNTIF", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "COUNTIF",
        fn_countif,
    )?;
    register_native(
        registry,
        meta("COUNTIFS", 2, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "COUNTIFS",
        fn_countifs,
    )?;
    register_native(
        registry,
        meta("AVERAGEIF", 2, Some(3), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "AVERAGEIF",
        fn_averageif,
    )?;
    register_native(
        registry,
        meta("AVERAGEIFS", 3, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "AVERAGEIFS",
        fn_averageifs,
    )?;
    register_native(
        registry,
        meta("MAXIFS", 3, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MAXIFS",
        fn_maxifs,
    )?;
    register_native(
        registry,
        meta("MINIFS", 3, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MINIFS",
        fn_minifs,
    )?;
    register_native(registry, reference_aggregation("MAXA", 1), "MAXA", fn_maxa)?;
    register_native(registry, reference_aggregation("MINA", 1), "MINA", fn_mina)?;
    register_native(
        registry,
        reference_aggregation("MEDIAN", 1),
        "MEDIAN",
        fn_median,
    )?;
    register_native(
        registry,
        reference_aggregation("MODE.SNGL", 1),
        "MODE.SNGL",
        fn_mode_sngl,
    )?;
    register_native(
        registry,
        reference_aggregation("MODE.MULT", 1),
        "MODE.MULT",
        fn_mode_mult,
    )?;
    register_native(
        registry,
        reference_aggregation("MODE", 1),
        "MODE",
        fn_mode_sngl,
    )?;
    register_native(
        registry,
        meta("LARGE", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "LARGE",
        fn_large,
    )?;
    register_native(
        registry,
        meta("SMALL", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SMALL",
        fn_small,
    )?;
    for (name, function) in [
        (
            "RANK.EQ",
            fn_rank_eq as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("RANK.AVG", fn_rank_avg),
        ("RANK", fn_rank_eq),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(3), cat)
                .with_arg_mode(ArgMode::Reference)
                .with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            function,
        )?;
    }
    for (name, function) in [
        (
            "PERCENTILE.INC",
            fn_percentile_inc
                as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("PERCENTILE.EXC", fn_percentile_exc),
        ("PERCENTILE", fn_percentile_inc),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(2), cat)
                .with_arg_mode(ArgMode::Reference)
                .with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            function,
        )?;
    }
    for (name, function) in [
        (
            "QUARTILE.INC",
            fn_quartile_inc
                as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("QUARTILE.EXC", fn_quartile_exc),
        ("QUARTILE", fn_quartile_inc),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(2), cat)
                .with_arg_mode(ArgMode::Reference)
                .with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            function,
        )?;
    }
    for (name, function) in [
        (
            "PERCENTRANK.INC",
            fn_percentrank_inc
                as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("PERCENTRANK.EXC", fn_percentrank_exc),
        ("PERCENTRANK", fn_percentrank_inc),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(3), cat)
                .with_arg_mode(ArgMode::Reference)
                .with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            function,
        )?;
    }
    for (name, function, sample) in [
        (
            "STDEV.S",
            fn_stdev_sample
                as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
            true,
        ),
        ("STDEV.P", fn_stdev_population, false),
        ("STDEVA", fn_stdeva, true),
        ("STDEVPA", fn_stdevpa, false),
        ("STDEV", fn_stdev_sample, true),
        ("STDEVP", fn_stdev_population, false),
        ("VAR.S", fn_var_sample, true),
        ("VAR.P", fn_var_population, false),
        ("VARA", fn_vara, true),
        ("VARPA", fn_varpa, false),
        ("VAR", fn_var_sample, true),
        ("VARP", fn_var_population, false),
    ] {
        let _ = sample;
        register_native(registry, reference_aggregation(name, 1), name, function)?;
    }
    register_native(
        registry,
        meta("DEVSQ", 1, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "DEVSQ",
        fn_devsq,
    )?;
    register_native(
        registry,
        meta("AVEDEV", 1, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "AVEDEV",
        fn_avedev,
    )?;
    for (name, function) in [
        (
            "GEOMEAN",
            fn_geomean as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("HARMEAN", fn_harmean),
        ("SKEW", fn_skew),
        ("SKEW.P", fn_skew_p),
        ("KURT", fn_kurt),
    ] {
        register_native(registry, reference_aggregation(name, 1), name, function)?;
    }
    register_native(
        registry,
        reference_aggregation("TRIMMEAN", 2),
        "TRIMMEAN",
        fn_trimmean,
    )?;
    register_native(
        registry,
        meta("FREQUENCY", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "FREQUENCY",
        fn_frequency,
    )?;
    for (name, function) in [
        (
            "CORREL",
            fn_correl as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("PEARSON", fn_correl),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(2), cat)
                .with_arg_mode(ArgMode::Reference)
                .with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            function,
        )?;
    }
    for (name, sample) in [
        ("COVAR", false),
        ("COVARIANCE.P", false),
        ("COVARIANCE.S", true),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(2), cat)
                .with_arg_mode(ArgMode::Reference)
                .with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            if sample {
                fn_covariance_s
                    as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>
            } else {
                fn_covariance_p
            },
        )?;
    }
    Ok(())
}

struct Welford {
    count: u64,
    mean: f64,
    m2: f64,
}

impl Welford {
    const fn new() -> Self {
        Self {
            count: 0,
            mean: 0.0,
            m2: 0.0,
        }
    }

    fn add(&mut self, value: f64) {
        self.count = self.count.saturating_add(1);
        let count = self.count as f64;
        let delta = value - self.mean;
        self.mean += delta / count;
        let delta2 = value - self.mean;
        self.m2 += delta * delta2;
    }

    fn variance(&self, sample: bool) -> Option<f64> {
        if self.count == 0 || (sample && self.count < 2) {
            return None;
        }
        let denominator = if sample {
            (self.count - 1) as f64
        } else {
            self.count as f64
        };
        Some((self.m2 / denominator).max(0.0))
    }
}

fn streaming_average(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mode: NumberMode,
) -> FunctionResult<Value> {
    let mut welford = Welford::new();
    for_each_number(ctx, args, 0, args.len(), mode, false, |number| {
        welford.add(number);
        Ok(())
    })?;
    if welford.count == 0 {
        return Err(ExcelError::Div0.into());
    }
    finite_or_num(welford.mean)
}

fn fn_average(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    streaming_average(ctx, args, NumberMode::Standard)
}

fn fn_averagea(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    streaming_average(ctx, args, NumberMode::IncludeA)
}

fn fn_count(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut count = 0u64;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::CountOnly,
        true,
        |_| {
            count = count.saturating_add(1);
            Ok(())
        },
    )?;
    finite_or_num(count as f64)
}

fn fn_counta(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut count = 0u64;
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = teburu_calc::helpers::arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let targets = ctx.populated_cells_in_reference(&reference);
                for (sheet_id, addr) in targets {
                    ctx.consume_fuel(1)?;
                    let cell = ctx.cell_value(&sheet_id, addr)?;
                    if !matches!(cell, Value::Empty | Value::Missing) {
                        count = count.saturating_add(1);
                    }
                }
            }
            Value::Array(array) => {
                for cell in array.values() {
                    ctx.consume_fuel(1)?;
                    if !matches!(cell, Value::Empty | Value::Missing) {
                        count = count.saturating_add(1);
                    }
                }
            }
            Value::Empty | Value::Missing => {}
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
            _ => count = count.saturating_add(1),
        }
    }
    finite_or_num(count as f64)
}

fn fn_countblank(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw = teburu_calc::helpers::arg_raw(ctx, args, 0)?;
    let mut count = 0u64;
    match raw {
        Value::Error(error) => return Err(error.into()),
        Value::Reference(reference) => {
            let mut total_cells = 0u64;
            for area in reference.areas() {
                total_cells = total_cells.saturating_add(area.cell_count());
            }
            let targets = ctx.populated_cells_in_reference(&reference);
            let populated = u64::try_from(targets.len()).unwrap_or(u64::MAX);
            let empty_unpopulated = total_cells.saturating_sub(populated);
            count = empty_unpopulated;
            for (sheet_id, addr) in targets {
                ctx.consume_fuel(1)?;
                let cell = ctx.cell_value(&sheet_id, addr)?;
                if matches!(cell, Value::Empty | Value::Missing)
                    || matches!(&cell, Value::Text(text) if text.is_empty())
                {
                    count = count.saturating_add(1);
                }
            }
        }
        Value::Array(array) => {
            for cell in array.values() {
                ctx.consume_fuel(1)?;
                if matches!(cell, Value::Empty | Value::Missing)
                    || matches!(cell, Value::Text(text) if text.is_empty())
                {
                    count = count.saturating_add(1);
                }
            }
        }
        Value::Lambda(_) => return Err(ExcelError::Value.into()),
        Value::Empty | Value::Missing => count = 1,
        Value::Text(text) if text.is_empty() => count = 1,
        _ => {}
    }
    finite_or_num(count as f64)
}

fn fn_countif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let criteria = criteria_arg(ctx, args, 1)?;
    let raw = teburu_calc::helpers::arg_raw(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    let mut count = 0u64;
    match raw {
        Value::Error(error) => return Err(error.into()),
        Value::Reference(reference) => {
            if let Some(area) = reference.single_area() {
                let rows = area.bounds.row_count() as usize;
                let cols = area.bounds.col_count() as usize;
                let cells = (rows as u64).saturating_mul(cols as u64);
                if cells <= ctx.max_array_cells() && cells <= 100_000 {
                    let top = area.bounds.top_left();
                    let sheet_id = area.sheet_id.clone();
                    for row in 0..rows {
                        for col in 0..cols {
                            ctx.consume_fuel(1)?;
                            let row_offset = u32::try_from(row).unwrap_or(u32::MAX);
                            let col_offset = u32::try_from(col).unwrap_or(u32::MAX);
                            let (Some(addr_row), Some(addr_col)) = (
                                top.row().checked_add(row_offset),
                                top.col().checked_add(col_offset),
                            ) else {
                                return Err(ExcelError::Value.into());
                            };
                            let Ok(addr) = teburu_core::address::CellAddr::new(addr_row, addr_col)
                            else {
                                return Err(ExcelError::Value.into());
                            };
                            let cell = ctx.cell_value(&sheet_id, addr)?;
                            if criteria.matches(&cell, &locale) {
                                count = count.saturating_add(1);
                            }
                        }
                    }
                    return finite_or_num(count as f64);
                }
            }
            let matches_blank = criteria.matches(&Value::Empty, &locale);
            let mut total_cells = 0u64;
            for area in reference.areas() {
                total_cells = total_cells.saturating_add(area.cell_count());
            }
            let targets = ctx.populated_cells_in_reference(&reference);
            let populated = u64::try_from(targets.len()).unwrap_or(u64::MAX);
            if matches_blank {
                count = count.saturating_add(total_cells.saturating_sub(populated));
            }
            for (sheet_id, addr) in targets {
                ctx.consume_fuel(1)?;
                let cell = ctx.cell_value(&sheet_id, addr)?;
                if criteria.matches(&cell, &locale) {
                    count = count.saturating_add(1);
                }
            }
        }
        Value::Array(array) => {
            for cell in array.values() {
                ctx.consume_fuel(1)?;
                if criteria.matches(cell, &locale) {
                    count = count.saturating_add(1);
                }
            }
        }
        Value::Lambda(_) => return Err(ExcelError::Value.into()),
        scalar => {
            if criteria.matches(&scalar, &locale) {
                count = 1;
            }
        }
    }
    finite_or_num(count as f64)
}

fn parse_criteria_pairs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
) -> FunctionResult<Vec<(Array, teburu_calc::criteria::Criteria)>> {
    let mut pairs = Vec::new();
    let mut index = start;
    while index + 1 < args.len() {
        let range = array_arg(ctx, args, index)?;
        let criteria = criteria_arg(ctx, args, index + 1)?;
        pairs.push((range, criteria));
        index += 2;
    }
    if index != args.len() {
        return Err(ExcelError::Value.into());
    }
    Ok(pairs)
}

fn fn_countifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 2 || !args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let pairs = parse_criteria_pairs(ctx, args, 0)?;
    let Some((first, _)) = pairs.first() else {
        return Err(ExcelError::Value.into());
    };
    let rows = first.rows();
    let cols = first.cols();
    for (range, _) in &pairs {
        if range.rows() != rows || range.cols() != cols {
            return Err(ExcelError::Value.into());
        }
    }
    let locale = ctx.locale().clone();
    let mut count = 0u64;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut matched = true;
            for (range, criteria) in &pairs {
                let Some(cell) = range.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                if !criteria.matches(cell, &locale) {
                    matched = false;
                    break;
                }
            }
            if matched {
                count = count.saturating_add(1);
            }
        }
    }
    finite_or_num(count as f64)
}

fn fn_averageif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let criteria = criteria_arg(ctx, args, 1)?;
    let criteria_array = array_arg(ctx, args, 0)?;
    let average_array = if is_missing_slot(args, 2) {
        criteria_array.clone()
    } else {
        array_arg(ctx, args, 2)?
    };
    if criteria_array.rows() != average_array.rows()
        || criteria_array.cols() != average_array.cols()
    {
        return Err(ExcelError::Value.into());
    }
    let locale = ctx.locale().clone();
    let mut sum = 0.0;
    let mut count = 0u64;
    for row in 0..criteria_array.rows() {
        for col in 0..criteria_array.cols() {
            ctx.consume_fuel(1)?;
            let Some(criteria_cell) = criteria_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if !criteria.matches(criteria_cell, &locale) {
                continue;
            }
            let Some(cell) = average_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => {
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

fn fn_averageifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let average_array = array_arg(ctx, args, 0)?;
    let rows = average_array.rows();
    let cols = average_array.cols();
    let pairs = parse_criteria_pairs(ctx, args, 1)?;
    for (range, _) in &pairs {
        if range.rows() != rows || range.cols() != cols {
            return Err(ExcelError::Value.into());
        }
    }
    let locale = ctx.locale().clone();
    let mut sum = 0.0;
    let mut count = 0u64;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut matched = true;
            for (range, criteria) in &pairs {
                let Some(cell) = range.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                if !criteria.matches(cell, &locale) {
                    matched = false;
                    break;
                }
            }
            if !matched {
                continue;
            }
            let Some(cell) = average_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => {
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
