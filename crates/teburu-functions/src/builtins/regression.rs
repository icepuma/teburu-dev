//! M6-11 regression, forecasting, and correlation helpers.
//!
//! Simple and multiple linear regression are solved with deterministic
//! Gauss-Jordan/partial-pivoting normal equations. `LINEST`/`LOGEST` support
//! the `stats` output layout (five rows), `TREND`/`GROWTH` predict from new
//! x-values, and `SLOPE`/`INTERCEPT`/`RSQ`/`STEYX` cover the classic
//! single-predictor formulas. Paired observations with non-numeric or error
//! cells follow the documented numeric-pair rules; errors propagate.

use teburu_core::value::ExcelError;

use teburu_calc::error::{EvalError, FunctionResult};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::math::MAX_MATRIX_DIM;
use super::stat_helpers::{array_arg, finite_or_num};
use super::{meta, register_native};
use teburu_calc::helpers::{arg_bool_or, arg_value, is_missing_slot, value_to_array};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Statistical;
    let array_stat = |name: &'static str, min: usize, max: Option<usize>| {
        meta(name, min, max, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware)
    };
    register_native(
        registry,
        meta("FORECAST.LINEAR", 3, Some(3), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "FORECAST.LINEAR",
        fn_forecast,
    )?;
    register_native(
        registry,
        meta("FORECAST", 3, Some(3), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "FORECAST",
        fn_forecast,
    )?;
    register_native(registry, array_stat("SLOPE", 2, Some(2)), "SLOPE", fn_slope)?;
    register_native(
        registry,
        array_stat("INTERCEPT", 2, Some(2)),
        "INTERCEPT",
        fn_intercept,
    )?;
    register_native(registry, array_stat("RSQ", 2, Some(2)), "RSQ", fn_rsq)?;
    register_native(registry, array_stat("STEYX", 2, Some(2)), "STEYX", fn_steyx)?;
    register_native(registry, array_stat("TREND", 1, Some(4)), "TREND", fn_trend)?;
    register_native(
        registry,
        array_stat("GROWTH", 1, Some(4)),
        "GROWTH",
        fn_growth,
    )?;
    register_native(
        registry,
        array_stat("LINEST", 1, Some(4)),
        "LINEST",
        fn_linest,
    )?;
    register_native(
        registry,
        array_stat("LOGEST", 1, Some(4)),
        "LOGEST",
        fn_logest,
    )?;
    Ok(())
}

struct FitData {
    y: Vec<f64>,
    xs: Vec<Vec<f64>>,
    n: usize,
    p: usize,
    y_rows: usize,
    y_cols: usize,
    y_row_oriented: bool,
}

fn extract_y_array(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<(Array, bool)> {
    let array = array_arg(ctx, args, index)?;
    if array.rows() > 1 && array.cols() > 1 {
        return Err(ExcelError::Value.into());
    }
    let row_oriented = array.rows() == 1 && array.cols() > 1;
    Ok((array, row_oriented))
}

fn extract_fit_data(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    y_index: usize,
    x_index: usize,
    allow_omitted_x: bool,
) -> FunctionResult<FitData> {
    let (y_array, y_row_oriented) = extract_y_array(ctx, args, y_index)?;
    let y_rows = y_array.rows();
    let y_cols = y_array.cols();
    let y_cells = y_rows.saturating_mul(y_cols);
    let x_present = if x_index >= args.len() || is_missing_slot(args, x_index) {
        if !allow_omitted_x {
            return Err(ExcelError::Value.into());
        }
        false
    } else {
        true
    };
    let mut predictor_values: Vec<Vec<Value>>;
    let mut p = 1usize;
    if x_present {
        let x_array = array_arg(ctx, args, x_index)?;
        if x_array.rows() <= 1 || x_array.cols() <= 1 {
            if x_array.len() != y_cells {
                return Err(ExcelError::Na.into());
            }
            ctx.consume_fuel(y_cells as u64)?;
            predictor_values = vec![x_array.values().to_vec()];
        } else if x_array.rows() == y_cells {
            p = x_array.cols();
            if p > MAX_MATRIX_DIM {
                return Err(EvalError::ResourceLimitExceeded {
                    resource: "matrix_dimension",
                    limit: MAX_MATRIX_DIM as u64,
                }
                .into());
            }
            ctx.consume_fuel((y_cells as u64).saturating_mul(p as u64))?;
            predictor_values = Vec::with_capacity(p);
            for col in 0..p {
                let mut column = Vec::with_capacity(y_cells);
                for row in 0..y_cells {
                    let Some(value) = x_array.get(row, col) else {
                        return Err(ExcelError::Value.into());
                    };
                    column.push(value.clone());
                }
                predictor_values.push(column);
            }
        } else if x_array.cols() == y_cells {
            p = x_array.rows();
            if p > MAX_MATRIX_DIM {
                return Err(EvalError::ResourceLimitExceeded {
                    resource: "matrix_dimension",
                    limit: MAX_MATRIX_DIM as u64,
                }
                .into());
            }
            ctx.consume_fuel((y_cells as u64).saturating_mul(p as u64))?;
            predictor_values = Vec::with_capacity(p);
            for row in 0..p {
                let mut row_values = Vec::with_capacity(y_cells);
                for col in 0..y_cells {
                    let Some(value) = x_array.get(row, col) else {
                        return Err(ExcelError::Value.into());
                    };
                    row_values.push(value.clone());
                }
                predictor_values.push(row_values);
            }
        } else {
            return Err(ExcelError::Na.into());
        }
    } else {
        predictor_values = vec![
            (1..=y_cells)
                .map(|value| Value::Number(value as f64))
                .collect(),
        ];
        p = 1;
    }
    let mut y = Vec::new();
    let mut xs: Vec<Vec<f64>> = (0..p).map(|_| Vec::new()).collect();
    for cell_index in 0..y_cells {
        let y_value = y_array
            .values()
            .get(cell_index)
            .cloned()
            .unwrap_or(Value::Empty);
        if let Value::Error(error) = y_value {
            return Err(error.into());
        }
        let mut numeric = true;
        let mut x_row = Vec::with_capacity(p);
        for column in &predictor_values {
            let Some(value) = column.get(cell_index) else {
                return Err(ExcelError::Value.into());
            };
            match value {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) if number.is_finite() => x_row.push(*number),
                _ => {
                    numeric = false;
                    break;
                }
            }
        }
        if !numeric {
            continue;
        }
        match y_value {
            Value::Number(number) if number.is_finite() => y.push(number),
            Value::Number(_) => return Err(ExcelError::Num.into()),
            _ => continue,
        }
        for (index, value) in x_row.into_iter().enumerate() {
            xs[index].push(value);
        }
    }
    let n = y.len();
    Ok(FitData {
        y,
        xs,
        n,
        p,
        y_rows,
        y_cols,
        y_row_oriented,
    })
}

struct RegressionFit {
    intercept: f64,
    slopes: Vec<f64>,
    inverse: Vec<Vec<f64>>,
    xtx_inverse_offset: usize,
    p: usize,
    sse: f64,
    ssr: f64,
    r_squared: f64,
    se_y: Option<f64>,
}

fn invert_matrix(matrix: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let n = matrix.len();
    if n == 0 || matrix.iter().any(|row| row.len() != n) {
        return None;
    }
    let mut augmented: Vec<Vec<f64>> = Vec::with_capacity(n);
    let mut scale = 0.0_f64;
    for (row_index, row) in matrix.iter().enumerate() {
        scale = scale.max(row.iter().fold(0.0_f64, |max, value| max.max(value.abs())));
        let mut combined = Vec::with_capacity(2 * n);
        combined.extend_from_slice(row);
        for col in 0..n {
            combined.push(if row_index == col { 1.0 } else { 0.0 });
        }
        augmented.push(combined);
    }
    let threshold = 1e-13 * scale.max(1.0);
    for pivot_col in 0..n {
        let mut pivot_row = pivot_col;
        let mut pivot_abs = augmented[pivot_col][pivot_col].abs();
        for (row, values) in augmented.iter().enumerate().skip(pivot_col + 1) {
            let candidate = values[pivot_col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs <= threshold {
            return None;
        }
        if pivot_row != pivot_col {
            augmented.swap(pivot_row, pivot_col);
        }
        let pivot = augmented[pivot_col][pivot_col];
        for value in &mut augmented[pivot_col] {
            *value /= pivot;
        }
        for row in 0..n {
            if row == pivot_col {
                continue;
            }
            let factor = augmented[row][pivot_col];
            if factor == 0.0 {
                continue;
            }
            for col in 0..2 * n {
                augmented[row][col] -= factor * augmented[pivot_col][col];
            }
        }
    }
    let mut inverse = Vec::with_capacity(n);
    for row in augmented {
        let tail = &row[n..];
        if tail.iter().any(|value| !value.is_finite()) {
            return None;
        }
        inverse.push(tail.to_vec());
    }
    Some(inverse)
}

fn fit_regression(
    ctx: &mut dyn FunctionContext,
    data: &FitData,
    include_intercept: bool,
) -> FunctionResult<RegressionFit> {
    let p = data.p;
    let n = data.n;
    let k = p + usize::from(include_intercept);
    if k > MAX_MATRIX_DIM {
        return Err(EvalError::ResourceLimitExceeded {
            resource: "matrix_dimension",
            limit: MAX_MATRIX_DIM as u64,
        }
        .into());
    }
    if n == 0 || n < k {
        return Err(ExcelError::Div0.into());
    }
    let n_u64 = n as u64;
    let k_u64 = k as u64;
    let k2 = k_u64.saturating_mul(k_u64);
    let fuel = n_u64
        .saturating_mul(k2)
        .saturating_add(k2.saturating_mul(k_u64));
    ctx.consume_fuel(fuel)?;
    let mut xtx = vec![vec![0.0_f64; k]; k];
    let mut xty = vec![0.0_f64; k];
    for observation in 0..n {
        let mut design = Vec::with_capacity(k);
        if include_intercept {
            design.push(1.0);
        }
        for predictor in &data.xs {
            design.push(predictor[observation]);
        }
        for row in 0..k {
            xty[row] += design[row] * data.y[observation];
            for col in 0..k {
                xtx[row][col] += design[row] * design[col];
            }
        }
    }
    let inverse = invert_matrix(&xtx).ok_or(ExcelError::Num)?;
    let mut coefficients = vec![0.0_f64; k];
    for row in 0..k {
        let mut total = 0.0;
        for col in 0..k {
            total += inverse[row][col] * xty[col];
        }
        if !total.is_finite() {
            return Err(ExcelError::Num.into());
        }
        coefficients[row] = total;
    }
    let (intercept, slopes, offset) = if include_intercept {
        (coefficients[0], coefficients[1..].to_vec(), 1)
    } else {
        (0.0, coefficients.clone(), 0)
    };
    let mean_y = data.y.iter().sum::<f64>() / n as f64;
    let mut sse = 0.0;
    let mut ssr = 0.0;
    for observation in 0..n {
        let mut predicted = intercept;
        for predictor in 0..p {
            predicted += slopes[predictor] * data.xs[predictor][observation];
        }
        let residual = data.y[observation] - predicted;
        sse += residual * residual;
        let centered = if include_intercept {
            predicted - mean_y
        } else {
            predicted
        };
        ssr += centered * centered;
    }
    let total = ssr + sse;
    let r_squared = if total > 0.0 { ssr / total } else { 1.0 };
    let df = n as f64 - k as f64;
    let se_y = if df > 0.0 {
        let variance = sse / df;
        if variance.is_finite() {
            Some(variance.sqrt())
        } else {
            None
        }
    } else {
        None
    };
    Ok(RegressionFit {
        intercept,
        slopes,
        inverse,
        xtx_inverse_offset: offset,
        p,
        sse,
        ssr,
        r_squared,
        se_y,
    })
}

fn predict_linear(fit: &RegressionFit, predictors: &[f64]) -> Result<f64, ExcelError> {
    if predictors.len() != fit.p {
        return Err(ExcelError::Na);
    }
    let mut value = fit.intercept;
    for (slope, x) in fit.slopes.iter().zip(predictors) {
        value += slope * x;
    }
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn predict_growth(fit: &RegressionFit, predictors: &[f64]) -> Result<f64, ExcelError> {
    let value = predict_linear(fit, predictors)?.exp();
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn ensure_x_variation(data: &FitData) -> Result<(), ExcelError> {
    if data.p == 0 || data.n < 2 {
        return Err(ExcelError::Div0);
    }
    let mean = data.xs[0].iter().sum::<f64>() / data.n as f64;
    let sum_squares: f64 = data.xs[0]
        .iter()
        .map(|value| {
            let difference = value - mean;
            difference * difference
        })
        .sum();
    if !sum_squares.is_finite() || sum_squares <= 0.0 {
        return Err(ExcelError::Div0);
    }
    Ok(())
}

fn linear_fit_simple_at(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    y_index: usize,
    x_index: usize,
) -> FunctionResult<(FitData, RegressionFit)> {
    let data = extract_fit_data(ctx, args, y_index, x_index, false)?;
    if data.n < 2 || data.p != 1 {
        return Err(ExcelError::Div0.into());
    }
    ensure_x_variation(&data)?;
    let fit = fit_regression(ctx, &data, true)?;
    Ok((data, fit))
}

fn fn_slope(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (_, fit) = linear_fit_simple_at(ctx, args, 0, 1)?;
    finite_or_num(fit.slopes[0])
}

fn fn_intercept(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (_, fit) = linear_fit_simple_at(ctx, args, 0, 1)?;
    finite_or_num(fit.intercept)
}

fn fn_rsq(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let data = extract_fit_data(ctx, args, 0, 1, false)?;
    // A rounded mean can differ from every entry of a constant series.
    let constant = |values: &[f64]| values.windows(2).all(|pair| pair[0] == pair[1]);
    if data.p != 1 || constant(&data.y) || constant(&data.xs[0]) {
        return Err(ExcelError::Div0.into());
    }
    ensure_x_variation(&data)?;
    let fit = fit_regression(ctx, &data, true)?;
    finite_or_num(fit.r_squared)
}

fn fn_steyx(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let data = extract_fit_data(ctx, args, 0, 1, false)?;
    if data.n < 3 || data.p != 1 {
        return Err(ExcelError::Div0.into());
    }
    ensure_x_variation(&data)?;
    let fit = fit_regression(ctx, &data, true)?;
    let Some(se) = fit.se_y else {
        return Err(ExcelError::Div0.into());
    };
    finite_or_num(se)
}

fn fn_forecast(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x_raw = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = x_raw {
        return Err(error.into());
    }
    let (_, fit) = linear_fit_simple_at(ctx, args, 1, 2)?;
    let predict_value = |x: f64| -> FunctionResult<Value> {
        if !x.is_finite() {
            return Err(ExcelError::Num.into());
        }
        let predicted = fit.intercept + fit.slopes[0] * x;
        finite_or_num(predicted)
    };
    match x_raw {
        Value::Array(array) => {
            let mut values = Vec::with_capacity(array.len());
            for value in array.values() {
                match value {
                    Value::Error(error) => return Err((*error).into()),
                    Value::Number(number) => values.push(predict_value(*number)?),
                    _ => return Err(ExcelError::Value.into()),
                }
            }
            let result = ctx.make_array(array.rows(), array.cols(), values)?;
            Ok(Value::Array(result))
        }
        Value::Number(number) => predict_value(number),
        _ => Err(ExcelError::Value.into()),
    }
}

fn predict_values(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    data: &FitData,
    fit: &RegressionFit,
    new_x_index: usize,
    growth: bool,
) -> FunctionResult<Array> {
    let predictor = |values: &[f64]| -> Result<f64, ExcelError> {
        if growth {
            predict_growth(fit, values)
        } else {
            predict_linear(fit, values)
        }
    };
    if is_missing_slot(args, new_x_index) {
        let mut predictions = Vec::with_capacity(data.n);
        for observation in 0..data.n {
            let row: Vec<f64> = (0..data.p)
                .map(|index| data.xs[index][observation])
                .collect();
            predictions.push(Value::Number(predictor(&row)?));
        }
        let (rows, cols) = if data.y_row_oriented {
            (1, predictions.len())
        } else {
            (predictions.len(), 1)
        };
        return Ok(ctx.make_array(rows, cols, predictions)?);
    }
    let raw = teburu_calc::helpers::arg_raw(ctx, args, new_x_index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let new_array = value_to_array(ctx, &raw)?;
    if data.p == 1 {
        let mut predictions = Vec::with_capacity(new_array.len());
        for value in new_array.values() {
            match value {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => predictions.push(Value::Number(predictor(&[*number])?)),
                _ => return Err(ExcelError::Value.into()),
            }
        }
        return Ok(ctx.make_array(new_array.rows(), new_array.cols(), predictions)?);
    }
    // Multiple predictors: rows are observations, columns are predictors.
    let rows = new_array.rows();
    let cols = new_array.cols();
    if cols != data.p && rows == data.p && cols == 1 {
        // Single observation supplied as a column vector of predictors.
        let mut row = Vec::with_capacity(data.p);
        for index in 0..data.p {
            let Some(value) = new_array.get(index, 0) else {
                return Err(ExcelError::Value.into());
            };
            match value {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => row.push(*number),
                _ => return Err(ExcelError::Value.into()),
            }
        }
        let predicted = predictor(&row)?;
        return Ok(ctx.make_array(1, 1, vec![Value::Number(predicted)])?);
    }
    if cols != data.p {
        return Err(ExcelError::Na.into());
    }
    let mut predictions = Vec::with_capacity(rows);
    for row in 0..rows {
        let mut values = Vec::with_capacity(data.p);
        for col in 0..cols {
            let Some(value) = new_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match value {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => values.push(*number),
                _ => return Err(ExcelError::Value.into()),
            }
        }
        predictions.push(Value::Number(predictor(&values)?));
    }
    Ok(ctx.make_array(rows, 1, predictions)?)
}

fn trend_or_growth(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    growth: bool,
) -> FunctionResult<Value> {
    let data = extract_fit_data(ctx, args, 0, 1, true)?;
    if data.n == 0 {
        return Err(ExcelError::Div0.into());
    }
    let include_intercept = if is_missing_slot(args, 3) {
        true
    } else {
        arg_bool_or(ctx, args, 3, true)?
    };
    let fit_data = if growth {
        let mut log_y = Vec::with_capacity(data.n);
        for value in &data.y {
            if *value <= 0.0 {
                return Err(ExcelError::Num.into());
            }
            log_y.push(value.ln());
        }
        FitData {
            y: log_y,
            xs: data.xs.clone(),
            n: data.n,
            p: data.p,
            y_rows: data.y_rows,
            y_cols: data.y_cols,
            y_row_oriented: data.y_row_oriented,
        }
    } else {
        FitData {
            y: data.y.clone(),
            xs: data.xs.clone(),
            n: data.n,
            p: data.p,
            y_rows: data.y_rows,
            y_cols: data.y_cols,
            y_row_oriented: data.y_row_oriented,
        }
    };
    let fit = fit_regression(ctx, &fit_data, include_intercept)?;
    let new_x_index = 2;
    let result = predict_values(ctx, args, &data, &fit, new_x_index, growth)?;
    Ok(Value::Array(result))
}

fn fn_trend(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    trend_or_growth(ctx, args, false)
}

fn fn_growth(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    trend_or_growth(ctx, args, true)
}

fn linest_or_logest(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    growth: bool,
) -> FunctionResult<Value> {
    let data = extract_fit_data(ctx, args, 0, 1, true)?;
    if data.n == 0 {
        return Err(ExcelError::Div0.into());
    }
    let include_intercept = if is_missing_slot(args, 2) {
        true
    } else {
        arg_bool_or(ctx, args, 2, true)?
    };
    let stats = if is_missing_slot(args, 3) {
        false
    } else {
        arg_bool_or(ctx, args, 3, false)?
    };
    let fit_data = if growth {
        let mut log_y = Vec::with_capacity(data.n);
        for value in &data.y {
            if *value <= 0.0 {
                return Err(ExcelError::Num.into());
            }
            log_y.push(value.ln());
        }
        FitData {
            y: log_y,
            xs: data.xs.clone(),
            n: data.n,
            p: data.p,
            y_rows: data.y_rows,
            y_cols: data.y_cols,
            y_row_oriented: data.y_row_oriented,
        }
    } else {
        FitData {
            y: data.y.clone(),
            xs: data.xs.clone(),
            n: data.n,
            p: data.p,
            y_rows: data.y_rows,
            y_cols: data.y_cols,
            y_row_oriented: data.y_row_oriented,
        }
    };
    let fit = fit_regression(ctx, &fit_data, include_intercept)?;
    let k = fit.p + 1;
    let transform = |value: f64| -> f64 {
        if growth {
            if value.is_finite() {
                value.exp()
            } else {
                f64::NAN
            }
        } else {
            value
        }
    };
    let mut coefficient_row = Vec::with_capacity(k);
    for slope in fit.slopes.iter().rev() {
        coefficient_row.push(Value::Number(transform(*slope)));
    }
    let intercept_value = if include_intercept {
        transform(fit.intercept)
    } else if growth {
        1.0
    } else {
        0.0
    };
    if !intercept_value.is_finite()
        || coefficient_row
            .iter()
            .any(|value| !matches!(value, Value::Number(number) if number.is_finite()))
    {
        return Err(ExcelError::Num.into());
    }
    coefficient_row.push(Value::Number(intercept_value));
    if !stats {
        let array = ctx.make_array(1, k, coefficient_row)?;
        return Ok(Value::Array(array));
    }
    let df = data.n as i64 - (fit.p as i64 + i64::from(include_intercept));
    if df <= 0 {
        return Err(ExcelError::Num.into());
    }
    let sse = fit.sse;
    let variance_estimate = sse / df as f64;
    if !variance_estimate.is_finite() || variance_estimate < 0.0 {
        return Err(ExcelError::Num.into());
    }
    let standard_error = |parameter_index_in_coefficients: usize| -> Value {
        // coefficient_row is reversed predictors then intercept. For predictor
        // output index j (0 = last predictor), internal design column is
        // offset + (p - 1 - j).
        let internal = if parameter_index_in_coefficients < fit.p {
            fit.xtx_inverse_offset + (fit.p - 1 - parameter_index_in_coefficients)
        } else {
            0
        };
        let allowed = if parameter_index_in_coefficients < fit.p {
            true
        } else {
            include_intercept
        };
        if !allowed {
            return Value::Error(ExcelError::Na);
        }
        let diagonal = fit
            .inverse
            .get(internal)
            .and_then(|row| row.get(internal))
            .copied()
            .unwrap_or(0.0)
            .max(0.0);
        let se = (variance_estimate * diagonal).sqrt();
        if se.is_finite() {
            Value::Number(se)
        } else {
            Value::Error(ExcelError::Num)
        }
    };
    let mut se_row = Vec::with_capacity(k);
    for index in 0..fit.p {
        se_row.push(standard_error(index));
    }
    se_row.push(standard_error(fit.p));
    let finite_value_or_num = |value: f64| {
        if value.is_finite() {
            Value::Number(value)
        } else {
            Value::Error(ExcelError::Num)
        }
    };
    let mut row3 = vec![Value::Error(ExcelError::Na); k];
    if k > 0 {
        row3[0] = finite_value_or_num(fit.r_squared);
    }
    if k > 1 {
        row3[1] = fit.se_y.map_or(Value::Error(ExcelError::Na), Value::Number);
    }
    let f_statistic = if fit.sse > 0.0 && fit.p > 0 {
        let numerator = fit.ssr / fit.p as f64;
        let denominator = fit.sse / df as f64;
        if denominator > 0.0 {
            finite_value_or_num(numerator / denominator)
        } else {
            Value::Error(ExcelError::Num)
        }
    } else {
        Value::Error(ExcelError::Num)
    };
    let mut row4 = vec![Value::Error(ExcelError::Na); k];
    if k > 0 {
        row4[0] = f_statistic;
    }
    if k > 1 {
        row4[1] = Value::Number(df as f64);
    }
    let mut row5 = vec![Value::Error(ExcelError::Na); k];
    if k > 0 {
        row5[0] = finite_value_or_num(fit.ssr);
    }
    if k > 1 {
        row5[1] = finite_value_or_num(fit.sse);
    }
    let mut values = Vec::with_capacity(5 * k);
    values.extend(coefficient_row);
    values.extend(se_row);
    values.extend(row3);
    values.extend(row4);
    values.extend(row5);
    let array = ctx.make_array(5, k, values)?;
    Ok(Value::Array(array))
}

fn fn_linest(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    linest_or_logest(ctx, args, false)
}

fn fn_logest(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    linest_or_logest(ctx, args, true)
}
