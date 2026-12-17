use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, finite_or_num,
    half_open_probability, half_open_upper, invert_decreasing, invert_increasing, is_missing_slot,
    open_probability, positive_finite, required_bool, required_integer, required_number, special,
};

fn invert_bounded<F>(mut cdf: F, target: f64) -> Option<f64>
where
    F: FnMut(f64) -> f64,
{
    if !target.is_finite() || target < 0.0 || target > 1.0 {
        return None;
    }
    if target == 0.0 {
        return Some(0.0);
    }
    if target == 1.0 {
        return Some(1.0);
    }
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..220 {
        let mid = 0.5 * (low + high);
        if mid == low || mid == high {
            break;
        }
        let value = cdf(mid);
        if !value.is_finite() {
            return None;
        }
        if value < target {
            low = mid;
        } else {
            high = mid;
        }
        if high - low <= 1e-15 {
            break;
        }
    }
    Some(0.5 * (low + high))
}

fn normal_distribution(x: f64, mean: f64, sd: f64, cumulative: bool) -> Result<f64, ExcelError> {
    if !sd.is_finite() || sd <= 0.0 {
        return Err(ExcelError::Num);
    }
    let z = (x - mean) / sd;
    let value = if cumulative {
        special::normal_cdf(z)
    } else {
        special::normal_pdf(z) / sd
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_norm_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    finite_or_num(normal_distribution(x, mean, sd, cumulative)?)
}

pub(super) fn fn_norm_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    if !open_probability(probability) || !positive_finite(sd) {
        return Err(ExcelError::Num.into());
    }
    let value = mean + sd * special::normal_quantile(probability);
    finite_or_num(value)
}

pub(super) fn fn_norm_s_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let z = required_number(ctx, args, 0)?;
    let cumulative = required_bool(ctx, args, 1)?;
    let value = if cumulative {
        special::normal_cdf(z)
    } else {
        special::normal_pdf(z)
    };
    finite_or_num(value)
}

pub(super) fn fn_normsdist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let z = required_number(ctx, args, 0)?;
    finite_or_num(special::normal_cdf(z))
}

pub(super) fn fn_norm_s_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    if !open_probability(probability) {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(special::normal_quantile(probability))
}

fn lognormal_distribution(x: f64, mean: f64, sd: f64, cumulative: bool) -> Result<f64, ExcelError> {
    if !positive_finite(x) || !positive_finite(sd) {
        return Err(ExcelError::Num);
    }
    let z = (x.ln() - mean) / sd;
    let value = if cumulative {
        special::normal_cdf(z)
    } else {
        special::normal_pdf(z) / (x * sd)
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_lognorm_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    finite_or_num(lognormal_distribution(x, mean, sd, cumulative)?)
}

pub(super) fn fn_lognormdist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    finite_or_num(lognormal_distribution(x, mean, sd, true)?)
}

pub(super) fn fn_lognorm_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    if !open_probability(probability) || !positive_finite(sd) {
        return Err(ExcelError::Num.into());
    }
    let value = (mean + sd * special::normal_quantile(probability)).exp();
    finite_or_num(value)
}

pub(super) fn fn_phi(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    finite_or_num(special::normal_pdf(x))
}

pub(super) fn fn_gauss(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let z = required_number(ctx, args, 0)?;
    finite_or_num(special::normal_cdf(z) - 0.5)
}

pub(super) fn fn_gamma(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    finite_or_num(special::gamma(x))
}

pub(super) fn fn_gammaln(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    if x <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(special::ln_gamma(x))
}

