use super::{
    CallArg, DateSystem, ExcelError, FunctionContext, FunctionResult, Value, arg_bool_or,
    excel_from, finite_number, is_missing_slot, number_value, parse_basis, required_number,
    serial_floor, yearfrac_basis,
};

pub(super) fn fn_sln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        if life == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_number((cost - salvage) / life)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_syd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let per = required_number(ctx, args, 3)?;
        if life <= 0.0 || per < 1.0 || per > life {
            return Err(ExcelError::Num);
        }
        let per = per.trunc();
        finite_number((cost - salvage) * (life - per + 1.0) * 2.0 / (life * (life + 1.0)))
    })();
    Ok(excel_from(result, number_value))
}

fn depreciation_rate(cost: f64, salvage: f64, life: f64) -> Result<f64, ExcelError> {
    if cost < 0.0 || salvage < 0.0 || life <= 0.0 || salvage > cost {
        return Err(ExcelError::Num);
    }
    if cost == 0.0 {
        return Ok(0.0);
    }
    if salvage == 0.0 {
        return Ok(1.0);
    }
    let raw = 1.0 - (salvage / cost).powf(1.0 / life);
    // Excel rounds the fixed-declining rate to three decimal places.
    finite_number((raw * 1000.0).round() / 1000.0)
}

pub(super) fn fn_db(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let period = required_number(ctx, args, 3)?;
        let month = if is_missing_slot(args, 4) {
            12.0
        } else {
            required_number(ctx, args, 4)?
        };
        let month = month.trunc();
        if !(1.0..=12.0).contains(&month) || period <= 0.0 {
            return Err(ExcelError::Num);
        }
        let life_trunc = life.trunc();
        if life_trunc <= 0.0 || period > life_trunc + 1.0 {
            return Err(ExcelError::Num);
        }
        if life_trunc < 1.0 {
            return Err(ExcelError::Num);
        }
        let rate = depreciation_rate(cost, salvage, life_trunc)?;
        let period_i = period.trunc() as i64;
        let life_i = life_trunc as i64;
        if period_i > 10_000_000 {
            return Err(ExcelError::Num);
        }
        let mut total = 0.0;
        let mut depreciation = 0.0;
        for current in 1..=period_i {
            if current == 1 {
                depreciation = cost * rate * month / 12.0;
            } else if current == life_i + 1 && month < 12.0 {
                depreciation = (cost - total) * rate * (12.0 - month) / 12.0;
            } else {
                depreciation = (cost - total) * rate;
            }
            if !depreciation.is_finite() {
                return Err(ExcelError::Num);
            }
            total += depreciation;
        }
        finite_number(depreciation)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_ddb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let period = required_number(ctx, args, 3)?;
        let factor = if is_missing_slot(args, 4) {
            2.0
        } else {
            required_number(ctx, args, 4)?
        };
        if cost < 0.0 || salvage < 0.0 || life <= 0.0 || period <= 0.0 || factor <= 0.0 {
            return Err(ExcelError::Num);
        }
        if period > life || salvage > cost {
            return Err(ExcelError::Num);
        }
        let rate = factor / life;
        let period_int = period.trunc();
        if period_int > 1e9 {
            return Err(ExcelError::Num);
        }
        let previous_periods = period_int - 1.0;
        let book_before = if rate >= 1.0 {
            if previous_periods > 0.0 {
                salvage
            } else {
                cost
            }
        } else {
            cost * (1.0 - rate).powf(previous_periods)
        };
        let declining = book_before * rate;
        let remaining_depreciable = (book_before - salvage).max(0.0);
        let depreciation = declining.min(remaining_depreciable);
        finite_number(depreciation)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_vdb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let cost = required_number(ctx, args, 0)?;
    let salvage = required_number(ctx, args, 1)?;
    let life = required_number(ctx, args, 2)?;
    let start = required_number(ctx, args, 3)?;
    let end = required_number(ctx, args, 4)?;
    let factor = if is_missing_slot(args, 5) {
        2.0
    } else {
        required_number(ctx, args, 5)?
    };
    let no_switch = arg_bool_or(ctx, args, 6, false)?;
    if cost < 0.0
        || salvage < 0.0
        || life <= 0.0
        || factor <= 0.0
        || start < 0.0
        || end < start
        || end > life
        || salvage > cost
    {
        return Err(ExcelError::Num.into());
    }
    // The schedule starts at period one even for a short late interval.
    if start != end && end > 1_000_000.0 {
        return Err(ExcelError::Num.into());
    }
    if start == end {
        return Ok(number_value(0.0));
    }
    let last = end.ceil().max(1.0) as i64;
    let mut book = cost;
    let mut total = 0.0;
    let rate = factor / life;
    for period in 1..=last {
        if book <= salvage {
            break;
        }
        ctx.consume_fuel(1)?;
        let period_start = (period - 1) as f64;
        let period_end = period as f64;
        let ddb_dep = {
            let declining = book * rate;
            let remaining = (book - salvage).max(0.0);
            declining.min(remaining)
        };
        let dep = if no_switch {
            ddb_dep
        } else {
            // This is an annual rate. The overlap below prorates a final stub.
            let remaining_life = life - period_start;
            let straight = (book - salvage).max(0.0) / remaining_life;
            ddb_dep.max(straight)
        };
        let overlap_start = start.max(period_start);
        let overlap_end = end.min(period_end);
        if overlap_end > overlap_start {
            let fraction = (overlap_end - overlap_start).min(1.0);
            total += dep * fraction;
            if !total.is_finite() {
                return Err(ExcelError::Num.into());
            }
        }
        book -= dep;
    }
    Ok(number_value(total))
}

