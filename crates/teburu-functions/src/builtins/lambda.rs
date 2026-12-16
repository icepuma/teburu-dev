//! Higher-order lambda helper pilot functions: `MAP`, `REDUCE`, `SCAN`,
//! `BYROW`, `BYCOL`, and `MAKEARRAY`.

use teburu_core::value::ExcelError;

use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::{meta, register_native};
use teburu_calc::helpers::{arg_number, arg_value, trunc_i64, value_to_array};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Array;
    register_native(
        registry,
        meta("MAP", 2, None, cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MAP",
        fn_map,
    )?;
    register_native(
        registry,
        meta("REDUCE", 3, Some(3), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "REDUCE",
        fn_reduce,
    )?;
    register_native(
        registry,
        meta("SCAN", 3, Some(3), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SCAN",
        fn_scan,
    )?;
    register_native(
        registry,
        meta("BYROW", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "BYROW",
        fn_byrow,
    )?;
    register_native(
        registry,
        meta("BYCOL", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "BYCOL",
        fn_bycol,
    )?;
    register_native(
        registry,
        meta("MAKEARRAY", 3, Some(3), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MAKEARRAY",
        fn_makearray,
    )?;
    Ok(())
}

fn array_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Array> {
    let value = arg_value(ctx, args, index)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    value_to_array(ctx, &value)
}

fn lambda_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, index)?;
    match value {
        Value::Lambda(_) => Ok(value),
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Value.into()),
    }
}

fn scalar_lambda_result(value: Value) -> FunctionResult<Value> {
    match value {
        Value::Array(_) => Err(ExcelError::Value.into()),
        other => Ok(other),
    }
}

fn fn_map(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 2 {
        return Err(ExcelError::Value.into());
    }
    let lambda_index = args.len() - 1;
    let lambda = lambda_arg(ctx, args, lambda_index)?;
    let mut arrays = Vec::with_capacity(lambda_index);
    for index in 0..lambda_index {
        let array = array_arg(ctx, args, index)?;
        if let Some(first) = arrays.first() {
            let first: &Array = first;
            if first.rows() != array.rows() || first.cols() != array.cols() {
                return Err(ExcelError::Value.into());
            }
        }
        arrays.push(array);
    }
    let Some(first) = arrays.first() else {
        return Err(ExcelError::Value.into());
    };
    let rows = first.rows();
    let cols = first.cols();
    let mut results = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut call_args = Vec::with_capacity(arrays.len());
            for array in &arrays {
                let Some(cell) = array.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                call_args.push(cell.clone());
            }
            let result = ctx.call_lambda(&lambda, call_args)?;
            results.push(scalar_lambda_result(result)?);
        }
    }
    let array = ctx.make_array(rows, cols, results)?;
    Ok(Value::Array(array))
}

fn fn_reduce(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut accumulator = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = accumulator {
        return Err(error.into());
    }
    let array = array_arg(ctx, args, 1)?;
    let lambda = lambda_arg(ctx, args, 2)?;
    for row in 0..array.rows() {
        for col in 0..array.cols() {
            ctx.consume_fuel(1)?;
            let Some(cell) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            accumulator = ctx.call_lambda(&lambda, vec![accumulator, cell.clone()])?;
        }
    }
    Ok(accumulator)
}

fn fn_scan(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut accumulator = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = accumulator {
        return Err(error.into());
    }
    let array = array_arg(ctx, args, 1)?;
    let lambda = lambda_arg(ctx, args, 2)?;
    let mut results = Vec::with_capacity(array.len());
    for row in 0..array.rows() {
        for col in 0..array.cols() {
            ctx.consume_fuel(1)?;
            let Some(cell) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            accumulator = ctx.call_lambda(&lambda, vec![accumulator, cell.clone()])?;
            results.push(accumulator.clone());
        }
    }
    let result = ctx.make_array(array.rows(), array.cols(), results)?;
    Ok(Value::Array(result))
}

fn fn_byrow(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let lambda = lambda_arg(ctx, args, 1)?;
    let rows = array.rows();
    let cols = array.cols();
    let mut results = Vec::with_capacity(rows);
    for row in 0..rows {
        ctx.consume_fuel(1)?;
        let Some(row_values) = array.row(row) else {
            return Err(ExcelError::Value.into());
        };
        let row_array = ctx.make_array(1, cols, row_values.to_vec())?;
        let result = ctx.call_lambda(&lambda, vec![Value::Array(row_array)])?;
        results.push(scalar_lambda_result(result)?);
    }
    let result = ctx.make_array(rows, 1, results)?;
    Ok(Value::Array(result))
}

fn fn_bycol(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let lambda = lambda_arg(ctx, args, 1)?;
    let rows = array.rows();
    let cols = array.cols();
    let mut results = Vec::with_capacity(cols);
    for col in 0..cols {
        ctx.consume_fuel(1)?;
        let mut column = Vec::with_capacity(rows);
        for row in 0..rows {
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            column.push(value.clone());
        }
        let column_array = ctx.make_array(rows, 1, column)?;
        let result = ctx.call_lambda(&lambda, vec![Value::Array(column_array)])?;
        results.push(scalar_lambda_result(result)?);
    }
    let result = ctx.make_array(1, cols, results)?;
    Ok(Value::Array(result))
}

fn fn_makearray(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let rows_number = arg_number(ctx, args, 0)?;
    let cols_number = arg_number(ctx, args, 1)?;
    let Some(rows) = trunc_i64(rows_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(cols) = trunc_i64(cols_number) else {
        return Err(ExcelError::Value.into());
    };
    if rows < 1 || cols < 1 {
        return Err(ExcelError::Value.into());
    }
    let rows = usize::try_from(rows).map_err(|_| ExcelError::Value)?;
    let cols = usize::try_from(cols).map_err(|_| ExcelError::Value)?;
    let cells = (rows as u64).saturating_mul(cols as u64);
    if cells > ctx.max_array_cells() {
        return Err(FunctionError::Eval(EvalError::ArrayLimitExceeded {
            cells,
            limit: ctx.max_array_cells(),
        }));
    }
    let lambda = lambda_arg(ctx, args, 2)?;
    let mut results = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 1..=rows {
        for col in 1..=cols {
            ctx.consume_fuel(1)?;
            let result = ctx.call_lambda(
                &lambda,
                vec![Value::Number(row as f64), Value::Number(col as f64)],
            )?;
            results.push(scalar_lambda_result(result)?);
        }
    }
    let array = ctx.make_array(rows, cols, results)?;
    Ok(Value::Array(array))
}