fn gamma_distribution(x: f64, alpha: f64, beta: f64, cumulative: bool) -> Result<f64, ExcelError> {
    if x < 0.0 || !positive_finite(alpha) || !positive_finite(beta) {
        return Err(ExcelError::Num);
    }
    let value = if cumulative {
        special::regularized_gamma_p(alpha, x / beta)
    } else if x == 0.0 {
        if alpha > 1.0 {
            0.0
        } else if (alpha - 1.0).abs() <= f64::EPSILON {
            1.0 / beta
        } else {
            return Err(ExcelError::Num);
        }
    } else {
        let log = (alpha - 1.0) * x.ln() - x / beta - alpha * beta.ln() - special::ln_gamma(alpha);
        log.exp()
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_gamma_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let alpha = required_number(ctx, args, 1)?;
    let beta = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    finite_or_num(gamma_distribution(x, alpha, beta, cumulative)?)
}

fn gamma_inverse(probability: f64, alpha: f64, beta: f64) -> Result<f64, ExcelError> {
    if !positive_finite(alpha) || !positive_finite(beta) || !open_probability(probability) {
        return Err(ExcelError::Num);
    }
    let shape = invert_increasing(
        |z| special::regularized_gamma_p(alpha, z),
        probability,
        (alpha * beta).max(1.0),
    )
    .ok_or(ExcelError::Num)?;
    let value = shape * beta;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_gamma_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let alpha = required_number(ctx, args, 1)?;
    let beta = required_number(ctx, args, 2)?;
    finite_or_num(gamma_inverse(probability, alpha, beta)?)
}

fn beta_standard(
    x: f64,
    alpha: f64,
    beta: f64,
    cumulative: bool,
    lower: f64,
    upper: f64,
) -> Result<f64, ExcelError> {
    if !positive_finite(alpha) || !positive_finite(beta) || upper <= lower {
        return Err(ExcelError::Num);
    }
    if x < lower || x > upper {
        return Err(ExcelError::Num);
    }
    let span = upper - lower;
    let z = (x - lower) / span;
    let value = if cumulative {
        special::regularized_beta_i(z, alpha, beta)
    } else if z == 0.0 {
        if alpha > 1.0 {
            0.0
        } else if (alpha - 1.0).abs() <= f64::EPSILON {
            beta / span
        } else {
            return Err(ExcelError::Num);
        }
    } else if z == 1.0 {
        if beta > 1.0 {
            0.0
        } else if (beta - 1.0).abs() <= f64::EPSILON {
            alpha / span
        } else {
            return Err(ExcelError::Num);
        }
    } else {
        let log_pdf = (alpha - 1.0) * z.ln() + (beta - 1.0) * (1.0 - z).ln()
            - special::ln_beta(alpha, beta)
            - span.ln();
        log_pdf.exp()
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_beta_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let alpha = required_number(ctx, args, 1)?;
    let beta = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    let lower = if is_missing_slot(args, 4) {
        0.0
    } else {
        required_number(ctx, args, 4)?
    };
    let upper = if is_missing_slot(args, 5) {
        1.0
    } else {
        required_number(ctx, args, 5)?
    };
    finite_or_num(beta_standard(x, alpha, beta, cumulative, lower, upper)?)
}

pub(super) fn fn_betadist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let alpha = required_number(ctx, args, 1)?;
    let beta = required_number(ctx, args, 2)?;
    let lower = if is_missing_slot(args, 3) {
        0.0
    } else {
        required_number(ctx, args, 3)?
    };
    let upper = if is_missing_slot(args, 4) {
        1.0
    } else {
        required_number(ctx, args, 4)?
    };
    finite_or_num(beta_standard(x, alpha, beta, true, lower, upper)?)
}

fn beta_inverse(
    probability: f64,
    alpha: f64,
    beta: f64,
    lower: f64,
    upper: f64,
) -> Result<f64, ExcelError> {
    if !positive_finite(alpha) || !positive_finite(beta) || upper <= lower {
        return Err(ExcelError::Num);
    }
    if !half_open_probability(probability) {
        return Err(ExcelError::Num);
    }
    if probability == 1.0 {
        return Ok(upper);
    }
    let y = invert_bounded(|z| special::regularized_beta_i(z, alpha, beta), probability)
        .ok_or(ExcelError::Num)?;
    let value = lower + y * (upper - lower);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_beta_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let alpha = required_number(ctx, args, 1)?;
    let beta = required_number(ctx, args, 2)?;
    let lower = if is_missing_slot(args, 3) {
        0.0
    } else {
        required_number(ctx, args, 3)?
    };
    let upper = if is_missing_slot(args, 4) {
        1.0
    } else {
        required_number(ctx, args, 4)?
    };
    finite_or_num(beta_inverse(probability, alpha, beta, lower, upper)?)
}

fn chi_square_distribution(x: f64, df: f64, cumulative: bool) -> Result<f64, ExcelError> {
    if x < 0.0 || !positive_finite(df) {
        return Err(ExcelError::Num);
    }
    let alpha = df / 2.0;
    let value = if cumulative {
        special::regularized_gamma_p(alpha, x / 2.0)
    } else if x == 0.0 {
        if alpha > 1.0 {
            0.0
        } else if (alpha - 1.0).abs() <= f64::EPSILON {
            0.5
        } else {
            return Err(ExcelError::Num);
        }
    } else {
        ((alpha - 1.0) * x.ln() - x / 2.0 - alpha * 2.0_f64.ln() - special::ln_gamma(alpha)).exp()
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_chisq_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    let cumulative = required_bool(ctx, args, 2)?;
    finite_or_num(chi_square_distribution(x, df, cumulative)?)
}

fn chi_square_right_tail(x: f64, df: f64) -> Result<f64, ExcelError> {
    if x < 0.0 || !positive_finite(df) {
        return Err(ExcelError::Num);
    }
    let value = special::regularized_gamma_q(df / 2.0, x / 2.0);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_chisq_dist_rt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(chi_square_right_tail(x, df)?)
}

fn chi_square_inverse_left(probability: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) || probability < 0.0 || probability > 1.0 {
        return Err(ExcelError::Num);
    }
    if probability == 0.0 {
        return Ok(0.0);
    }
    if probability == 1.0 {
        return Err(ExcelError::Num);
    }
    let shape = invert_increasing(
        |x| special::regularized_gamma_p(df / 2.0, x / 2.0),
        probability,
        df.max(1.0),
    )
    .ok_or(ExcelError::Num)?;
    if shape.is_finite() {
        Ok(shape)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_chisq_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(chi_square_inverse_left(probability, df)?)
}

fn chi_square_inverse_right(probability: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) || probability < 0.0 || probability > 1.0 {
        return Err(ExcelError::Num);
    }
    if probability == 1.0 {
        return Ok(0.0);
    }
    if probability == 0.0 {
        return Err(ExcelError::Num);
    }
    chi_square_inverse_left(1.0 - probability, df)
}

pub(super) fn fn_chisq_inv_rt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(chi_square_inverse_right(probability, df)?)
}

