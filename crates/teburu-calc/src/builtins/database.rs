//! Database worksheet functions (`DAVERAGE`, `DCOUNT`, `DCOUNTA`, `DGET`,
//! `DMAX`, `DMIN`, `DPRODUCT`, `DSTDEV`, `DSTDEVP`, `DSUM`, `DVAR`, `DVARP`).
//!
//! All database functions take a rectangular database range with a header row,
//! a field selector (1-based column number or case-insensitive header label),
//! and a criteria range with matching headers. Multiple criteria columns are
//! combined with AND and multiple criteria rows with OR using the shared
//! [`crate::criteria::Criteria`] engine, including wildcard/text/number rules.
//!
//! Blank criteria cells are ignored; a completely blank criteria row matches
//! all records. Criteria headers must match database headers; an unknown field
//! or criteria header returns `#VALUE!`. Error cells in matched numeric fields
//! propagate for numeric aggregates, while `DCOUNT`/`DCOUNTA` only classify
//! cells (errors are not numbers, and errors count as nonblank for `DCOUNTA`).
//! `DGET` returns `#VALUE!` for no match and `#NUM!` for multiple matches.

use teburu_core::value::ExcelError;

use crate::coerce::{Locale, coerce_to_text};
use crate::criteria::Criteria;
use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::{meta, register_native};
use crate::helpers::{arg_raw, arg_value, is_missing_slot, trunc_i64, value_to_array};

fn cat() -> FunctionCategory {
    FunctionCategory::Database
}

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let c = cat();
    for (name, func) in [
        (
            "DAVERAGE",
            fn_daverage as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("DCOUNT", fn_dcount),
        ("DCOUNTA", fn_dcounta),
        ("DGET", fn_dget),
        ("DMAX", fn_dmax),
        ("DMIN", fn_dmin),
        ("DPRODUCT", fn_dproduct),
        ("DSTDEV", fn_dstdev),
        ("DSTDEVP", fn_dstdevp),
        ("DSUM", fn_dsum),
        ("DVAR", fn_dvar),
        ("DVARP", fn_dvarp),
    ] {
        let metadata = meta(name, 3, Some(3), c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware);
        let static_name = match name {
            "DAVERAGE" => "DAVERAGE",
            "DCOUNT" => "DCOUNT",
            "DCOUNTA" => "DCOUNTA",
            "DGET" => "DGET",
            "DMAX" => "DMAX",
            "DMIN" => "DMIN",
            "DPRODUCT" => "DPRODUCT",
            "DSTDEV" => "DSTDEV",
            "DSTDEVP" => "DSTDEVP",
            "DSUM" => "DSUM",
            "DVAR" => "DVAR",
            _ => "DVARP",
        };
        register_native(registry, metadata, static_name, func)?;
    }
    Ok(())
}

fn excel_from(result: Result<Value, ExcelError>) -> FunctionResult<Value> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Ok(Value::Error(error)),
    }
}

fn array_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<Array, ExcelError> {
    if is_missing_slot(args, index) {
        return Err(ExcelError::Value);
    }
    let raw = arg_raw(ctx, args, index).map_err(|error| match error {
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Value,
    })?;
    match raw {
        Value::Error(error) => Err(error),
        Value::Missing => Err(ExcelError::Value),
        other => value_to_array(ctx, &other).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Value,
        }),
    }
}

fn cell_text(value: &Value, locale: &Locale) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(number) => coerce_to_text(&Value::Number(*number), locale).ok(),
        Value::Bool(boolean) => coerce_to_text(&Value::Bool(*boolean), locale).ok(),
        Value::Error(_)
        | Value::Empty
        | Value::Missing
        | Value::Array(_)
        | Value::Reference(_)
        | Value::Lambda(_) => None,
    }
}

fn header_lookup(array: &Array, header: &str, locale: &Locale) -> Option<usize> {
    let normalized = header.to_lowercase();
    for col in 0..array.cols() {
        if let Some(value) = array.get(0, col)
            && let Some(text) = cell_text(value, locale)
            && text.to_lowercase() == normalized
        {
            return Some(col);
        }
    }
    None
}

