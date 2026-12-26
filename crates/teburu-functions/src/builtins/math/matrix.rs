use super::{
    CallArg, EvalError, ExcelError, FunctionContext, FunctionError, FunctionResult, Value,
    arg_number, arg_raw, trunc_i64, value_to_array,
};
use crate::builtins::MAX_MATRIX_DIM;

fn matrix_dimension_exceeded() -> FunctionError {
    FunctionError::Eval(EvalError::ResourceLimitExceeded {
        resource: "matrix_dimension",
        limit: MAX_MATRIX_DIM as u64,
    })
}

fn matrix_from_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<(usize, usize, Vec<Vec<f64>>)> {
    matrix_from_arg_checked(ctx, args, index, true)
}

fn matrix_from_arg_checked(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    enforce_dim: bool,
) -> FunctionResult<(usize, usize, Vec<Vec<f64>>)> {
    let raw = arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let array = value_to_array(ctx, &raw)?;
    let rows = array.rows();
    let cols = array.cols();
    if enforce_dim && (rows > MAX_MATRIX_DIM || cols > MAX_MATRIX_DIM) {
        return Err(matrix_dimension_exceeded());
    }
    let mut matrix = Vec::with_capacity(rows);
    for row_index in 0..rows {
        let mut row = Vec::with_capacity(cols);
        for col_index in 0..cols {
            let Some(value) = array.get(row_index, col_index) else {
                return Err(ExcelError::Value.into());
            };
            match value {
                Value::Number(number) => {
                    if !number.is_finite() {
                        return Err(ExcelError::Num.into());
                    }
                    row.push(*number);
                }
                Value::Error(error) => return Err((*error).into()),
                _ => return Err(ExcelError::Value.into()),
            }
        }
        matrix.push(row);
    }
    Ok((rows, cols, matrix))
}

fn consume_matrix_fuel(ctx: &mut dyn FunctionContext, operations: usize) -> FunctionResult<()> {
    let steps = u64::try_from(operations.max(1)).unwrap_or(u64::MAX);
    ctx.consume_fuel(steps)?;
    Ok(())
}

#[expect(
    clippy::needless_range_loop,
    reason = "index loop keeps row/column coordinates explicit"
)]
pub(super) fn fn_mdeterm(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (rows, cols, mut matrix) = matrix_from_arg(ctx, args, 0)?;
    if rows != cols {
        return Err(ExcelError::Value.into());
    }
    let n = rows;
    consume_matrix_fuel(ctx, n.saturating_mul(n).saturating_mul(n))?;
    let mut determinant = 1.0;
    let mut sign = 1.0;
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = matrix[col][col].abs();
        for row in (col + 1)..n {
            let candidate = matrix[row][col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if pivot_abs == 0.0 {
            return Ok(Value::Number(0.0));
        }
        if pivot_row != col {
            matrix.swap(col, pivot_row);
            sign = -sign;
        }
        let pivot = matrix[col][col];
        determinant *= pivot;
        for row in (col + 1)..n {
            let factor = matrix[row][col] / pivot;
            for inner in (col + 1)..n {
                matrix[row][inner] -= factor * matrix[col][inner];
            }
        }
    }
    let result = determinant * sign;
    if result.is_finite() {
        Ok(Value::Number(result))
    } else {
        Ok(Value::Error(ExcelError::Num))
    }
}

#[expect(
    clippy::needless_range_loop,
    reason = "index loop keeps row/column coordinates explicit"
)]
pub(super) fn fn_minverse(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (rows, cols, matrix) = matrix_from_arg(ctx, args, 0)?;
    if rows != cols {
        return Err(ExcelError::Value.into());
    }
    let n = rows;
    consume_matrix_fuel(ctx, n.saturating_mul(n).saturating_mul(n))?;
    let mut augmented = vec![vec![0.0f64; n.saturating_mul(2)]; n];
    for row in 0..n {
        for col in 0..n {
            augmented[row][col] = matrix[row][col];
        }
        augmented[row][n + row] = 1.0;
    }
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = augmented[col][col].abs();
        for row in (col + 1)..n {
            let candidate = augmented[row][col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if pivot_abs <= 1e-14 {
            return Err(ExcelError::Num.into());
        }
        if pivot_row != col {
            augmented.swap(col, pivot_row);
        }
        let pivot = augmented[col][col];
        for value in &mut augmented[col] {
            *value /= pivot;
        }
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = augmented[row][col];
            if factor == 0.0 {
                continue;
            }
            for inner in 0..augmented[row].len() {
                augmented[row][inner] -= factor * augmented[col][inner];
            }
        }
    }
    let mut values = Vec::with_capacity(n.saturating_mul(n));
    for row in 0..n {
        for col in 0..n {
            let value = augmented[row][n + col];
            if !value.is_finite() {
                return Err(ExcelError::Num.into());
            }
            values.push(Value::Number(value));
        }
    }
    let result = ctx.make_array(n, n, values)?;
    Ok(Value::Array(result))
}

#[expect(
    clippy::needless_range_loop,
    reason = "index loop keeps row/column coordinates explicit"
)]
pub(super) fn fn_mmult(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    const MAX_MMULT_OPS: usize = 4_000_000;
    let (rows_a, cols_a, a) = matrix_from_arg_checked(ctx, args, 0, false)?;
    let (rows_b, cols_b, b) = matrix_from_arg_checked(ctx, args, 1, false)?;
    if cols_a != rows_b {
        return Err(ExcelError::Value.into());
    }
    let out_cells = (rows_a as u64).saturating_mul(cols_b as u64);
    if out_cells > ctx.max_array_cells() {
        return Err(EvalError::ArrayLimitExceeded {
            cells: out_cells,
            limit: ctx.max_array_cells(),
        }
        .into());
    }
    let ops = rows_a.saturating_mul(cols_a).saturating_mul(cols_b);
    if ops > MAX_MMULT_OPS {
        return Err(FunctionError::Eval(EvalError::ResourceLimitExceeded {
            resource: "matrix_ops",
            limit: MAX_MMULT_OPS as u64,
        }));
    }
    consume_matrix_fuel(ctx, ops)?;
    let mut values = Vec::with_capacity(rows_a.saturating_mul(cols_b));
    for row in 0..rows_a {
        for col in 0..cols_b {
            let mut total = 0.0;
            for inner in 0..cols_a {
                total += a[row][inner] * b[inner][col];
            }
            if !total.is_finite() {
                return Err(ExcelError::Num.into());
            }
            values.push(Value::Number(total));
        }
    }
    let result = ctx.make_array(rows_a, cols_b, values)?;
    Ok(Value::Array(result))
}

pub(super) fn fn_munit(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let number = arg_number(ctx, args, 0)?;
    let Some(dimension) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if dimension < 1 {
        return Err(ExcelError::Value.into());
    }
    let dimension = usize::try_from(dimension).map_err(|_| ExcelError::Value)?;
    if dimension > MAX_MATRIX_DIM {
        return Err(matrix_dimension_exceeded());
    }
    consume_matrix_fuel(ctx, dimension.saturating_mul(dimension))?;
    let mut values = Vec::with_capacity(dimension.saturating_mul(dimension));
    for row in 0..dimension {
        for col in 0..dimension {
            values.push(Value::Number(if row == col { 1.0 } else { 0.0 }));
        }
    }
    let result = ctx.make_array(dimension, dimension, values)?;
    Ok(Value::Array(result))
}