fn t_pdf(x: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) {
        return Err(ExcelError::Num);
    }
    let log = special::ln_gamma((df + 1.0) / 2.0)
        - special::ln_gamma(df / 2.0)
        - 0.5 * (df * std::f64::consts::PI).ln()
        - 0.5 * (df + 1.0) * (1.0 + x * x / df).ln();
    let value = log.exp();
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn t_two_tailed_upper(x: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) {
        return Err(ExcelError::Num);
    }
    let denominator = df + x * x;
    if denominator == 0.0 {
        return Ok(1.0);
    }
    let z = df / denominator;
    let value = special::regularized_beta_i(z, df / 2.0, 0.5);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn t_cdf(x: f64, df: f64) -> Result<f64, ExcelError> {
    let tail = t_two_tailed_upper(x, df)?;
    if x >= 0.0 {
        Ok(1.0 - 0.5 * tail)
    } else {
        Ok(0.5 * tail)
    }
}

pub(super) fn t_right_tail(x: f64, df: f64) -> Result<f64, ExcelError> {
    let tail = t_two_tailed_upper(x, df)?;
    if x >= 0.0 {
        Ok(0.5 * tail)
    } else {
        Ok(1.0 - 0.5 * tail)
    }
}

pub(super) fn fn_t_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    let cumulative = required_bool(ctx, args, 2)?;
    let value = if cumulative {
        t_cdf(x, df)?
    } else {
        t_pdf(x, df)?
    };
    finite_or_num(value)
}

pub(super) fn fn_t_dist_rt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(t_right_tail(x, df)?)
}

pub(super) fn fn_t_dist_2t(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    if x < 0.0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(t_two_tailed_upper(x, df)?)
}

pub(super) fn fn_tdist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    let tails = required_integer(ctx, args, 2)?;
    if x < 0.0 || !positive_finite(df) {
        return Err(ExcelError::Num.into());
    }
    let value = match tails {
        1 => t_right_tail(x, df)?,
        2 => t_two_tailed_upper(x, df)?,
        _ => return Err(ExcelError::Num.into()),
    };
    finite_or_num(value)
}

