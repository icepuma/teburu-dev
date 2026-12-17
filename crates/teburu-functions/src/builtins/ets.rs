//! Exponential-smoothing time-series forecasting functions:
//! `FORECAST.ETS`, `FORECAST.ETS.CONFINT`, `FORECAST.ETS.SEASONALITY`, and
//! `FORECAST.ETS.STAT`.
//!
//! The implementation is a deterministic, bounded, from-scratch approximation
//! of Excel's AAA exponential smoothing:
//!
//! * timeline/value arrays must have equal shape (`#N/A` otherwise) and be
//!   numeric; duplicate timestamps are aggregated according to the
//!   `aggregation` code (0/1 average, 2 count, 3 counta, 4 max, 5 median,
//!   6 min, 7 sum);
//! * timestamps are sorted deterministically; a constant positive step is
//!   required (`#NUM!` otherwise); gaps may be filled with zeros or linear
//!   interpolation (`data_completion` 0/1), up to the documented 30% missing
//!   sample budget;
//! * seasonality is explicit (`0` none, positive whole period up to 8,760) or
//!   automatically detected from detrended-autocorrelation candidates
//!   (periods 2..=366) when `seasonality = 1`;
//! * additive Holt/Holt-Winters smoothing parameters are selected by a
//!   deterministic small grid minimizing in-sample SSE. Forecasts require
//!   `target_date >= last timeline value`.
//!
//! Excel's proprietary AAA solver, exact confidence-interval scaling, and
//! candidate seasonality heuristics are not published; behavior is therefore
//! documented independently in `docs/functions/PARITY-NOTES.md`
//! (`NEW-004`). Limits: `MAX_ETS_POINTS` (10,000 observations -> typed
//! `EvalError::ResourceLimitExceeded` resource `ets_points`) and evaluation
//! fuel consumed per model-grid simulation.

use teburu_core::value::ExcelError;

use teburu_calc::coerce::coerce_to_number;
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::special;
use teburu_calc::value::Value;

use super::stat_helpers::array_arg;
use super::{meta, register_native};
use teburu_calc::helpers::{arg_number, arg_value, is_missing_slot, trunc_i64};

/// Maximum accepted historical observations per ETS call.
pub(crate) const MAX_ETS_POINTS: usize = 10_000;
/// Documented maximum supported explicit seasonality length.
pub(crate) const MAX_ETS_SEASONALITY: i64 = 8_760;
/// Maximum automatic seasonality candidate search period.
pub(crate) const MAX_AUTO_SEASONALITY: usize = 366;

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Statistical;
    let ets_meta = |name: &'static str, min: usize, max: Option<usize>| {
        meta(name, min, max, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware)
    };
    register_native(
        registry,
        ets_meta("FORECAST.ETS", 3, Some(6)),
        "FORECAST.ETS",
        fn_forecast_ets,
    )?;
    register_native(
        registry,
        ets_meta("FORECAST.ETS.CONFINT", 3, Some(7)),
        "FORECAST.ETS.CONFINT",
        fn_forecast_ets_confint,
    )?;
    register_native(
        registry,
        ets_meta("FORECAST.ETS.SEASONALITY", 2, Some(4)),
        "FORECAST.ETS.SEASONALITY",
        fn_forecast_ets_seasonality,
    )?;
    register_native(
        registry,
        ets_meta("FORECAST.ETS.STAT", 3, Some(6)),
        "FORECAST.ETS.STAT",
        fn_forecast_ets_stat,
    )?;
    Ok(())
}

fn optional_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    default: f64,
) -> FunctionResult<f64> {
    if is_missing_slot(args, index) {
        return Ok(default);
    }
    let value = arg_value(ctx, args, index)?;
    match value {
        Value::Missing | Value::Empty => Ok(default),
        Value::Error(error) => Err(error.into()),
        other => {
            let locale = ctx.locale().clone();
            Ok(coerce_to_number(&other, &locale)?)
        }
    }
}

fn parse_seasonality(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    let number = optional_number(ctx, args, index, 1.0)?;
    if !number.is_finite()
        || number.fract() != 0.0
        || number < 0.0
        || number > MAX_ETS_SEASONALITY as f64
    {
        return Err(ExcelError::Num.into());
    }
    trunc_i64(number).ok_or_else(|| ExcelError::Num.into())
}

