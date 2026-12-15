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

use teburu_core::value::ExcelError;

use crate::criteria::criteria_arg;
use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::stat_helpers::{
    NumberMode, array_arg, array_numbers, collect_numbers, finite_or_num, for_each_number,
    paired_arrays, paired_numbers,
};
use super::{meta, reference_aggregation_metadata, register_native};
use crate::helpers::{arg_number, arg_number_or, is_missing_slot, trunc_i64};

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
        let raw = crate::helpers::arg_raw(ctx, args, index)?;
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
    let raw = crate::helpers::arg_raw(ctx, args, 0)?;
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
    let raw = crate::helpers::arg_raw(ctx, args, 0)?;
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
) -> FunctionResult<Vec<(Array, crate::criteria::Criteria)>> {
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

fn conditional_extremum(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    maximum: bool,
) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let target = array_arg(ctx, args, 0)?;
    let rows = target.rows();
    let cols = target.cols();
    let pairs = parse_criteria_pairs(ctx, args, 1)?;
    for (range, _) in &pairs {
        if range.rows() != rows || range.cols() != cols {
            return Err(ExcelError::Value.into());
        }
    }
    let locale = ctx.locale().clone();
    let mut best: Option<f64> = None;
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

fn fn_maxifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    conditional_extremum(ctx, args, true)
}

fn fn_minifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    conditional_extremum(ctx, args, false)
}

fn fn_maxa(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    extremum_a(ctx, args, true)
}

fn fn_mina(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    extremum_a(ctx, args, false)
}

fn extremum_a(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    maximum: bool,
) -> FunctionResult<Value> {
    let mut best: Option<f64> = None;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::IncludeA,
        false,
        |number| {
            best = Some(match best {
                Some(current) => {
                    if maximum {
                        current.max(number)
                    } else {
                        current.min(number)
                    }
                }
                None => number,
            });
            Ok(())
        },
    )?;
    finite_or_num(best.unwrap_or(0.0))
}

fn sorted_numbers(values: &mut [f64]) {
    values.sort_by(f64::total_cmp);
}

fn fn_median(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    sorted_numbers(&mut values);
    let middle = values.len() / 2;
    let median = if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    };
    finite_or_num(median)
}

fn mode_candidates(values: &mut [f64]) -> Vec<f64> {
    sorted_numbers(values);
    let mut best_count = 0usize;
    let mut modes = Vec::new();
    let mut index = 0usize;
    while index < values.len() {
        let value = values[index];
        let mut end = index + 1;
        while end < values.len() && values[end] == value {
            end += 1;
        }
        let count = end - index;
        if count > best_count {
            best_count = count;
            modes.clear();
            modes.push(value);
        } else if count == best_count && count >= 2 {
            modes.push(value);
        }
        index = end;
    }
    if best_count < 2 { Vec::new() } else { modes }
}

fn fn_mode_sngl(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let modes = mode_candidates(&mut values);
    match modes.first() {
        Some(value) => finite_or_num(*value),
        None => Err(ExcelError::Na.into()),
    }
}

fn fn_mode_mult(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let modes = mode_candidates(&mut values);
    if modes.is_empty() {
        return Err(ExcelError::Na.into());
    }
    let rows = modes.len();
    Ok(Value::Array(ctx.make_array(
        rows,
        1,
        modes.into_iter().map(Value::Number).collect(),
    )?))
}

fn ranked_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    largest: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    let k_number = arg_number(ctx, args, 1)?;
    let k = trunc_i64(k_number).ok_or(ExcelError::Num)?;
    if k < 1 || usize::try_from(k).map_or(true, |k| k > values.len()) {
        return Err(ExcelError::Num.into());
    }
    sorted_numbers(&mut values);
    let index = (k as usize) - 1;
    let value = if largest {
        values[values.len() - 1 - index]
    } else {
        values[index]
    };
    finite_or_num(value)
}

fn fn_large(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    ranked_value(ctx, args, true)
}

fn fn_small(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    ranked_value(ctx, args, false)
}