fn t_positive_quantile(survival_target: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) || !half_open_upper(survival_target, 0.5) {
        return Err(ExcelError::Num);
    }
    if (survival_target - 0.5).abs() <= f64::EPSILON {
        return Ok(0.0);
    }
    let value = invert_decreasing(|x| t_right_tail(x, df).unwrap_or(f64::NAN), survival_target)
        .ok_or(ExcelError::Num)?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_t_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    if !open_probability(probability) || !positive_finite(df) {
        return Err(ExcelError::Num.into());
    }
    let value = if (probability - 0.5).abs() <= f64::EPSILON {
        0.0
    } else if probability < 0.5 {
        -t_positive_quantile(probability, df)?
    } else {
        t_positive_quantile(1.0 - probability, df)?
    };
    finite_or_num(value)
}

pub(super) fn t_inv_two_tailed(probability: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) || !half_open_probability(probability) {
        return Err(ExcelError::Num);
    }
    if probability == 1.0 {
        return Ok(0.0);
    }
    t_positive_quantile(probability / 2.0, df)
}

pub(super) fn fn_t_inv_2t(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(t_inv_two_tailed(probability, df)?)
}

pub(super) fn fn_tinv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(t_inv_two_tailed(probability, df)?)
}

pub(super) fn f_cdf_value(x: f64, df1: f64, df2: f64) -> Result<f64, ExcelError> {
    if x < 0.0 || !positive_finite(df1) || !positive_finite(df2) {
        return Err(ExcelError::Num);
    }
    if x == 0.0 {
        return Ok(0.0);
    }
    if !x.is_finite() {
        return Ok(1.0);
    }
    let numerator = df1 * x;
    let z = if numerator.is_finite() {
        numerator / (numerator + df2)
    } else {
        1.0
    };
    let value = special::regularized_beta_i(z, df1 / 2.0, df2 / 2.0);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn f_right_tail(x: f64, df1: f64, df2: f64) -> Result<f64, ExcelError> {
    if x < 0.0 || !positive_finite(df1) || !positive_finite(df2) {
        return Err(ExcelError::Num);
    }
    if x == 0.0 {
        return Ok(1.0);
    }
    if !x.is_finite() {
        return Ok(0.0);
    }
    let numerator = df1 * x;
    let z = if numerator.is_finite() {
        numerator / (numerator + df2)
    } else {
        1.0
    };
    let value = special::regularized_beta_i(1.0 - z, df2 / 2.0, df1 / 2.0);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn f_pdf_value(x: f64, df1: f64, df2: f64) -> Result<f64, ExcelError> {
    if x < 0.0 || !positive_finite(df1) || !positive_finite(df2) {
        return Err(ExcelError::Num);
    }
    if x == 0.0 {
        if (df1 - 2.0).abs() <= f64::EPSILON {
            return Ok(1.0);
        }
        if df1 > 2.0 {
            return Ok(0.0);
        }
        return Err(ExcelError::Num);
    }
    let log_pdf = 0.5 * df1 * (df1 * x).ln() + 0.5 * df2 * df2.ln()
        - 0.5 * (df1 + df2) * (df1 * x + df2).ln()
        - x.ln()
        - special::ln_beta(df1 / 2.0, df2 / 2.0);
    let value = log_pdf.exp();
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_f_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df1 = required_number(ctx, args, 1)?;
    let df2 = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    let value = if cumulative {
        f_cdf_value(x, df1, df2)?
    } else {
        f_pdf_value(x, df1, df2)?
    };
    finite_or_num(value)
}

pub(super) fn fn_f_dist_rt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df1 = required_number(ctx, args, 1)?;
    let df2 = required_number(ctx, args, 2)?;
    finite_or_num(f_right_tail(x, df1, df2)?)
}

fn f_inverse_left(probability: f64, df1: f64, df2: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df1) || !positive_finite(df2) || probability < 0.0 || probability > 1.0 {
        return Err(ExcelError::Num);
    }
    if probability == 0.0 {
        return Ok(0.0);
    }
    if probability == 1.0 {
        return Err(ExcelError::Num);
    }
    let value = invert_increasing(
        |x| f_cdf_value(x, df1, df2).unwrap_or(f64::NAN),
        probability,
        df2.max(1.0),
    )
    .ok_or(ExcelError::Num)?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_f_inv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df1 = required_number(ctx, args, 1)?;
    let df2 = required_number(ctx, args, 2)?;
    finite_or_num(f_inverse_left(probability, df1, df2)?)
}

