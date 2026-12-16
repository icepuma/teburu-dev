use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, binary_number,
    collect_aggregate_numbers, trunc_i64, unary_number,
};

pub(super) fn fn_fact(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, factorial)
}

pub(super) fn fn_factdouble(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let Some(number) = trunc_i64(number) else {
            return Err(ExcelError::Num);
        };
        if !(0..=300).contains(&number) {
            return Err(ExcelError::Num);
        }
        let mut result = 1.0f64;
        let mut factor = number;
        while factor > 1 {
            result *= factor as f64;
            factor -= 2;
        }
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn combinations(n: f64, k: f64) -> Result<f64, ExcelError> {
    let Some(n) = trunc_i64(n) else {
        return Err(ExcelError::Num);
    };
    let Some(k) = trunc_i64(k) else {
        return Err(ExcelError::Num);
    };
    if n < 0 || k < 0 || k > n {
        return Err(ExcelError::Num);
    }
    let k = k.min(n - k);
    let mut result = 1.0f64;
    for step in 1..=k {
        result = result * (n - k + step) as f64 / step as f64;
        ctx_free_finite(result)?;
    }
    Ok(result)
}

pub(super) fn ctx_free_finite(value: f64) -> Result<(), ExcelError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_combin(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, combinations)
}

pub(super) fn fn_combina(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, |n, k| {
        let Some(n) = trunc_i64(n) else {
            return Err(ExcelError::Num);
        };
        let Some(k) = trunc_i64(k) else {
            return Err(ExcelError::Num);
        };
        if n < 0 || k < 0 {
            return Err(ExcelError::Num);
        }
        if n == 0 {
            return if k == 0 {
                Ok(1.0)
            } else {
                Err(ExcelError::Num)
            };
        }
        let Some(total) = n.checked_add(k).and_then(|value| value.checked_sub(1)) else {
            return Err(ExcelError::Num);
        };
        combinations(total as f64, k as f64)
    })
}

fn permutations(n: f64, k: f64) -> Result<f64, ExcelError> {
    let Some(n) = trunc_i64(n) else {
        return Err(ExcelError::Num);
    };
    let Some(k) = trunc_i64(k) else {
        return Err(ExcelError::Num);
    };
    if n < 0 || k < 0 || k > n {
        return Err(ExcelError::Num);
    }
    let mut result = 1.0f64;
    for step in 0..k {
        result *= (n - step) as f64;
        ctx_free_finite(result)?;
    }
    Ok(result)
}

pub(super) fn fn_permut(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, permutations)
}

pub(super) fn fn_permutationa(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, |n, k| {
        if n < 0.0 || k < 0.0 {
            return Err(ExcelError::Num);
        }
        let result = n.trunc().powf(k.trunc());
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn gcd_pair(mut left: i64, mut right: i64) -> i64 {
    left = left.abs();
    right = right.abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn integer_arguments(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<i64>> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut values = Vec::with_capacity(numbers.len());
    for number in numbers {
        let Some(value) = trunc_i64(number) else {
            return Err(ExcelError::Num.into());
        };
        if value < 0 {
            return Err(ExcelError::Num.into());
        }
        values.push(value);
    }
    Ok(values)
}

pub(super) fn fn_gcd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = integer_arguments(ctx, args)?;
    let result = values.into_iter().fold(0i64, gcd_pair);
    Ok(Value::Number(result as f64))
}

pub(super) fn fn_lcm(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = integer_arguments(ctx, args)?;
    if values.is_empty() {
        return Ok(Value::Number(0.0));
    }
    let mut result: i128 = 1;
    for value in values {
        if value == 0 {
            return Ok(Value::Number(0.0));
        }
        let value = i128::from(value);
        let gcd = i128::from(gcd_pair(result as i64, value as i64)).abs();
        result = result / gcd.max(1) * value;
        if result > 9_007_199_254_740_992i128 {
            return Err(ExcelError::Num.into());
        }
    }
    Ok(Value::Number(result as f64))
}

fn factorial(number: f64) -> Result<f64, ExcelError> {
    let Some(number) = trunc_i64(number) else {
        return Err(ExcelError::Num);
    };
    if !(0..=170).contains(&number) {
        return Err(ExcelError::Num);
    }
    let mut result = 1.0f64;
    for factor in 2..=number {
        result *= factor as f64;
    }
    if result.is_finite() {
        Ok(result)
    } else {
        Err(ExcelError::Num)
    }
}
