//! Function-authoring helpers shared by built-in and custom functions.
//!
//! These helpers implement the common boilerplate required by the function ABI:
//! argument evaluation/dereferencing, coercion to number/text/bool, array
//! lifting, bounded array materialization, sparse reference iteration, and
//! lambda invocation through [`crate::registry::FunctionContext`].
//!
//! # Template
//!
//! A custom function registers metadata and a closure (or a type implementing
//! [`crate::registry::Function`]) that receives [`crate::registry::CallArg`]
//! values:
//!
//! ```
//! use teburu_calc::coerce::coerce_to_number;
//! use teburu_calc::helpers::arg_value;
//! use teburu_calc::registry::{
//!     CallArg, FunctionCategory, FunctionMetadata,
//! };
//! use teburu_calc::value::Value;
//! use teburu_calc::FunctionRegistry;
//!
//! let mut registry = FunctionRegistry::new();
//! let metadata = FunctionMetadata::new("MYDOUBLE", 1, Some(1), FunctionCategory::UserDefined);
//! registry
//!     .register_closure(metadata, |ctx, args: &[CallArg<'_>]| {
//!         let value = arg_value(ctx, args, 0)?;
//!         let locale = ctx.locale().clone();
//!         let number = coerce_to_number(&value, &locale)?;
//!         Ok(Value::Number(number * 2.0))
//!     })
//!     .expect("unique metadata");
//! assert!(registry.contains("mydouble"));
//! ```
//!
//! Arity is validated by the evaluator from [`crate::registry::FunctionMetadata`]
//! before the function body runs (wrong arity yields `#VALUE!` and a
//! `TB-CALC-FUNCTION-ARITY` diagnostic). Function metadata declares
//! [`crate::registry::ArgMode`] so lazy functions receive [`CallArg::Lazy`]
//! expressions and can call [`FunctionContext::evaluate`] only for the branches
//! they need.

use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::value::ExcelError;

use crate::coerce::{coerce_to_bool, coerce_to_number, coerce_to_text};
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::registry::{CallArg, FunctionContext};
use crate::value::{Array, Reference, Value};

/// Returns the eagerly evaluated, dereferenced argument value at `index`.
///
/// Absent indices evaluate to [`Value::Missing`].
///
/// # Errors
///
/// Returns [`FunctionError::Eval`] if evaluation exhausts a resource limit.
pub fn arg_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Value> {
    let Some(arg) = args.get(index) else {
        return Ok(Value::Missing);
    };
    Ok(ctx.evaluate_value(arg)?)
}