pub(super) fn fn_f_inv_rt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df1 = required_number(ctx, args, 1)?;
    let df2 = required_number(ctx, args, 2)?;
    if !positive_finite(df1) || !positive_finite(df2) || probability < 0.0 || probability > 1.0 {
        return Err(ExcelError::Num.into());
    }
    if probability == 1.0 {
        return Ok(Value::Number(0.0));
    }
    if probability == 0.0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(f_inverse_left(1.0 - probability, df1, df2)?)
}

pub(super) fn fn_expon_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let lambda = required_number(ctx, args, 1)?;
    let cumulative = required_bool(ctx, args, 2)?;
    if x < 0.0 || !positive_finite(lambda) {
        return Err(ExcelError::Num.into());
    }
    let value = if cumulative {
        1.0 - (-lambda * x).exp()
    } else {
        lambda * (-lambda * x).exp()
    };
    finite_or_num(value)
}

pub(super) fn fn_weibull_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let alpha = required_number(ctx, args, 1)?;
    let beta = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    if x < 0.0 || !positive_finite(alpha) || !positive_finite(beta) {
        return Err(ExcelError::Num.into());
    }
    let value = if cumulative {
        if x == 0.0 {
            0.0
        } else {
            1.0 - (-(x / beta).powf(alpha)).exp()
        }
    } else if x == 0.0 {
        if alpha < 1.0 {
            return Err(ExcelError::Num.into());
        }
        if (alpha - 1.0).abs() <= f64::EPSILON {
            alpha / beta
        } else {
            0.0
        }
    } else {
        alpha / beta * (x / beta).powf(alpha - 1.0) * (-(x / beta).powf(alpha)).exp()
    };
    finite_or_num(value)
}

// Subtract first to preserve nearby values. For opposite extremes the
// difference can overflow even when the standardized distance is small.
fn location_scale(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<(f64, f64, bool)> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let scale = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    if !positive_finite(scale) {
        return Err(ExcelError::Num.into());
    }
    let delta = x - mean;
    let z = if delta.is_finite() {
        delta / scale
    } else {
        x / scale - mean / scale
    };
    Ok((z, scale, cumulative))
}

pub(super) fn fn_logistic_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (z, scale, cumulative) = location_scale(ctx, args)?;
    let e = (-z.abs()).exp();
    let value = if cumulative {
        (if z >= 0.0 { 1.0 } else { e }) / (1.0 + e)
    } else {
        // For a small scale the density can be representable even
        // when the unscaled exponential has underflowed.
        if e < f64::MIN_POSITIVE {
            (-z.abs() - scale.ln()).exp()
        } else {
            e / (1.0 + e).powi(2) / scale
        }
    };
    finite_or_num(value)
}

pub(super) fn fn_laplace_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (z, scale, cumulative) = location_scale(ctx, args)?;
    let tail = 0.5 * (-z.abs()).exp();
    finite_or_num(if !cumulative {
        if tail < f64::MIN_POSITIVE {
            (-z.abs() - scale.ln() - std::f64::consts::LN_2).exp()
        } else {
            tail / scale
        }
    } else if z < 0.0 {
        tail
    } else {
        1.0 - tail
    })
}

pub(super) fn fn_uniform_dist(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let minimum = required_number(ctx, args, 1)?;
    let maximum = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    if maximum <= minimum || x < minimum || x > maximum {
        return Err(ExcelError::Num.into());
    }
    let factor = if (maximum - minimum).is_finite() {
        1.0
    } else {
        0.5
    };
    let span = maximum * factor - minimum * factor;
    let value = if cumulative {
        (x * factor - minimum * factor) / span
    } else {
        factor / span
    };
    finite_or_num(value)
}