fn rank_result(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    average_ties: bool,
) -> FunctionResult<Value> {
    let number = arg_number(ctx, args, 0)?;
    let values = array_numbers(&array_arg(ctx, args, 1)?)?;
    let order = arg_number_or(ctx, args, 2, 0.0)?;
    let ascending = order != 0.0;
    let Some(_) = values.iter().find(|value| **value == number) else {
        return Err(ExcelError::Na.into());
    };
    let better = values
        .iter()
        .filter(|value| {
            if ascending {
                **value < number
            } else {
                **value > number
            }
        })
        .count();
    if !average_ties {
        return finite_or_num((better + 1) as f64);
    }
    let ties = values.iter().filter(|value| **value == number).count();
    let rank = better as f64 + 1.0 + (ties.saturating_sub(1) as f64) / 2.0;
    finite_or_num(rank)
}

fn fn_rank_eq(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    rank_result(ctx, args, false)
}

fn fn_rank_avg(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    rank_result(ctx, args, true)
}

fn percentile_value(
    values: &mut [f64],
    probability: f64,
    exclusive: bool,
) -> Result<f64, ExcelError> {
    if !probability.is_finite() || values.is_empty() {
        return Err(ExcelError::Num);
    }
    sorted_numbers(values);
    let count = values.len();
    if exclusive {
        if probability <= 0.0 || probability >= 1.0 {
            return Err(ExcelError::Num);
        }
        let position = (count as f64 + 1.0) * probability - 1.0;
        if position < 0.0 || position > (count as f64 - 1.0) {
            return Err(ExcelError::Num);
        }
        let lower = position.floor() as usize;
        let fraction = position - lower as f64;
        if lower + 1 >= count {
            return Ok(values[count - 1]);
        }
        Ok(values[lower] + fraction * (values[lower + 1] - values[lower]))
    } else {
        if !(0.0..=1.0).contains(&probability) {
            return Err(ExcelError::Num);
        }
        let position = (count as f64 - 1.0) * probability;
        let lower = position.floor() as usize;
        let fraction = position - lower as f64;
        if lower + 1 >= count {
            return Ok(values[count - 1]);
        }
        Ok(values[lower] + fraction * (values[lower + 1] - values[lower]))
    }
}

fn percentile_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    exclusive: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let probability = arg_number(ctx, args, 1)?;
    finite_or_num(percentile_value(&mut values, probability, exclusive)?)
}

fn fn_percentile_inc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    percentile_function(ctx, args, false)
}

fn fn_percentile_exc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    percentile_function(ctx, args, true)
}

fn quartile_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    exclusive: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let quart_number = arg_number(ctx, args, 1)?;
    let quart = trunc_i64(quart_number).ok_or(ExcelError::Num)?;
    if !(0..=4).contains(&quart) {
        return Err(ExcelError::Num.into());
    }
    let probability = quart as f64 / 4.0;
    finite_or_num(percentile_value(&mut values, probability, exclusive)?)
}

fn fn_quartile_inc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    quartile_function(ctx, args, false)
}

fn fn_quartile_exc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    quartile_function(ctx, args, true)
}

fn percentrank_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    exclusive: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let target = arg_number(ctx, args, 1)?;
    let significance_number = arg_number_or(ctx, args, 2, 3.0)?;
    let significance = trunc_i64(significance_number).ok_or(ExcelError::Num)?;
    if significance < 1 {
        return Err(ExcelError::Num.into());
    }
    let places = significance.min(15) as i32;
    if values.is_empty() {
        return Err(ExcelError::Na.into());
    }
    sorted_numbers(&mut values);
    let minimum = values[0];
    let maximum = values[values.len() - 1];
    if target < minimum || target > maximum {
        return Err(ExcelError::Na.into());
    }
    let count = values.len();
    if count == 1 {
        return finite_or_num(if exclusive { 0.5 } else { 1.0 });
    }
    let denominator = if exclusive {
        count as f64 + 1.0
    } else {
        count as f64 - 1.0
    };
    let base_offset = if exclusive { 1.0 } else { 0.0 };
    let mut rank = None;
    for index in 0..count {
        if values[index] == target {
            rank = Some((base_offset + index as f64) / denominator);
            break;
        }
        if index + 1 < count && values[index] < target && target < values[index + 1] {
            let fraction = (target - values[index]) / (values[index + 1] - values[index]);
            rank = Some((base_offset + index as f64 + fraction) / denominator);
            break;
        }
    }
    let Some(rank) = rank else {
        return Err(ExcelError::Na.into());
    };
    let factor = 10_f64.powi(places);
    let truncated = (rank * factor).trunc() / factor;
    finite_or_num(truncated)
}

fn fn_percentrank_inc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    percentrank_function(ctx, args, false)
}

fn fn_percentrank_exc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    percentrank_function(ctx, args, true)
}