fn parse_data_completion(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    let number = optional_number(ctx, args, index, 1.0)?;
    if !number.is_finite() || number.fract() != 0.0 {
        return Err(ExcelError::Value.into());
    }
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if !matches!(code, 0 | 1) {
        return Err(ExcelError::Value.into());
    }
    Ok(code)
}

fn parse_aggregation(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    let number = optional_number(ctx, args, index, 0.0)?;
    if !number.is_finite() || number.fract() != 0.0 {
        return Err(ExcelError::Value.into());
    }
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if !(0..=7).contains(&code) {
        return Err(ExcelError::Value.into());
    }
    Ok(code)
}

fn aggregate_duplicates(code: i64, values: &mut [f64]) -> Result<f64, ExcelError> {
    if values.is_empty() {
        return Err(ExcelError::Num);
    }
    let result = match code {
        0 | 1 => values.iter().sum::<f64>() / values.len() as f64,
        2 | 3 => values.len() as f64,
        4 => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        5 => {
            let sorted = values;
            sorted.sort_by(f64::total_cmp);
            let middle = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            } else {
                sorted[middle]
            }
        }
        6 => values.iter().copied().fold(f64::INFINITY, f64::min),
        7 => values.iter().sum::<f64>(),
        _ => return Err(ExcelError::Value),
    };
    if result.is_finite() {
        Ok(result)
    } else {
        Err(ExcelError::Num)
    }
}

struct SeriesData {
    values: Vec<f64>,
    step: f64,
    last_x: f64,
}

fn parse_series(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    values_index: usize,
    timeline_index: usize,
    completion_index: usize,
    aggregation_index: usize,
) -> FunctionResult<SeriesData> {
    let completion = parse_data_completion(ctx, args, completion_index)?;
    let aggregation = parse_aggregation(ctx, args, aggregation_index)?;
    let values_array = array_arg(ctx, args, values_index)?;
    let timeline_array = array_arg(ctx, args, timeline_index)?;
    if values_array.rows() != timeline_array.rows() || values_array.cols() != timeline_array.cols()
    {
        return Err(ExcelError::Na.into());
    }
    if values_array.len() > MAX_ETS_POINTS {
        return Err(FunctionError::Eval(EvalError::ResourceLimitExceeded {
            resource: "ets_points",
            limit: MAX_ETS_POINTS as u64,
        }));
    }
    let mut pairs = Vec::with_capacity(values_array.len());
    ctx.consume_fuel(values_array.len() as u64)?;
    for (value, time) in values_array.values().iter().zip(timeline_array.values()) {
        match (value, time) {
            (Value::Error(error), _) | (_, Value::Error(error)) => return Err((*error).into()),
            (Value::Number(y), Value::Number(x)) if x.is_finite() && y.is_finite() => {
                pairs.push((*x, *y));
            }
            (Value::Number(_), Value::Number(_)) => return Err(ExcelError::Num.into()),
            _ => {}
        }
    }
    pairs.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut grouped = Vec::with_capacity(pairs.len());
    let mut duplicates = Vec::new();
    for group in pairs.chunk_by(|a, b| a.0 == b.0) {
        duplicates.clear();
        duplicates.extend(group.iter().map(|&(_, y)| y));
        grouped.push((
            group[0].0,
            aggregate_duplicates(aggregation, &mut duplicates)?,
        ));
    }
    if grouped.len() < 2 {
        return Err(ExcelError::Num.into());
    }
    // With at most 30% missing samples, at least one adjacent pair has the base step.
    let step = grouped
        .windows(2)
        .map(|w| w[1].0 - w[0].0)
        .fold(f64::INFINITY, f64::min);
    if !step.is_finite() || step <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    let mut values = Vec::with_capacity(grouped.len());
    values.push(grouped[0].1);
    for window in grouped.windows(2) {
        let (x0, y0) = window[0];
        let (x1, y1) = window[1];
        let gap = (x1 - x0) / step;
        let slots = gap.round();
        if !gap.is_finite() || slots < 1.0 || (gap - slots).abs() > 1e-6 * gap {
            return Err(ExcelError::Num.into());
        }
        if slots > (MAX_ETS_POINTS - values.len()) as f64 {
            return Err(EvalError::ResourceLimitExceeded {
                resource: "ets_points",
                limit: MAX_ETS_POINTS as u64,
            }
            .into());
        }
        let slots = slots as usize;
        ctx.consume_fuel((slots - 1) as u64)?;
        for offset in 1..slots {
            let weight = offset as f64 / slots as f64;
            values.push(if completion == 0 {
                0.0
            } else {
                y0 * (1.0 - weight) + y1 * weight
            });
        }
        values.push(y1);
    }
    if (values.len() - grouped.len()) * 10 > values.len() * 3 {
        return Err(ExcelError::Num.into());
    }
    let last_x = grouped[grouped.len() - 1].0;
    Ok(SeriesData {
        values,
        step,
        last_x,
    })
}

