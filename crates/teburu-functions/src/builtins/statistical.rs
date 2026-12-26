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
use super::extent::aligned_arrays;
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

fn countif_single(
    ctx: &mut dyn FunctionContext,
    raw: &Value,
    criteria: &teburu_calc::criteria::Criteria,
    locale: &teburu_calc::coerce::Locale,
) -> FunctionResult<Value> {
    let mut count = 0u64;
    match raw {
        Value::Error(error) => return Err((*error).into()),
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
        return Err(teburu_calc::error::EvalError::ArrayLimitExceeded {
            cells: out_cells,
            limit: ctx.max_array_cells(),
        }
        .into());
    }
    let Value::Reference(reference) = raw else {
        let mut results = Vec::with_capacity(criteria_array.len());
        for crit_value in criteria_array.values() {
            ctx.consume_fuel(1)?;
            let value = match teburu_calc::criteria::Criteria::from_value(crit_value, locale) {
                Ok(criteria) => match countif_single(ctx, raw, &criteria, locale) {
                    Ok(v) => v,
                    Err(teburu_calc::error::FunctionError::Excel(e)) => Value::Error(e),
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
    let mut freq: std::collections::HashMap<CountKey, u64> = std::collections::HashMap::new();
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
        let criteria = match teburu_calc::criteria::Criteria::from_value(crit_value, locale) {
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
            Err(teburu_calc::error::FunctionError::Excel(e)) => Value::Error(e),
            Err(other) => return Err(other),
        });
    }
    Ok(Value::Array(ctx.make_array(rows, cols, results)?))
}

fn fn_countif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw = teburu_calc::helpers::arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let crit_raw = teburu_calc::helpers::arg_raw(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    let crit_multi = match &crit_raw {
        Value::Reference(reference) => {
            reference
                .single_area()
                .is_some_and(|area| !area.is_single_cell())
                || reference.areas().len() > 1
        }
        Value::Array(array) => array.len() > 1,
        _ => false,
    };
    if crit_multi {
        let criteria_array = teburu_calc::helpers::value_to_array(ctx, &crit_raw)?;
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
    let criteria = teburu_calc::criteria::Criteria::from_value(&criteria_value, &locale)?;
    countif_single(ctx, &raw, &criteria, &locale)
}

struct CriteriaRanges {
    ranges: Vec<Array>,
    criteria: Vec<teburu_calc::criteria::Criteria>,
    /// Positions after the last value. They are blank in every range.
    omitted: u64,
}

impl CriteriaRanges {
    /// Returns whether the position satisfies every criterion.
    fn matches(&self, row: usize, col: usize, locale: &teburu_calc::coerce::Locale) -> bool {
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

/// Reads criteria pairs from `args[start..]`. The optional
/// `target` argument must have the same shape as the ranges.
fn criteria_ranges(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    target: Option<usize>,
    start: usize,
) -> FunctionResult<(Option<Array>, CriteriaRanges)> {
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
    let (mut ranges, omitted) = aligned_arrays(ctx, values)?;
    let target = target.map(|_| ranges.remove(0));
    Ok((
        target,
        CriteriaRanges {
            ranges,
            criteria,
            omitted,
        },
    ))
}

fn range_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Value> {
    match teburu_calc::helpers::arg_raw(ctx, args, index)? {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) if reference.single_area().is_none() => {
            Err(ExcelError::Value.into())
        }
        value => Ok(value),
    }
}

fn fn_countifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 2 || !args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let (_, pairs) = criteria_ranges(ctx, args, None, 0)?;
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

fn fn_averageif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let criteria = criteria_arg(ctx, args, 1)?;
    let mut values = vec![range_arg(ctx, args, 0)?];
    if !is_missing_slot(args, 2) {
        values.push(range_arg(ctx, args, 2)?);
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

fn fn_averageifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let (target, pairs) = criteria_ranges(ctx, args, Some(0), 1)?;
    average_matches(ctx, &target.ok_or(ExcelError::Value)?, &pairs)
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