fn stdev_variance(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mode: NumberMode,
    sample: bool,
    square_root: bool,
) -> FunctionResult<Value> {
    let mut welford = Welford::new();
    for_each_number(ctx, args, 0, args.len(), mode, false, |number| {
        welford.add(number);
        Ok(())
    })?;
    let Some(variance) = welford.variance(sample) else {
        return Err(ExcelError::Div0.into());
    };
    let result = if square_root {
        variance.sqrt()
    } else {
        variance
    };
    finite_or_num(result)
}

fn fn_stdev_sample(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, true, true)
}

fn fn_stdev_population(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, false, true)
}

fn fn_stdeva(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, true, true)
}

fn fn_stdevpa(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, false, true)
}

fn fn_var_sample(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, true, false)
}

fn fn_var_population(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, false, false)
}

fn fn_vara(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, true, false)
}

fn fn_varpa(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, false, false)
}

fn fn_devsq(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut welford = Welford::new();
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::Standard,
        false,
        |number| {
            welford.add(number);
            Ok(())
        },
    )?;
    if welford.count == 0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(welford.m2)
}

fn fn_avedev(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    let mut welford = Welford::new();
    for value in &values {
        welford.add(*value);
    }
    let mean = welford.mean;
    let total: f64 = values.iter().map(|value| (value - mean).abs()).sum();
    finite_or_num(total / values.len() as f64)
}

fn fn_geomean(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut count = 0u64;
    let mut log_sum = 0.0;
    let mut invalid = false;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::Standard,
        false,
        |number| {
            if number <= 0.0 {
                invalid = true;
            } else {
                log_sum += number.ln();
            }
            count = count.saturating_add(1);
            Ok(())
        },
    )?;
    if invalid || count == 0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num((log_sum / count as f64).exp())
}

fn fn_harmean(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut count = 0u64;
    let mut harmonic = 0.0_f64;
    let mut invalid = false;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::Standard,
        false,
        |number| {
            if number <= 0.0 {
                invalid = true;
            } else if count == 0 {
                harmonic = number;
                count = 1;
            } else {
                let new_count = count.saturating_add(1);
                let ratio = harmonic / number;
                let next = if ratio.is_finite() && ratio <= 1e150 {
                    new_count as f64 * harmonic / (count as f64 + ratio)
                } else {
                    let inverse = number / harmonic;
                    new_count as f64 * number / (count as f64 * inverse + 1.0)
                };
                harmonic = next;
                count = new_count;
            }
            Ok(())
        },
    )?;
    if invalid || count == 0 || !harmonic.is_finite() || harmonic <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(harmonic)
}

fn fn_trimmean(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let percent = arg_number(ctx, args, 1)?;
    if !percent.is_finite() || percent < 0.0 || percent >= 1.0 {
        return Err(ExcelError::Num.into());
    }
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    let trim = ((values.len() as f64) * percent / 2.0).floor() as usize;
    if trim.saturating_mul(2) >= values.len() {
        return Err(ExcelError::Num.into());
    }
    sorted_numbers(&mut values);
    let kept = &values[trim..values.len() - trim];
    let sum: f64 = kept.iter().sum();
    finite_or_num(sum / kept.len() as f64)
}

fn central_moments(values: &[f64]) -> (f64, f64) {
    let mut welford = Welford::new();
    for value in values {
        welford.add(*value);
    }
    (welford.mean, welford.m2.max(0.0))
}

fn fn_skew(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let n = values.len();
    if n < 3 {
        return Err(ExcelError::Div0.into());
    }
    let (mean, m2) = central_moments(&values);
    let sample_variance = m2 / (n - 1) as f64;
    let stddev = sample_variance.sqrt();
    if !stddev.is_finite() || stddev <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    let cube_sum: f64 = values
        .iter()
        .map(|value| ((value - mean) / stddev).powi(3))
        .sum();
    let nf = n as f64;
    let skew = nf / ((nf - 1.0) * (nf - 2.0)) * cube_sum;
    finite_or_num(skew)
}

fn fn_skew_p(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let n = values.len();
    if n == 0 {
        return Err(ExcelError::Div0.into());
    }
    let (mean, m2) = central_moments(&values);
    let sigma = (m2 / n as f64).sqrt();
    if !sigma.is_finite() || sigma <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    let cube_sum: f64 = values
        .iter()
        .map(|value| ((value - mean) / sigma).powi(3))
        .sum();
    finite_or_num(cube_sum / n as f64)
}