fn detrended_residuals(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    if n < 2 {
        return vec![0.0; n];
    }
    let count = n as f64;
    let mean_index = (count - 1.0) / 2.0;
    let mean_value = values.iter().sum::<f64>() / count;
    let mut numerator = 0.0;
    let mut denominator = 0.0;
    for (index, value) in values.iter().enumerate() {
        let centered = index as f64 - mean_index;
        numerator += centered * (*value - mean_value);
        denominator += centered * centered;
    }
    let slope = if denominator > 0.0 {
        numerator / denominator
    } else {
        0.0
    };
    let intercept = mean_value - slope * mean_index;
    values
        .iter()
        .enumerate()
        .map(|(index, value)| value - (intercept + slope * index as f64))
        .collect()
}

fn detect_seasonality(ctx: &mut dyn FunctionContext, values: &[f64]) -> FunctionResult<usize> {
    let n = values.len();
    if n < 4 {
        return Ok(0);
    }
    // Keep detection independent of the measurement unit.
    let scale = values.iter().map(|x| x.abs()).fold(0.0, f64::max);
    if scale == 0.0 {
        return Ok(0);
    }
    let scaled: Vec<_> = values.iter().map(|v| v / scale).collect();
    let residuals = detrended_residuals(&scaled);
    let energy: f64 = residuals.iter().map(|value| value * value).sum();
    if !energy.is_finite() || energy <= f64::EPSILON.powi(2) * n as f64 * 64. {
        return Ok(0);
    }
    let max_period = (n / 2).min(MAX_AUTO_SEASONALITY);

    let mut best_period = 0usize;
    let mut best_score = 0.0f64;
    // Reserve the entire bounded search so that an exact match cannot
    // change the fuel requirement for a given input length.
    ctx.consume_fuel((2..=max_period).map(|p| (n - p) as u64).sum())?;
    for period in 2..=max_period {
        // An exact repeated pattern can contain a linear trend. The
        // shortest lag with constant differences is its fundamental period.
        let shift = scaled[period] - scaled[0];
        if scaled
            .iter()
            .zip(&scaled[period..])
            .all(|(a, b)| (b - a - shift).abs() <= 16. * f64::EPSILON)
        {
            return Ok(period);
        }
        let mut covariance = 0.0;
        let mut norm = 0.0;
        for index in 0..(n - period) {
            covariance += residuals[index] * residuals[index + period];
            norm += residuals[index] * residuals[index];
        }
        if norm <= 0.0 {
            continue;
        }
        let score = covariance / norm;
        if score > 0.3 && (score > best_score + 1e-9 || best_period == 0) {
            best_score = score;
            best_period = period;
        }
    }
    Ok(best_period)
}

#[derive(Clone)]
struct Simulation {
    sse: f64,
    level: f64,
    trend: f64,
    seasonal: Vec<f64>,
    fitted: Vec<f64>,
}

fn simulate(values: &[f64], season_len: usize, alpha: f64, beta: f64, gamma: f64) -> Simulation {
    let n = values.len();
    let mut fitted = Vec::with_capacity(n);
    let mut sse = 0.0;
    let mut level;
    let mut trend;
    let mut seasonal = vec![0.0; season_len];
    if season_len > 0 && n >= 2 * season_len {
        let first_mean = values[..season_len].iter().sum::<f64>() / season_len as f64;
        let second_mean =
            values[season_len..2 * season_len].iter().sum::<f64>() / season_len as f64;
        trend = (second_mean - first_mean) / season_len as f64;
        // The cycle mean describes its midpoint. Remove the slope from
        // each phase and start forecasting at the end of the first cycle.
        let half = (season_len - 1) as f64 / 2.0;
        level = first_mean + half * trend;
        for index in 0..season_len {
            seasonal[index] = values[index] - (first_mean + (index as f64 - half) * trend);
        }
        fitted.extend_from_slice(&values[..season_len]);
        for index in season_len..n {
            let seasonal_component = seasonal[index % season_len];
            let forecast = level + trend + seasonal_component;
            fitted.push(forecast);
            let error = values[index] - forecast;
            sse += error * error;
            let new_level =
                alpha * (values[index] - seasonal_component) + (1.0 - alpha) * (level + trend);
            let new_trend = beta * (new_level - level) + (1.0 - beta) * trend;
            let new_seasonal =
                gamma * (values[index] - new_level) + (1.0 - gamma) * seasonal_component;
            seasonal[index % season_len] = new_seasonal;
            level = new_level;
            trend = new_trend;
        }
    } else {
        level = values.first().copied().unwrap_or(0.0);
        trend = if n > 1 { values[1] - values[0] } else { 0.0 };
        fitted.push(level);
        for value in values.iter().skip(1) {
            let forecast = level + trend;
            fitted.push(forecast);
            let error = *value - forecast;
            sse += error * error;
            let new_level = alpha * *value + (1.0 - alpha) * (level + trend);
            let new_trend = beta * (new_level - level) + (1.0 - beta) * trend;
            level = new_level;
            trend = new_trend;
        }
    }
    Simulation {
        sse,
        level,
        trend,
        seasonal,
        fitted,
    }
}