/// Returns the raw evaluated argument at `index` without dereferencing
/// worksheet references.
///
/// # Errors
///
/// Returns [`FunctionError::Eval`] if evaluation exhausts a resource limit.
pub fn arg_raw(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Value> {
    let Some(arg) = args.get(index) else {
        return Ok(Value::Missing);
    };
    Ok(ctx.evaluate(arg)?)
}

/// Returns whether an argument slot is absent or an explicit missing marker.
#[must_use]
pub fn is_missing_slot(args: &[CallArg<'_>], index: usize) -> bool {
    match args.get(index) {
        None | Some(CallArg::Missing | CallArg::Value(Value::Missing)) => true,
        Some(CallArg::Lazy(expr)) => matches!(&expr.kind, crate::ir::BoundExprKind::Missing),
        Some(CallArg::Value(_)) => false,
    }
}

/// Evaluates an argument and coerces it to a finite number.
///
/// # Errors
///
/// Returns [`FunctionError::Excel`] with the coercion/error value, or
/// [`FunctionError::Eval`] on resource limits.
pub fn arg_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<f64> {
    let value = arg_value(ctx, args, index)?;
    let locale = ctx.locale().clone();
    Ok(coerce_to_number(&value, &locale)?)
}

/// Evaluates an argument and coerces it to a number, using `default` for
/// omitted/missing arguments.
///
/// # Errors
///
/// Returns [`FunctionError::Excel`] with the coercion/error value, or
/// [`FunctionError::Eval`] on resource limits.
pub fn arg_number_or(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    default: f64,
) -> FunctionResult<f64> {
    let value = arg_value(ctx, args, index)?;
    if matches!(value, Value::Missing) {
        return Ok(default);
    }
    let locale = ctx.locale().clone();
    Ok(coerce_to_number(&value, &locale)?)
}

/// Evaluates an argument and coerces it to text.
///
/// # Errors
///
/// Returns [`FunctionError::Excel`] with the coercion/error value, or
/// [`FunctionError::Eval`] on resource limits.
pub fn arg_text(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<String> {
    let value = arg_value(ctx, args, index)?;
    let locale = ctx.locale().clone();
    Ok(coerce_to_text(&value, &locale)?)
}

/// Evaluates an argument and coerces it to a boolean.
///
/// # Errors
///
/// Returns [`FunctionError::Excel`] with the coercion/error value, or
/// [`FunctionError::Eval`] on resource limits.
pub fn arg_bool(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<bool> {
    let value = arg_value(ctx, args, index)?;
    Ok(coerce_to_bool(&value)?)
}

/// Evaluates an argument and coerces it to a boolean, using `default` for
/// omitted/missing arguments.
///
/// # Errors
///
/// Returns [`FunctionError::Excel`] with the coercion/error value, or
/// [`FunctionError::Eval`] on resource limits.
pub fn arg_bool_or(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    default: bool,
) -> FunctionResult<bool> {
    let value = arg_value(ctx, args, index)?;
    if matches!(value, Value::Missing) {
        return Ok(default);
    }
    Ok(coerce_to_bool(&value)?)
}

/// Wraps a finite number as a value, mapping non-finite results to `#NUM!`.
#[must_use]
pub fn number_value(value: f64) -> Value {
    if value.is_finite() {
        Value::Number(value)
    } else {
        Value::Error(ExcelError::Num)
    }
}

/// Applies a scalar function elementwise to arrays, lifting scalars.
///
/// # Errors
///
/// Returns [`FunctionError::Eval`] if the lifted result exceeds the configured
/// array cell limit.
pub fn lift_unary<F>(ctx: &dyn FunctionContext, value: Value, func: F) -> FunctionResult<Value>
where
    F: Fn(&Value) -> Value,
{
    match value {
        Value::Array(array) => {
            let values = array.values().iter().map(&func).collect();
            let lifted = ctx.make_array(array.rows(), array.cols(), values)?;
            Ok(Value::Array(lifted))
        }
        other => Ok(func(&other)),
    }
}

/// Applies a scalar function elementwise to arrays while charging one fuel step
/// per lifted element.
///
/// # Errors
///
/// Returns [`FunctionError::Eval`] if evaluation exhausts fuel or the lifted
/// result exceeds the configured array cell limit.
pub fn lift_unary_with_fuel<F>(
    ctx: &mut dyn FunctionContext,
    value: Value,
    func: F,
) -> FunctionResult<Value>
where
    F: Fn(&Value) -> Value,
{
    match value {
        Value::Array(array) => {
            let cells = u64::try_from(array.len()).unwrap_or(u64::MAX);
            ctx.consume_fuel(cells)?;
            let values = array.values().iter().map(&func).collect();
            let lifted = ctx.make_array(array.rows(), array.cols(), values)?;
            Ok(Value::Array(lifted))
        }
        other => Ok(func(&other)),
    }
}

/// Materializes an argument value (array, single-area reference, or scalar)
/// into a 2D array.
///
/// # Errors
///
/// Propagates error values as [`FunctionError::Excel`] and returns
/// [`FunctionError::Eval`] if a referenced range exceeds the array cell limit.
pub fn value_to_array(ctx: &mut dyn FunctionContext, value: &Value) -> FunctionResult<Array> {
    match value {
        Value::Array(array) => Ok(array.clone()),
        Value::Reference(reference) => {
            if reference.single_area().is_none() {
                return Err(ExcelError::Value.into());
            }
            Ok(ctx.reference_to_array(reference)?)
        }
        Value::Error(error) => Err((*error).into()),
        Value::Missing => Array::new(1, 1, vec![Value::Empty])
            .map_err(|_| FunctionError::Excel(ExcelError::Value)),
        other => Array::new(1, 1, vec![other.clone()])
            .map_err(|_| FunctionError::Excel(ExcelError::Value)),
    }
}

/// Materializes an owned argument value into a 2D array without cloning
/// already-materialized arrays.
///
/// # Errors
///
/// Propagates error values as [`FunctionError::Excel`] and returns
/// [`FunctionError::Eval`] if a referenced range exceeds the array cell limit.
pub fn value_into_array(ctx: &mut dyn FunctionContext, value: Value) -> FunctionResult<Array> {
    match value {
        Value::Array(array) => Ok(array),
        Value::Reference(reference) => {
            if reference.single_area().is_none() {
                return Err(ExcelError::Value.into());
            }
            Ok(ctx.reference_to_array(&reference)?)
        }
        Value::Error(error) => Err(error.into()),
        Value::Missing => Array::new(1, 1, vec![Value::Empty])
            .map_err(|_| FunctionError::Excel(ExcelError::Value)),
        other => Array::new(1, 1, vec![other]).map_err(|_| FunctionError::Excel(ExcelError::Value)),
    }
}

/// Collects populated (stored) cell values within a reference in deterministic
/// area/sheet/row-major order, resolving formula cells through the context.
///
/// Consumes one fuel step per stored cell visited; missing/blank cells are not
/// visited, so sparse whole-column aggregations do not materialize huge arrays.
///
/// # Errors
///
/// Returns [`EvalError`] when fuel or another resource limit is exhausted.
pub fn reference_populated_values(
    ctx: &mut dyn FunctionContext,
    reference: &Reference,
) -> Result<Vec<Value>, EvalError> {
    let targets: Vec<(SheetId, CellAddr)> = ctx.populated_cells_in_reference(reference);
    let mut values = Vec::with_capacity(targets.len());
    for (sheet_id, addr) in targets {
        ctx.consume_fuel(1)?;
        values.push(ctx.cell_value(&sheet_id, addr)?);
    }
    Ok(values)
}

/// Converts a finite numeric argument truncating toward zero to `i64` where
/// representable.
#[must_use]
pub fn trunc_i64(value: f64) -> Option<i64> {
    if !value.is_finite() {
        return None;
    }
    let truncated = value.trunc();
    // `i64::MIN` (-2^63) and `-(i64::MIN as f64)` (+2^63) are both exact in
    // IEEE 754 `f64`, whereas `i64::MAX as f64` rounds up to 2^63.
    if truncated < i64::MIN as f64 || truncated >= -(i64::MIN as f64) {
        return None;
    }
    // The bounds check above guarantees a finite integer in [-2^63, 2^63).
    Some(truncated as i64)
}

#[cfg(test)]
mod tests {
    use super::trunc_i64;

    #[test]
    fn trunc_i64_rejects_rounded_i64_max_boundary() {
        assert_eq!(trunc_i64(i64::MIN as f64), Some(i64::MIN));
        assert_eq!(trunc_i64(-(i64::MIN as f64)), None);
        assert_eq!(trunc_i64(i64::MAX as f64), None);
        assert_eq!(
            trunc_i64(9_223_372_036_854_774_784.0),
            Some(9_223_372_036_854_774_784)
        );
    }
}
