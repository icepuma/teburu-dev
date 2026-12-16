//! Cube/OLAP functions (`CUBE*`) backed by injected host capabilities.
//!
//! All seven cube functions require the `cube` host capability. When it is
//! absent they return `#N/A` and record a capability diagnostic; when present
//! they resolve deterministic mock payloads (see
//! [`super::capability_helpers`]) or `#GETTING_DATA` while a payload is still
//! pending. No ambient network or XMLA access is performed.

use teburu_core::value::ExcelError;

use teburu_calc::coerce::Locale;
use teburu_calc::error::FunctionResult;
use teburu_calc::registry::{
    ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry, RegistryError,
};
use teburu_calc::value::Value;

use super::capability_helpers::{CapabilityLookup, argument_key_from_values, lookup_capability};
use super::{meta, register_native};
use teburu_calc::helpers::arg_value;

fn cat() -> FunctionCategory {
    FunctionCategory::Cube
}

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let c = cat();
    let metadata = |name: &str, min: usize, max: Option<usize>| {
        meta(name, min, max, c)
            .with_capability("cube")
            .with_array_behavior(ArrayBehavior::Scalar)
    };
    register_native(
        registry,
        metadata("CUBEKPIMEMBER", 3, Some(4)),
        "CUBEKPIMEMBER",
        fn_cubekpimember,
    )?;
    register_native(
        registry,
        metadata("CUBEMEMBER", 2, Some(3)),
        "CUBEMEMBER",
        fn_cubemember,
    )?;
    register_native(
        registry,
        metadata("CUBEMEMBERPROPERTY", 3, Some(3)),
        "CUBEMEMBERPROPERTY",
        fn_cubememberproperty,
    )?;
    register_native(
        registry,
        metadata("CUBERANKEDMEMBER", 3, Some(4)),
        "CUBERANKEDMEMBER",
        fn_cuberankedmember,
    )?;
    register_native(
        registry,
        metadata("CUBESET", 2, Some(5)),
        "CUBESET",
        fn_cubeset,
    )?;
    register_native(
        registry,
        metadata("CUBESETCOUNT", 1, Some(1)),
        "CUBESETCOUNT",
        fn_cubesetcount,
    )?;
    register_native(
        registry,
        metadata("CUBEVALUE", 1, None),
        "CUBEVALUE",
        fn_cubevalue,
    )?;
    Ok(())
}

fn evaluate_arguments(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> Result<Vec<Value>, ExcelError> {
    let mut values = Vec::with_capacity(args.len());
    for index in 0..args.len() {
        let value = arg_value(ctx, args, index).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Value,
        })?;
        if let Value::Error(error) = value {
            return Err(error);
        }
        values.push(value);
    }
    Ok(values)
}

fn cube_call(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    function: &str,
    absent_error: ExcelError,
) -> FunctionResult<Value> {
    let locale: Locale = ctx.locale().clone();
    let values = match evaluate_arguments(ctx, args) {
        Ok(values) => values,
        Err(error) => return Ok(Value::Error(error)),
    };
    let key = match argument_key_from_values(&values, &locale) {
        Ok(key) => key,
        Err(error) => return Ok(Value::Error(error)),
    };
    Ok(match lookup_capability(ctx, function, &["cube"], &key) {
        CapabilityLookup::Missing => Value::Error(absent_error),
        CapabilityLookup::Pending => Value::Error(ExcelError::GettingData),
        CapabilityLookup::Value(value) => value,
    })
}

fn fn_cubekpimember(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBEKPIMEMBER", ExcelError::Na)
}

fn fn_cubemember(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBEMEMBER", ExcelError::Na)
}

fn fn_cubememberproperty(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBEMEMBERPROPERTY", ExcelError::Na)
}

fn fn_cuberankedmember(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBERANKEDMEMBER", ExcelError::Na)
}

fn fn_cubeset(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBESET", ExcelError::Na)
}

fn fn_cubesetcount(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBESETCOUNT", ExcelError::Na)
}

fn fn_cubevalue(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    cube_call(ctx, args, "CUBEVALUE", ExcelError::Na)
}