struct EtsFit {
    alpha: f64,
    beta: f64,
    gamma: f64,
    season_len: usize,
    simulation: Simulation,
    values: Vec<f64>,
    step: f64,
    last_x: f64,
}

fn fit_ets(
    ctx: &mut dyn FunctionContext,
    series: &SeriesData,
    requested_seasonality: i64,
) -> FunctionResult<EtsFit> {
    let values = &series.values;
    let n = values.len();
    if n < 2 {
        return Err(ExcelError::Num.into());
    }
    let season_len = if requested_seasonality == 0 {
        0
    } else if requested_seasonality == 1 {
        detect_seasonality(ctx, values)?
    } else {
        let requested = usize::try_from(requested_seasonality).map_err(|_| ExcelError::Num)?;
        if requested < 2 {
            return Err(ExcelError::Num.into());
        }
        if requested > n / 2 {
            return Err(ExcelError::Num.into());
        }
        requested
    };
    let alpha_grid: &[f64] = if season_len == 0 {
        &[0.1, 0.3, 0.5, 0.7, 0.9]
    } else {
        &[0.2, 0.5, 0.8]
    };
    let beta_grid: &[f64] = if season_len == 0 {
        &[0.05, 0.2, 0.5, 0.8]
    } else {
        &[0.05, 0.2, 0.5]
    };
    let gamma_grid: &[f64] = if season_len == 0 {
        &[0.0]
    } else {
        &[0.1, 0.3, 0.6]
    };
    let mut best: Option<(f64, f64, f64, f64, Simulation)> = None;
    let fuel_per_candidate = u64::try_from(n.max(1)).unwrap_or(u64::MAX);
    for alpha in alpha_grid {
        for beta in beta_grid {
            for gamma in gamma_grid {
                ctx.consume_fuel(fuel_per_candidate)?;
                let simulation = simulate(values, season_len, *alpha, *beta, *gamma);
                let score = if simulation.sse.is_finite() {
                    simulation.sse
                } else {
                    f64::INFINITY
                };
                let replace = match &best {
                    None => true,
                    Some((best_score, _, _, _, _)) => score < *best_score,
                };
                if replace {
                    best = Some((score, *alpha, *beta, *gamma, simulation));
                }
            }
        }
    }
    let Some((_, alpha, beta, gamma, simulation)) = best else {
        return Err(ExcelError::Num.into());
    };
    if !simulation.sse.is_finite() {
        return Err(ExcelError::Num.into());
    }
    Ok(EtsFit {
        alpha,
        beta,
        gamma: if season_len == 0 { 0.0 } else { gamma },
        season_len,
        simulation,
        values: values.clone(),
        step: series.step,
        last_x: series.last_x,
    })
}