fn fn_kurt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let n = values.len();
    if n < 4 {
        return Err(ExcelError::Div0.into());
    }
    let (mean, m2) = central_moments(&values);
    let stddev = (m2 / (n - 1) as f64).sqrt();
    if !stddev.is_finite() || stddev <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    let fourth_sum: f64 = values
        .iter()
        .map(|value| ((value - mean) / stddev).powi(4))
        .sum();
    let nf = n as f64;
    let kurt = nf * (nf + 1.0) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0)) * fourth_sum
        - 3.0 * (nf - 1.0).powi(2) / ((nf - 2.0) * (nf - 3.0));
    finite_or_num(kurt)
}

fn fn_frequency(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let data_array = array_arg(ctx, args, 0)?;
    let bins_array = array_arg(ctx, args, 1)?;
    let data = array_numbers(&data_array)?;
    let mut bins = Vec::new();
    for value in bins_array.values() {
        match value {
            Value::Error(error) => return Err((*error).into()),
            Value::Number(number) => bins.push(*number),
            _ => {}
        }
    }
    let mut indexed: Vec<(f64, usize)> = bins
        .iter()
        .copied()
        .enumerate()
        .map(|(index, bin)| (bin, index))
        .collect();
    indexed.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut counts = vec![0u64; bins.len() + 1];
    let mut overflow = 0u64;
    let sorted_bins: Vec<f64> = indexed.iter().map(|(bin, _)| *bin).collect();
    let mut bucket_counts = vec![0u64; sorted_bins.len()];
    for value in &data {
        let mut found = false;
        for (index, bin) in sorted_bins.iter().enumerate() {
            if *value <= *bin {
                bucket_counts[index] = bucket_counts[index].saturating_add(1);
                found = true;
                break;
            }
        }
        if !found {
            overflow = overflow.saturating_add(1);
        }
    }
    // Map sorted bucket counts back to the first occurrence of each bin value
    // in the original bins order. Duplicate bin upper bounds receive zero for
    // the repeated entries, matching sorted-input behavior.
    for (sorted_index, (_, original_index)) in indexed.iter().enumerate() {
        counts[*original_index] = bucket_counts[sorted_index];
    }
    counts[bins.len()] = overflow;
    let rows = bins.len() + 1;
    let values = counts
        .into_iter()
        .map(|count| Value::Number(count as f64))
        .collect();
    Ok(Value::Array(ctx.make_array(rows, 1, values)?))
}

fn covariance(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    sample: bool,
) -> FunctionResult<Value> {
    let (left, right) = paired_arrays(ctx, args, 0, 1)?;
    let pairs = paired_numbers(&left, &right)?;
    if pairs.is_empty() || (sample && pairs.len() < 2) {
        return Err(ExcelError::Div0.into());
    }
    let n = pairs.len() as f64;
    let mean_x: f64 = pairs.iter().map(|(x, _)| *x).sum::<f64>() / n;
    let mean_y: f64 = pairs.iter().map(|(_, y)| *y).sum::<f64>() / n;
    let total: f64 = pairs.iter().map(|(x, y)| (x - mean_x) * (y - mean_y)).sum();
    let denominator = if sample { n - 1.0 } else { n };
    finite_or_num(total / denominator)
}

fn fn_covariance_p(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    covariance(ctx, args, false)
}

fn fn_covariance_s(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    covariance(ctx, args, true)
}

fn fn_correl(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (left, right) = paired_arrays(ctx, args, 0, 1)?;
    let pairs = paired_numbers(&left, &right)?;
    if pairs.is_empty() {
        return Err(ExcelError::Div0.into());
    }
    let n = pairs.len() as f64;
    let mean_x: f64 = pairs.iter().map(|(x, _)| *x).sum::<f64>() / n;
    let mean_y: f64 = pairs.iter().map(|(_, y)| *y).sum::<f64>() / n;
    let mut sum_xy = 0.0;
    let mut sum_xx = 0.0;
    let mut sum_yy = 0.0;
    for (x, y) in &pairs {
        let dx = x - mean_x;
        let dy = y - mean_y;
        sum_xy += dx * dy;
        sum_xx += dx * dx;
        sum_yy += dy * dy;
    }
    let denominator = (sum_xx * sum_yy).sqrt();
    if !denominator.is_finite() || denominator <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    finite_or_num((sum_xy / denominator).clamp(-1.0, 1.0))
}