fn dep_serial_dates(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> Result<(DateSystem, f64, f64, i64), ExcelError> {
    let system = ctx.date_system();
    let purchased = required_number(ctx, args, 1)?;
    let first_period = required_number(ctx, args, 2)?;
    let parsed_purchase = serial_floor(system, purchased)?;
    let parsed_first = serial_floor(system, first_period)?;
    if parsed_first < parsed_purchase {
        return Err(ExcelError::Num);
    }
    let basis = parse_basis(ctx, args, 6)?;
    if basis == 2 {
        return Err(ExcelError::Num);
    }
    let purchase = purchased.floor();
    let first = first_period.floor();
    Ok((system, purchase, first, basis))
}

pub(super) fn fn_amorlinc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let (system, purchased, first_period, basis) = dep_serial_dates(ctx, args)?;
        let salvage = required_number(ctx, args, 3)?;
        let period = required_number(ctx, args, 4)?;
        let rate = required_number(ctx, args, 5)?;
        if cost < 0.0 || salvage < 0.0 || salvage > cost || rate < 0.0 || period < 0.0 {
            return Err(ExcelError::Num);
        }
        let period_int = period.trunc() as i64;
        if period_int > 10_000_000 {
            return Err(ExcelError::Num);
        }
        let initial_fraction = yearfrac_basis(system, purchased, first_period, basis)?;
        let depreciable = cost - salvage;
        let annual = finite_number(cost * rate)?;
        let first_dep = (annual * initial_fraction).min(depreciable);
        if period_int == 0 {
            return finite_number(first_dep);
        }
        let remaining = depreciable - first_dep - (period_int - 1) as f64 * annual;
        let dep = remaining.max(0.0).min(annual);
        finite_number(dep)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_amordegrc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let cost = required_number(ctx, args, 0)?;
    let (system, purchased, first_period, basis) = dep_serial_dates(ctx, args)?;
    let salvage = required_number(ctx, args, 3)?;
    let period = required_number(ctx, args, 4)?;
    let rate = required_number(ctx, args, 5)?;
    if cost < 0.0 || salvage < 0.0 || salvage > cost || rate < 0.0 || period < 0.0 {
        return Err(ExcelError::Num.into());
    }
    let period_int = period.trunc() as i64;
    if rate == 0.0 {
        return Ok(number_value(0.0));
    }
    let life = 1.0 / rate;
    if (life < 3.0 && life.fract() != 0.0) || (life > 4.0 && life < 5.0) {
        return Err(ExcelError::Num.into());
    }
    let coefficient = if life < 3.0 {
        1.0
    } else if life < 5.0 {
        1.5
    } else if life <= 6.0 {
        2.0
    } else {
        2.5
    };
    let adjusted_rate = rate * coefficient;
    let initial_fraction = yearfrac_basis(system, purchased, first_period, basis)?;
    let depreciable = cost - salvage;
    if period_int > 10_000_000 {
        return Err(ExcelError::Num.into());
    }
    let mut dep = (finite_number(cost * adjusted_rate)? * initial_fraction)
        .round()
        .min(depreciable);
    // A partial opening period leaves a final stub. The last two
    // accounting periods charge half and then all of the remaining balance.
    let last = (life - initial_fraction).max(0.0).ceil() as i64;
    let mut accumulated = dep;
    for current in 1..=period_int {
        if accumulated >= depreciable {
            return Ok(number_value(0.0));
        }
        ctx.consume_fuel(1)?;
        let remaining = depreciable - accumulated;
        dep = if current >= last {
            remaining
        } else {
            let current_rate = if current == last - 1 {
                0.5
            } else {
                adjusted_rate
            };
            ((cost - accumulated) * current_rate).round().min(remaining)
        };
        accumulated += dep;
    }
    Ok(number_value(dep))
}