fn resolve_field(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    database: &Array,
) -> Result<Option<usize>, ExcelError> {
    if is_missing_slot(args, 1) {
        return Ok(None);
    }
    let raw = arg_value(ctx, args, 1).map_err(|error| match error {
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Num,
    })?;
    let locale = ctx.locale().clone();
    match raw {
        Value::Missing => Ok(None),
        Value::Error(error) => Err(error),
        Value::Number(number) => {
            let Some(index) = trunc_i64(number) else {
                return Err(ExcelError::Value);
            };
            if index < 1 || index as usize > database.cols() {
                return Err(ExcelError::Value);
            }
            Ok(Some(index as usize - 1))
        }
        Value::Text(text) => {
            if text.is_empty() {
                return Err(ExcelError::Value);
            }
            header_lookup(database, &text, &locale)
                .map(Some)
                .ok_or(ExcelError::Value)
        }
        Value::Bool(_) => Err(ExcelError::Value),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) | Value::Empty => {
            Err(ExcelError::Value)
        }
    }
}

struct CriteriaColumn {
    database_col: usize,
    criteria_col: usize,
}

fn database_rows(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> Result<(Array, Option<usize>, Vec<usize>), ExcelError> {
    let database = array_arg(ctx, args, 0)?;
    if database.rows() < 1 {
        return Err(ExcelError::Value);
    }
    let field = resolve_field(ctx, args, &database)?;
    let criteria_array = array_arg(ctx, args, 2)?;
    let locale = ctx.locale().clone();
    let mut criteria_columns = Vec::new();
    for col in 0..criteria_array.cols() {
        let Some(header_value) = criteria_array.get(0, col) else {
            continue;
        };
        let Some(header) = cell_text(header_value, &locale) else {
            // Blank or non-text header columns are ignored.
            continue;
        };
        if header.trim().is_empty() {
            continue;
        }
        let Some(database_col) = header_lookup(&database, &header, &locale) else {
            return Err(ExcelError::Value);
        };
        criteria_columns.push(CriteriaColumn {
            database_col,
            criteria_col: col,
        });
    }

    if database.rows() < 2 {
        return Ok((database, field, Vec::new()));
    }
    if criteria_array.rows() < 2 {
        return Ok((database, field, Vec::new()));
    }

    // Parse criteria per row/column once.
    let mut parsed_rows: Vec<Vec<Option<Criteria>>> = Vec::new();
    for row in 1..criteria_array.rows() {
        let mut row_criteria = Vec::with_capacity(criteria_columns.len());
        for column in &criteria_columns {
            let value = criteria_array
                .get(row, column.criteria_col)
                .cloned()
                .unwrap_or(Value::Empty);
            match value {
                Value::Empty | Value::Missing => row_criteria.push(None),
                other => {
                    let criteria = Criteria::from_value(&other, &locale)?;
                    row_criteria.push(Some(criteria));
                }
            }
        }
        parsed_rows.push(row_criteria);
    }

    let mut matched = Vec::new();
    for row in 1..database.rows() {
        let mut matched_row = false;
        for row_criteria in &parsed_rows {
            let mut all_match = true;
            for (criterion, column) in row_criteria.iter().zip(criteria_columns.iter()) {
                if let Some(criterion) = criterion {
                    let cell = database
                        .get(row, column.database_col)
                        .cloned()
                        .unwrap_or(Value::Empty);
                    if !criterion.matches(&cell, &locale) {
                        all_match = false;
                        break;
                    }
                }
            }
            if all_match {
                matched_row = true;
                break;
            }
        }
        if matched_row {
            matched.push(row);
        }
    }
    Ok((database, field, matched))
}

fn numeric_field_values(
    array: &Array,
    rows: &[usize],
    field: usize,
) -> Result<Vec<f64>, ExcelError> {
    let mut values = Vec::new();
    for row in rows {
        let value = array.get(*row, field).cloned().unwrap_or(Value::Empty);
        match value {
            Value::Error(error) => return Err(error),
            Value::Number(number) => {
                if number.is_finite() {
                    values.push(number);
                } else {
                    return Err(ExcelError::Num);
                }
            }
            _ => {}
        }
    }
    Ok(values)
}

fn require_field(field: Option<usize>) -> Result<usize, ExcelError> {
    field.ok_or(ExcelError::Value)
}

fn finite_value(value: f64) -> Result<Value, ExcelError> {
    if value.is_finite() {
        Ok(Value::Number(value))
    } else {
        Err(ExcelError::Num)
    }
}

fn fn_dsum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        let values = numeric_field_values(&database, &rows, field)?;
        finite_value(values.iter().sum())
    })();
    excel_from(result)
}

