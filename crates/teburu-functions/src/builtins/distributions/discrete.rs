use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, finite_or_num,
    half_open_probability, ln_comb, nonnegative_finite, positive_finite, required_bool,
    required_integer, required_number, special,
};

fn binomial_pmf(k: i64, trials: i64, probability: f64) -> f64 {
    if k < 0 || k > trials {
        return 0.0;
    }
    if probability <= 0.0 {
        return if k == 0 { 1.0 } else { 0.0 };
    }
    if probability >= 1.0 {
        return if k == trials { 1.0 } else { 0.0 };
    }
    let log = ln_comb(trials as f64, k as f64)
        + k as f64 * probability.ln()
        + (trials - k) as f64 * (1.0 - probability).ln();
    log.exp()
}

pub(super) fn binomial_cdf(k: i64, trials: i64, probability: f64) -> f64 {
    if k < 0 {
        return 0.0;
    }
    if k >= trials {
        return 1.0;
    }
    if probability <= 0.0 {
        return 1.0;
    }
    if probability >= 1.0 {
        return 0.0;
    }
    special::regularized_beta_i(1.0 - probability, (trials - k) as f64, (k + 1) as f64)
}

pub(super) fn fn_binom_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let successes = required_integer(ctx, args, 0)?;
    let trials = required_integer(ctx, args, 1)?;
    let probability = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    if trials < 0 || successes < 0 || successes > trials || !(0.0..=1.0).contains(&probability) {
        return Err(ExcelError::Num.into());
    }
    let value = if cumulative {
        binomial_cdf(successes, trials, probability)
    } else {
        binomial_pmf(successes, trials, probability)
    };
    finite_or_num(value)
}

pub(super) fn fn_binom_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let trials = required_integer(ctx, args, 0)?;
    let probability = required_number(ctx, args, 1)?;
    let alpha = required_number(ctx, args, 2)?;
    if trials < 0 || !(0.0..=1.0).contains(&probability) || !(0.0..=1.0).contains(&alpha) {
        return Err(ExcelError::Num.into());
    }
    if trials == 0 {
        return Ok(Value::Number(0.0));
    }
    let mut low = 0i64;
    let mut high = trials;
    while low < high {
        let mid = low + (high - low) / 2;
        let cdf = binomial_cdf(mid, trials, probability);
        if cdf + 1e-15 >= alpha {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    Ok(Value::Number(low as f64))
}

fn negative_binomial_pmf(failures: i64, successes: f64, probability: f64) -> f64 {
    if probability <= 0.0 || probability > 1.0 {
        return f64::NAN;
    }
    if failures < 0 {
        return 0.0;
    }
    if probability == 1.0 {
        return if failures == 0 { 1.0 } else { 0.0 };
    }
    let n = failures as f64 + successes;
    let log = special::ln_gamma(n)
        - special::ln_gamma(successes)
        - special::ln_gamma(failures as f64 + 1.0)
        + successes * probability.ln()
        + failures as f64 * (1.0 - probability).ln();
    log.exp()
}

fn negative_binomial_cdf(failures: i64, successes: f64, probability: f64) -> f64 {
    if probability <= 0.0 || probability > 1.0 || !positive_finite(successes) {
        return f64::NAN;
    }
    if failures < 0 {
        return 0.0;
    }
    if probability == 1.0 {
        return 1.0;
    }
    special::regularized_beta_i(probability, successes, failures as f64 + 1.0)
}

pub(super) fn fn_negbinom_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let failures = required_integer(ctx, args, 0)?;
    let successes_number = required_number(ctx, args, 1)?;
    let probability = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    let successes = successes_number.trunc();
    if failures < 0 || !positive_finite(successes) || !half_open_probability(probability) {
        return Err(ExcelError::Num.into());
    }
    let value = if cumulative {
        negative_binomial_cdf(failures, successes, probability)
    } else {
        negative_binomial_pmf(failures, successes, probability)
    };
    finite_or_num(value)
}

pub(super) fn fn_negbinomdist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let failures = required_integer(ctx, args, 0)?;
    let successes_number = required_number(ctx, args, 1)?;
    let probability = required_number(ctx, args, 2)?;
    let successes = successes_number.trunc();
    if failures < 0 || !positive_finite(successes) || !half_open_probability(probability) {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(negative_binomial_pmf(failures, successes, probability))
}