fn forecast_at(fit: &EtsFit, target: f64) -> Result<f64, ExcelError> {
    if !target.is_finite() || target < fit.last_x {
        return Err(ExcelError::Num);
    }
    let horizon = (target - fit.last_x) / fit.step;
    if !horizon.is_finite() || horizon < 0.0 {
        return Err(ExcelError::Num);
    }
    let seasonal_component = if fit.season_len > 0 {
        let steps = horizon.round();
        if !steps.is_finite() || steps.abs() > 1e15 {
            return Err(ExcelError::Num);
        }
        let index =
            (fit.values.len() as i64 - 1 + steps as i64).rem_euclid(fit.season_len as i64) as usize;
        fit.simulation.seasonal.get(index).copied().unwrap_or(0.0)
    } else {
        0.0
    };
    let value = fit.simulation.level + horizon * fit.simulation.trend + seasonal_component;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn residual_metrics(fit: &EtsFit) -> (f64, f64, f64, f64, f64) {
    let n = fit.values.len();
    if n <= 1 {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    }
    let mut abs_sum = 0.0;
    let mut squared_sum = 0.0;
    let mut smape_sum = 0.0;
    let mut naive_sum = 0.0;
    let mut count = 0.0;
    for index in 1..n {
        let actual = fit.values[index];
        let forecast = fit.simulation.fitted[index];
        let error = actual - forecast;
        abs_sum += error.abs();
        squared_sum += error * error;
        let denominator = actual.abs() + forecast.abs();
        if denominator > 0.0 {
            smape_sum += 2.0 * error.abs() / denominator;
        }
        naive_sum += (actual - fit.values[index - 1]).abs();
        count += 1.0;
    }
    let mae = abs_sum / count;
    let rmse = (squared_sum / count).sqrt();
    let smape = 100.0 * smape_sum / count;
    let naive_mean = naive_sum / count;
    let mase = if naive_mean > 0.0 {
        mae / naive_mean
    } else {
        0.0
    };
    let variance = squared_sum / count;
    (mase, smape, mae, rmse, variance)
}

fn fn_forecast_ets(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let target = arg_number(ctx, args, 0)?;
    let series = parse_series(ctx, args, 1, 2, 4, 5)?;
    let seasonality = parse_seasonality(ctx, args, 3)?;
    let fit = fit_ets(ctx, &series, seasonality)?;
    let forecast = forecast_at(&fit, target)?;
    Ok(Value::Number(forecast))
}

fn fn_forecast_ets_confint(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let target = arg_number(ctx, args, 0)?;
    let series = parse_series(ctx, args, 1, 2, 5, 6)?;
    let confidence = optional_number(ctx, args, 3, 0.95)?;
    if !confidence.is_finite() || !(0.0 < confidence && confidence < 1.0) {
        return Err(ExcelError::Num.into());
    }
    let seasonality = parse_seasonality(ctx, args, 4)?;
    let fit = fit_ets(ctx, &series, seasonality)?;
    let _ = forecast_at(&fit, target)?;
    let horizon = (target - fit.last_x) / fit.step;
    if !horizon.is_finite() || horizon < 0.0 {
        return Err(ExcelError::Num.into());
    }
    let (_, _, _, _, variance) = residual_metrics(&fit);
    let count = fit.values.len();
    if count < 2 {
        return Err(ExcelError::Num.into());
    }
    let standard_error = (variance * count as f64 / (count - 1) as f64).sqrt();
    let z = special::normal_quantile(1.0 - (1.0 - confidence) / 2.0);
    let radius = z * standard_error * (1.0 + 1.0 / count as f64 + horizon / count as f64).sqrt();
    if radius.is_finite() {
        Ok(Value::Number(radius))
    } else {
        Err(ExcelError::Num.into())
    }
}

fn fn_forecast_ets_seasonality(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let series = parse_series(ctx, args, 0, 1, 2, 3)?;
    let detected = detect_seasonality(ctx, &series.values)?;
    Ok(Value::Number(detected as f64))
}

fn fn_forecast_ets_stat(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let series = parse_series(ctx, args, 0, 1, 4, 5)?;
    let statistic_number = arg_number(ctx, args, 2)?;
    if !statistic_number.is_finite() || statistic_number.fract() != 0.0 {
        return Err(ExcelError::Value.into());
    }
    let Some(statistic) = trunc_i64(statistic_number) else {
        return Err(ExcelError::Value.into());
    };
    if !(1..=8).contains(&statistic) {
        return Err(ExcelError::Num.into());
    }
    let seasonality = parse_seasonality(ctx, args, 3)?;
    let fit = fit_ets(ctx, &series, seasonality)?;
    let (mase, smape, mae, rmse, _) = residual_metrics(&fit);
    let value = match statistic {
        1 => fit.alpha,
        2 => fit.beta,
        3 => fit.gamma,
        4 => mase,
        5 => smape,
        6 => mae,
        7 => rmse,
        8 => fit.step,
        _ => return Err(ExcelError::Num.into()),
    };
    if value.is_finite() {
        Ok(Value::Number(value))
    } else {
        Err(ExcelError::Num.into())
    }
}