fn fn_daverage(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        let values = numeric_field_values(&database, &rows, field)?;
        if values.is_empty() {
            return Err(ExcelError::Div0);
        }
        finite_value(values.iter().sum::<f64>() / values.len() as f64)
    })();
    excel_from(result)
}

fn fn_dmax(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        let values = numeric_field_values(&database, &rows, field)?;
        if values.is_empty() {
            return finite_value(0.0);
        }
        finite_value(values.into_iter().fold(f64::NEG_INFINITY, f64::max))
    })();
    excel_from(result)
}

fn fn_dmin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        let values = numeric_field_values(&database, &rows, field)?;
        if values.is_empty() {
            return finite_value(0.0);
        }
        finite_value(values.into_iter().fold(f64::INFINITY, f64::min))
    })();
    excel_from(result)
}

fn fn_dcount(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let Some(field) = field else {
            return finite_value(rows.len() as f64);
        };
        let mut count = 0usize;
        for row in rows {
            if matches!(database.get(row, field), Some(Value::Number(number)) if number.is_finite())
            {
                count += 1;
            }
        }
        finite_value(count as f64)
    })();
    excel_from(result)
}

fn fn_dcounta(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let Some(field) = field else {
            return finite_value(rows.len() as f64);
        };
        let mut count = 0usize;
        for row in rows {
            if let Some(value) = database.get(row, field)
                && !matches!(value, Value::Empty | Value::Missing)
            {
                count += 1;
            }
        }
        finite_value(count as f64)
    })();
    excel_from(result)
}

fn fn_dproduct(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        let values = numeric_field_values(&database, &rows, field)?;
        if values.is_empty() {
            return finite_value(0.0);
        }
        let mut product = 1.0;
        for value in values {
            product *= value;
            if !product.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        finite_value(product)
    })();
    excel_from(result)
}

fn fn_dget(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        if rows.is_empty() {
            return Err(ExcelError::Value);
        }
        if rows.len() > 1 {
            return Err(ExcelError::Num);
        }
        let value = database
            .get(rows[0], field)
            .cloned()
            .unwrap_or(Value::Empty);
        Ok(match value {
            Value::Empty | Value::Missing => Value::Number(0.0),
            other => other,
        })
    })();
    excel_from(result)
}

fn variance(values: &[f64], population: bool) -> Result<f64, ExcelError> {
    let count = values.len();
    if count == 0 || (!population && count < 2) {
        return Err(ExcelError::Div0);
    }
    let mean = values.iter().sum::<f64>() / count as f64;
    let sum_squares: f64 = values.iter().map(|value| (value - mean).powi(2)).sum();
    let denominator = if population { count } else { count - 1 } as f64;
    finite_result(sum_squares / denominator)
}

fn finite_result(value: f64) -> Result<f64, ExcelError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn database_variance(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    population: bool,
    standard_deviation: bool,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let (database, field, rows) = database_rows(ctx, args)?;
        let field = require_field(field)?;
        let values = numeric_field_values(&database, &rows, field)?;
        let variance = variance(&values, population)?;
        let result = if standard_deviation {
            variance.sqrt()
        } else {
            variance
        };
        finite_value(result)
    })();
    excel_from(result)
}

fn fn_dstdev(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    database_variance(ctx, args, false, true)
}

fn fn_dstdevp(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    database_variance(ctx, args, true, true)
}

fn fn_dvar(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    database_variance(ctx, args, false, false)
}

fn fn_dvarp(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    database_variance(ctx, args, true, false)
}