fn hypergeometric_support(sample: i64, population: i64, population_successes: i64) -> (i64, i64) {
    let lower = (sample - (population - population_successes)).max(0);
    let upper = sample.min(population_successes);
    (lower, upper)
}

fn hypergeometric_pmf(
    successes: i64,
    sample: i64,
    population_successes: i64,
    population: i64,
) -> f64 {
    let log = ln_comb(population_successes as f64, successes as f64)
        + ln_comb(
            (population - population_successes) as f64,
            (sample - successes) as f64,
        )
        - ln_comb(population as f64, sample as f64);
    log.exp()
}

fn hypergeometric_cdf(
    ctx: &mut dyn FunctionContext,
    successes: i64,
    sample: i64,
    population_successes: i64,
    population: i64,
) -> FunctionResult<Option<f64>> {
    let (lower, upper) = hypergeometric_support(sample, population, population_successes);
    if successes < lower || successes > upper {
        return Ok(None);
    }
    if upper - lower > 1_000_000 {
        return Ok(None);
    }
    let terms = (successes - lower + 1) as u64;
    ctx.consume_fuel(terms)?;
    let mut total = 0.0;
    for value in lower..=successes {
        total += hypergeometric_pmf(value, sample, population_successes, population);
    }
    Ok(Some(total.clamp(0.0, 1.0)))
}

pub(super) fn fn_hypgeom_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let sample_successes = required_integer(ctx, args, 0)?;
    let sample = required_integer(ctx, args, 1)?;
    let population_successes = required_integer(ctx, args, 2)?;
    let population = required_integer(ctx, args, 3)?;
    let cumulative = required_bool(ctx, args, 4)?;
    if population <= 0
        || sample < 0
        || sample > population
        || population_successes < 0
        || population_successes > population
    {
        return Err(ExcelError::Num.into());
    }
    let (lower, upper) = hypergeometric_support(sample, population, population_successes);
    if sample_successes < 0 || sample_successes > sample.min(population_successes) {
        return Err(ExcelError::Num.into());
    }
    if sample_successes < lower || sample_successes > upper {
        return Err(ExcelError::Num.into());
    }
    let value = if cumulative {
        hypergeometric_cdf(
            ctx,
            sample_successes,
            sample,
            population_successes,
            population,
        )?
        .ok_or(ExcelError::Num)?
    } else {
        hypergeometric_pmf(sample_successes, sample, population_successes, population)
    };
    finite_or_num(value)
}

pub(super) fn fn_hypgeomdist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let sample_successes = required_integer(ctx, args, 0)?;
    let sample = required_integer(ctx, args, 1)?;
    let population_successes = required_integer(ctx, args, 2)?;
    let population = required_integer(ctx, args, 3)?;
    if population <= 0
        || sample < 0
        || sample > population
        || population_successes < 0
        || population_successes > population
    {
        return Err(ExcelError::Num.into());
    }
    let (lower, upper) = hypergeometric_support(sample, population, population_successes);
    if sample_successes < lower || sample_successes > upper {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(hypergeometric_pmf(
        sample_successes,
        sample,
        population_successes,
        population,
    ))
}

fn poisson_pmf(k: i64, mean: f64) -> f64 {
    if k < 0 {
        return 0.0;
    }
    if mean == 0.0 {
        return if k == 0 { 1.0 } else { 0.0 };
    }
    let log = -mean + k as f64 * mean.ln() - special::ln_gamma(k as f64 + 1.0);
    log.exp()
}

fn poisson_cdf(k: i64, mean: f64) -> f64 {
    if k < 0 {
        return 0.0;
    }
    if mean == 0.0 {
        return 1.0;
    }
    special::regularized_gamma_q(k as f64 + 1.0, mean)
}

pub(super) fn fn_poisson_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_integer(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let cumulative = required_bool(ctx, args, 2)?;
    if x < 0 || !nonnegative_finite(mean) {
        return Err(ExcelError::Num.into());
    }
    let value = if cumulative {
        poisson_cdf(x, mean)
    } else {
        poisson_pmf(x, mean)
    };
    finite_or_num(value)
}
