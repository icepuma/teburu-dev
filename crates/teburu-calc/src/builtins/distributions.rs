//! M6-11 statistical distributions, inverses, and hypothesis tests.
//!
//! All probability kernels delegate to [`crate::special`] and validate their
//! domains before computing. Non-finite or out-of-domain intermediate results
//! are mapped to `#NUM!`/`#VALUE!` error values by the wrappers (never leaked as
//! NaN/infinity). Legacy compatibility names (`NORMDIST`, `NORMSDIST`,
//! `BETADIST`, `TDIST`, `CHIDIST`, `FDIST`, `CRITBINOM`, ...) are registered as
//! distinct worksheet entries with their documented legacy arities.

use std::f64::consts::SQRT_2;

use teburu_core::value::ExcelError;

use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::special;
use crate::value::Value;

use super::stat_helpers::{
    array_arg, array_numbers, finite_or_num, required_bool, required_integer, required_number,
};
use super::{meta, register_native};
use crate::helpers::is_missing_slot;

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Statistical;

    let scalar = |name: &'static str, min: usize, max: Option<usize>| {
        meta(name, min, max, cat).with_array_behavior(ArrayBehavior::Scalar)
    };
    let array_stat = |name: &'static str, min: usize, max: Option<usize>| {
        meta(name, min, max, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware)
    };

    // Normal and lognormal family (modern + compatibility entries).
    register_native(
        registry,
        scalar("NORM.DIST", 4, Some(4)),
        "NORM.DIST",
        fn_norm_dist,
    )?;
    register_native(
        registry,
        scalar("NORMDIST", 4, Some(4)),
        "NORMDIST",
        fn_norm_dist,
    )?;
    register_native(
        registry,
        scalar("NORM.INV", 3, Some(3)),
        "NORM.INV",
        fn_norm_inv,
    )?;
    register_native(
        registry,
        scalar("NORMINV", 3, Some(3)),
        "NORMINV",
        fn_norm_inv,
    )?;
    register_native(
        registry,
        scalar("NORM.S.DIST", 2, Some(2)),
        "NORM.S.DIST",
        fn_norm_s_dist,
    )?;
    register_native(
        registry,
        scalar("NORMSDIST", 1, Some(1)),
        "NORMSDIST",
        fn_normsdist,
    )?;
    register_native(
        registry,
        scalar("NORM.S.INV", 1, Some(1)),
        "NORM.S.INV",
        fn_norm_s_inv,
    )?;
    register_native(
        registry,
        scalar("NORMSINV", 1, Some(1)),
        "NORMSINV",
        fn_norm_s_inv,
    )?;
    register_native(
        registry,
        scalar("LOGNORM.DIST", 4, Some(4)),
        "LOGNORM.DIST",
        fn_lognorm_dist,
    )?;
    register_native(
        registry,
        scalar("LOGNORMDIST", 3, Some(3)),
        "LOGNORMDIST",
        fn_lognormdist,
    )?;
    register_native(
        registry,
        scalar("LOGNORM.INV", 3, Some(3)),
        "LOGNORM.INV",
        fn_lognorm_inv,
    )?;
    register_native(
        registry,
        scalar("LOGINV", 3, Some(3)),
        "LOGINV",
        fn_lognorm_inv,
    )?;
    register_native(registry, scalar("PHI", 1, Some(1)), "PHI", fn_phi)?;
    register_native(registry, scalar("GAUSS", 1, Some(1)), "GAUSS", fn_gauss)?;

    // Gamma family.
    register_native(registry, scalar("GAMMA", 1, Some(1)), "GAMMA", fn_gamma)?;
    register_native(
        registry,
        scalar("GAMMALN", 1, Some(1)),
        "GAMMALN",
        fn_gammaln,
    )?;
    register_native(
        registry,
        scalar("GAMMALN.PRECISE", 1, Some(1)),
        "GAMMALN.PRECISE",
        fn_gammaln,
    )?;
    register_native(
        registry,
        scalar("GAMMA.DIST", 4, Some(4)),
        "GAMMA.DIST",
        fn_gamma_dist,
    )?;
    register_native(
        registry,
        scalar("GAMMADIST", 4, Some(4)),
        "GAMMADIST",
        fn_gamma_dist,
    )?;
    register_native(
        registry,
        scalar("GAMMA.INV", 3, Some(3)),
        "GAMMA.INV",
        fn_gamma_inv,
    )?;
    register_native(
        registry,
        scalar("GAMMAINV", 3, Some(3)),
        "GAMMAINV",
        fn_gamma_inv,
    )?;

    // Beta family.
    register_native(
        registry,
        scalar("BETA.DIST", 4, Some(6)),
        "BETA.DIST",
        fn_beta_dist,
    )?;
    register_native(
        registry,
        scalar("BETADIST", 3, Some(5)),
        "BETADIST",
        fn_betadist,
    )?;
    register_native(
        registry,
        scalar("BETA.INV", 3, Some(5)),
        "BETA.INV",
        fn_beta_inv,
    )?;
    register_native(
        registry,
        scalar("BETAINV", 3, Some(5)),
        "BETAINV",
        fn_beta_inv,
    )?;

    // Chi-square.
    register_native(
        registry,
        scalar("CHISQ.DIST", 3, Some(3)),
        "CHISQ.DIST",
        fn_chisq_dist,
    )?;
    register_native(
        registry,
        scalar("CHISQ.DIST.RT", 2, Some(2)),
        "CHISQ.DIST.RT",
        fn_chisq_dist_rt,
    )?;
    register_native(
        registry,
        scalar("CHIDIST", 2, Some(2)),
        "CHIDIST",
        fn_chisq_dist_rt,
    )?;
    register_native(
        registry,
        scalar("CHISQ.INV", 2, Some(2)),
        "CHISQ.INV",
        fn_chisq_inv,
    )?;
    register_native(
        registry,
        scalar("CHISQ.INV.RT", 2, Some(2)),
        "CHISQ.INV.RT",
        fn_chisq_inv_rt,
    )?;
    register_native(
        registry,
        scalar("CHIINV", 2, Some(2)),
        "CHIINV",
        fn_chisq_inv_rt,
    )?;
    register_native(
        registry,
        array_stat("CHISQ.TEST", 2, Some(2)),
        "CHISQ.TEST",
        fn_chisq_test,
    )?;
    register_native(
        registry,
        array_stat("CHITEST", 2, Some(2)),
        "CHITEST",
        fn_chisq_test,
    )?;

    // Student t.
    register_native(registry, scalar("T.DIST", 3, Some(3)), "T.DIST", fn_t_dist)?;
    register_native(
        registry,
        scalar("T.DIST.RT", 2, Some(2)),
        "T.DIST.RT",
        fn_t_dist_rt,
    )?;
    register_native(
        registry,
        scalar("T.DIST.2T", 2, Some(2)),
        "T.DIST.2T",
        fn_t_dist_2t,
    )?;
    register_native(registry, scalar("T.INV", 2, Some(2)), "T.INV", fn_t_inv)?;
    register_native(
        registry,
        scalar("T.INV.2T", 2, Some(2)),
        "T.INV.2T",
        fn_t_inv_2t,
    )?;
    register_native(registry, scalar("TDIST", 3, Some(3)), "TDIST", fn_tdist)?;
    register_native(registry, scalar("TINV", 2, Some(2)), "TINV", fn_tinv)?;
    register_native(
        registry,
        array_stat("T.TEST", 4, Some(4)),
        "T.TEST",
        fn_t_test,
    )?;
    register_native(
        registry,
        array_stat("TTEST", 4, Some(4)),
        "TTEST",
        fn_t_test,
    )?;

    // F distribution.
    register_native(registry, scalar("F.DIST", 4, Some(4)), "F.DIST", fn_f_dist)?;
    register_native(
        registry,
        scalar("F.DIST.RT", 3, Some(3)),
        "F.DIST.RT",
        fn_f_dist_rt,
    )?;
    register_native(registry, scalar("FDIST", 3, Some(3)), "FDIST", fn_f_dist_rt)?;
    register_native(registry, scalar("F.INV", 3, Some(3)), "F.INV", fn_f_inv)?;
    register_native(
        registry,
        scalar("F.INV.RT", 3, Some(3)),
        "F.INV.RT",
        fn_f_inv_rt,
    )?;
    register_native(registry, scalar("FINV", 3, Some(3)), "FINV", fn_f_inv_rt)?;
    register_native(
        registry,
        array_stat("F.TEST", 2, Some(2)),
        "F.TEST",
        fn_f_test,
    )?;
    register_native(
        registry,
        array_stat("FTEST", 2, Some(2)),
        "FTEST",
        fn_f_test,
    )?;

    // Discrete and continuous distributions.
    register_native(
        registry,
        scalar("BINOM.DIST", 4, Some(4)),
        "BINOM.DIST",
        fn_binom_dist,
    )?;
    register_native(
        registry,
        scalar("BINOMDIST", 4, Some(4)),
        "BINOMDIST",
        fn_binom_dist,
    )?;
    register_native(
        registry,
        scalar("BINOM.INV", 3, Some(3)),
        "BINOM.INV",
        fn_binom_inv,
    )?;
    register_native(
        registry,
        scalar("CRITBINOM", 3, Some(3)),
        "CRITBINOM",
        fn_binom_inv,
    )?;
    register_native(
        registry,
        scalar("NEGBINOM.DIST", 4, Some(4)),
        "NEGBINOM.DIST",
        fn_negbinom_dist,
    )?;
    register_native(
        registry,
        scalar("NEGBINOMDIST", 3, Some(3)),
        "NEGBINOMDIST",
        fn_negbinomdist,
    )?;
    register_native(
        registry,
        scalar("HYPGEOM.DIST", 5, Some(5)),
        "HYPGEOM.DIST",
        fn_hypgeom_dist,
    )?;
    register_native(
        registry,
        scalar("HYPGEOMDIST", 4, Some(4)),
        "HYPGEOMDIST",
        fn_hypgeomdist,
    )?;
    register_native(
        registry,
        scalar("POISSON.DIST", 3, Some(3)),
        "POISSON.DIST",
        fn_poisson_dist,
    )?;
    register_native(
        registry,
        scalar("POISSON", 3, Some(3)),
        "POISSON",
        fn_poisson_dist,
    )?;
    register_native(
        registry,
        scalar("EXPON.DIST", 3, Some(3)),
        "EXPON.DIST",
        fn_expon_dist,
    )?;
    register_native(
        registry,
        scalar("EXPONDIST", 3, Some(3)),
        "EXPONDIST",
        fn_expon_dist,
    )?;
    register_native(
        registry,
        scalar("WEIBULL.DIST", 4, Some(4)),
        "WEIBULL.DIST",
        fn_weibull_dist,
    )?;
    register_native(
        registry,
        scalar("WEIBULL", 4, Some(4)),
        "WEIBULL",
        fn_weibull_dist,
    )?;
    register_native(
        registry,
        scalar("LOGISTIC.DIST", 4, Some(4)),
        "LOGISTIC.DIST",
        fn_logistic_dist,
    )?;
    register_native(
        registry,
        scalar("LAPLACE.DIST", 4, Some(4)),
        "LAPLACE.DIST",
        fn_laplace_dist,
    )?;
    register_native(
        registry,
        scalar("UNIFORM.DIST", 4, Some(4)),
        "UNIFORM.DIST",
        fn_uniform_dist,
    )?;

    // Confidence intervals and z-test.
    register_native(
        registry,
        scalar("CONFIDENCE.NORM", 3, Some(3)),
        "CONFIDENCE.NORM",
        fn_confidence_norm,
    )?;
    register_native(
        registry,
        scalar("CONFIDENCE", 3, Some(3)),
        "CONFIDENCE",
        fn_confidence_norm,
    )?;
    register_native(
        registry,
        scalar("CONFIDENCE.T", 3, Some(3)),
        "CONFIDENCE.T",
        fn_confidence_t,
    )?;
    register_native(
        registry,
        array_stat("Z.TEST", 2, Some(3)),
        "Z.TEST",
        fn_z_test,
    )?;
    register_native(
        registry,
        array_stat("ZTEST", 2, Some(3)),
        "ZTEST",
        fn_z_test,
    )?;
    register_native(registry, scalar("FISHER", 1, Some(1)), "FISHER", fn_fisher)?;
    register_native(
        registry,
        scalar("FISHERINV", 1, Some(1)),
        "FISHERINV",
        fn_fisherinv,
    )?;
    register_native(
        registry,
        scalar("STANDARDIZE", 3, Some(3)),
        "STANDARDIZE",
        fn_standardize,
    )?;
    register_native(registry, array_stat("PROB", 3, Some(4)), "PROB", fn_prob)?;
    register_native(
        registry,
        scalar("BINOM.DIST.RANGE", 3, Some(4)),
        "BINOM.DIST.RANGE",
        fn_binom_dist_range,
    )?;
    Ok(())
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative_finite(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn open_probability(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value < 1.0
}

fn half_open_probability(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= 1.0
}

fn half_open_upper(value: f64, upper: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= upper
}

fn ln_comb(n: f64, k: f64) -> f64 {
    special::ln_gamma(n + 1.0) - special::ln_gamma(k + 1.0) - special::ln_gamma(n - k + 1.0)
}

fn invert_increasing<F>(mut cdf: F, target: f64, mut high: f64) -> Option<f64>
where
    F: FnMut(f64) -> f64,
{
    if !target.is_finite() || target < 0.0 || target > 1.0 {
        return None;
    }
    if target == 0.0 {
        return Some(0.0);
    }
    if high <= 0.0 {
        high = 1.0;
    }
    let mut low = 0.0;
    let mut doublings = 0usize;
    while cdf(high) < target {
        high *= 2.0;
        doublings += 1;
        if doublings > 1024 || !high.is_finite() {
            return None;
        }
    }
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
        if high - low <= 1e-14 * high.abs().max(1.0) {
            break;
        }
    }
    Some(0.5 * (low + high))
}

fn invert_decreasing<F>(mut survival: F, target: f64) -> Option<f64>
where
    F: FnMut(f64) -> f64,
{
    if !target.is_finite() || target <= 0.0 || target > 1.0 {
        return None;
    }
    let mut low = 0.0;
    let mut high = 1.0;
    let mut doublings = 0usize;
    while survival(high) > target {
        high *= 2.0;
        doublings += 1;
        if doublings > 1024 || !high.is_finite() {
            return None;
        }
    }
    for _ in 0..220 {
        let mid = 0.5 * (low + high);
        if mid == low || mid == high {
            break;
        }
        let value = survival(mid);
        if !value.is_finite() {
            return None;
        }
        if value > target {
            low = mid;
        } else {
            high = mid;
        }
        if high - low <= 1e-14 * high.abs().max(1.0) {
            break;
        }
    }
    Some(0.5 * (low + high))
}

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

fn fn_norm_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    finite_or_num(normal_distribution(x, mean, sd, cumulative)?)
}

fn fn_norm_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    if !open_probability(probability) || !positive_finite(sd) {
        return Err(ExcelError::Num.into());
    }
    let value = mean + sd * special::normal_quantile(probability);
    finite_or_num(value)
}

fn fn_norm_s_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let z = required_number(ctx, args, 0)?;
    let cumulative = required_bool(ctx, args, 1)?;
    let value = if cumulative {
        special::normal_cdf(z)
    } else {
        special::normal_pdf(z)
    };
    finite_or_num(value)
}

fn fn_normsdist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let z = required_number(ctx, args, 0)?;
    finite_or_num(special::normal_cdf(z))
}

fn fn_norm_s_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_lognorm_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    let cumulative = required_bool(ctx, args, 3)?;
    finite_or_num(lognormal_distribution(x, mean, sd, cumulative)?)
}

fn fn_lognormdist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    finite_or_num(lognormal_distribution(x, mean, sd, true)?)
}

fn fn_lognorm_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let sd = required_number(ctx, args, 2)?;
    if !open_probability(probability) || !positive_finite(sd) {
        return Err(ExcelError::Num.into());
    }
    let value = (mean + sd * special::normal_quantile(probability)).exp();
    finite_or_num(value)
}

fn fn_phi(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    finite_or_num(special::normal_pdf(x))
}

fn fn_gauss(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let z = required_number(ctx, args, 0)?;
    finite_or_num(special::normal_cdf(z) - 0.5)
}

fn fn_gamma(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    finite_or_num(special::gamma(x))
}

fn fn_gammaln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_gamma_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_gamma_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_beta_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_betadist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_beta_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_chisq_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_chisq_dist_rt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_chisq_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_chisq_inv_rt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn t_right_tail(x: f64, df: f64) -> Result<f64, ExcelError> {
    let tail = t_two_tailed_upper(x, df)?;
    if x >= 0.0 {
        Ok(0.5 * tail)
    } else {
        Ok(1.0 - 0.5 * tail)
    }
}

fn fn_t_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_t_dist_rt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(t_right_tail(x, df)?)
}

fn fn_t_dist_2t(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    if x < 0.0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(t_two_tailed_upper(x, df)?)
}

fn fn_tdist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_t_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn t_inv_two_tailed(probability: f64, df: f64) -> Result<f64, ExcelError> {
    if !positive_finite(df) || !half_open_probability(probability) {
        return Err(ExcelError::Num);
    }
    if probability == 1.0 {
        return Ok(0.0);
    }
    t_positive_quantile(probability / 2.0, df)
}

fn fn_t_inv_2t(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(t_inv_two_tailed(probability, df)?)
}

fn fn_tinv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df = required_number(ctx, args, 1)?;
    finite_or_num(t_inv_two_tailed(probability, df)?)
}

fn f_cdf_value(x: f64, df1: f64, df2: f64) -> Result<f64, ExcelError> {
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

fn f_right_tail(x: f64, df1: f64, df2: f64) -> Result<f64, ExcelError> {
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

fn fn_f_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_f_dist_rt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_f_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let probability = required_number(ctx, args, 0)?;
    let df1 = required_number(ctx, args, 1)?;
    let df2 = required_number(ctx, args, 2)?;
    finite_or_num(f_inverse_left(probability, df1, df2)?)
}

fn fn_f_inv_rt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn binomial_cdf(k: i64, trials: i64, probability: f64) -> f64 {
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

fn fn_binom_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_binom_inv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_negbinom_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_negbinomdist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
    successes: i64,
    sample: i64,
    population_successes: i64,
    population: i64,
) -> Option<f64> {
    let (lower, upper) = hypergeometric_support(sample, population, population_successes);
    if successes < lower || successes > upper {
        return None;
    }
    if upper - lower > 1_000_000 {
        return None;
    }
    let mut total = 0.0;
    for value in lower..=successes {
        total += hypergeometric_pmf(value, sample, population_successes, population);
    }
    Some(total.clamp(0.0, 1.0))
}

fn fn_hypgeom_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
        hypergeometric_cdf(sample_successes, sample, population_successes, population)
            .ok_or(ExcelError::Num)?
    } else {
        hypergeometric_pmf(sample_successes, sample, population_successes, population)
    };
    finite_or_num(value)
}

fn fn_hypgeomdist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_poisson_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_expon_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_weibull_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_logistic_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (z, scale, cumulative) = location_scale(ctx, args)?;
    let e = (-z.abs()).exp();
    let value = if cumulative {
        (if z >= 0.0 { 1.0 } else { e }) / (1.0 + e)
    } else {
        e / (1.0 + e).powi(2) / scale
    };
    finite_or_num(value)
}

fn fn_laplace_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (z, scale, cumulative) = location_scale(ctx, args)?;
    let tail = 0.5 * (-z.abs()).exp();
    finite_or_num(if !cumulative {
        tail / scale
    } else if z < 0.0 {
        tail
    } else {
        1.0 - tail
    })
}

fn fn_uniform_dist(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn confidence_parameters(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<(f64, f64, i64)> {
    let alpha = required_number(ctx, args, 0)?;
    let sd = required_number(ctx, args, 1)?;
    let size = required_integer(ctx, args, 2)?;
    if !open_probability(alpha) || !positive_finite(sd) || size < 1 {
        return Err(ExcelError::Num.into());
    }
    Ok((alpha, sd, size))
}

fn fn_confidence_norm(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (alpha, sd, size) = confidence_parameters(ctx, args)?;
    let z = special::normal_quantile(1.0 - alpha / 2.0);
    finite_or_num(z * sd / (size as f64).sqrt())
}

fn fn_confidence_t(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (alpha, sd, size) = confidence_parameters(ctx, args)?;
    if size <= 1 {
        return Err(ExcelError::Num.into());
    }
    let t = t_inv_two_tailed(alpha, (size - 1) as f64)?;
    finite_or_num(t * sd / (size as f64).sqrt())
}

fn fn_z_test(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let hypothesis = required_number(ctx, args, 1)?;
    let values = array_numbers(&array)?;
    if values.is_empty() {
        return Err(ExcelError::Na.into());
    }
    let sigma = if is_missing_slot(args, 2) {
        if values.len() < 2 {
            return Err(ExcelError::Div0.into());
        }
        let mean: f64 = values.iter().sum::<f64>() / values.len() as f64;
        let variance: f64 = values
            .iter()
            .map(|value| (value - mean) * (value - mean))
            .sum::<f64>()
            / (values.len() - 1) as f64;
        variance.sqrt()
    } else {
        required_number(ctx, args, 2)?
    };
    if !positive_finite(sigma) {
        return Err(ExcelError::Num.into());
    }
    let n = values.len() as f64;
    let mean: f64 = values.iter().sum::<f64>() / n;
    let standard_error = sigma / n.sqrt();
    if !positive_finite(standard_error) {
        return Err(ExcelError::Div0.into());
    }
    let z = (mean - hypothesis) / standard_error;
    finite_or_num(0.5 * special::erfc(z / SQRT_2))
}

fn sample_variance(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let sum: f64 = values
        .iter()
        .map(|value| (value - mean) * (value - mean))
        .sum();
    Some((sum / (values.len() - 1) as f64).max(0.0))
}

fn fn_t_test(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array1 = array_arg(ctx, args, 0)?;
    let array2 = array_arg(ctx, args, 1)?;
    let tails = required_integer(ctx, args, 2)?;
    let test_type = required_integer(ctx, args, 3)?;
    if !matches!(tails, 1 | 2) {
        return Err(ExcelError::Num.into());
    }
    if !(1..=3).contains(&test_type) {
        return Err(ExcelError::Num.into());
    }
    let (t, df) = match test_type {
        1 => {
            if array1.rows() != array2.rows() || array1.cols() != array2.cols() {
                return Err(ExcelError::Na.into());
            }
            let mut differences = Vec::new();
            for (left, right) in array1.values().iter().zip(array2.values()) {
                match (left, right) {
                    (Value::Error(error), _) | (_, Value::Error(error)) => {
                        return Err((*error).into());
                    }
                    (Value::Number(x), Value::Number(y)) => differences.push(x - y),
                    _ => {}
                }
            }
            if differences.len() < 2 {
                return Err(ExcelError::Div0.into());
            }
            let n = differences.len() as f64;
            let mean = differences.iter().sum::<f64>() / n;
            let variance = sample_variance(&differences).ok_or(ExcelError::Div0)?;
            let se = (variance / n).sqrt();
            if !positive_finite(se) {
                return Err(ExcelError::Div0.into());
            }
            (mean / se, n - 1.0)
        }
        2 | 3 => {
            let values1 = array_numbers(&array1)?;
            let values2 = array_numbers(&array2)?;
            if values1.len() < 2 || values2.len() < 2 {
                return Err(ExcelError::Div0.into());
            }
            let n1 = values1.len() as f64;
            let n2 = values2.len() as f64;
            let mean1 = values1.iter().sum::<f64>() / n1;
            let mean2 = values2.iter().sum::<f64>() / n2;
            let var1 = sample_variance(&values1).ok_or(ExcelError::Div0)?;
            let var2 = sample_variance(&values2).ok_or(ExcelError::Div0)?;
            if test_type == 2 {
                let df = n1 + n2 - 2.0;
                let pooled = ((n1 - 1.0) * var1 + (n2 - 1.0) * var2) / df;
                let se = (pooled * (1.0 / n1 + 1.0 / n2)).sqrt();
                if !positive_finite(se) {
                    return Err(ExcelError::Div0.into());
                }
                ((mean1 - mean2) / se, df)
            } else {
                let v1 = var1 / n1;
                let v2 = var2 / n2;
                let se = (v1 + v2).sqrt();
                if !positive_finite(se) {
                    return Err(ExcelError::Div0.into());
                }
                let denominator = v1 * v1 / (n1 - 1.0) + v2 * v2 / (n2 - 1.0);
                if !positive_finite(denominator) {
                    return Err(ExcelError::Div0.into());
                }
                let df = (v1 + v2) * (v1 + v2) / denominator;
                ((mean1 - mean2) / se, df)
            }
        }
        _ => return Err(ExcelError::Num.into()),
    };
    let p = if tails == 2 {
        2.0 * t_right_tail(t.abs(), df)?
    } else {
        t_right_tail(t, df)?
    };
    finite_or_num(p.clamp(0.0, 1.0))
}

fn fn_f_test(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let left = array_arg(ctx, args, 0)?;
    let right = array_arg(ctx, args, 1)?;
    let values1 = array_numbers(&left)?;
    let values2 = array_numbers(&right)?;
    let var1 = sample_variance(&values1).ok_or(ExcelError::Div0)?;
    let var2 = sample_variance(&values2).ok_or(ExcelError::Div0)?;
    if !positive_finite(var1) || !positive_finite(var2) {
        return Err(ExcelError::Div0.into());
    }
    let f = var1 / var2;
    let df1 = (values1.len() - 1) as f64;
    let df2 = (values2.len() - 1) as f64;
    let left_tail = f_cdf_value(f, df1, df2)?;
    let right_tail = f_right_tail(f, df1, df2)?;
    let p = (2.0 * left_tail.min(right_tail)).min(1.0);
    finite_or_num(p)
}

fn fn_chisq_test(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let actual = array_arg(ctx, args, 0)?;
    let expected = array_arg(ctx, args, 1)?;
    if actual.rows() != expected.rows() || actual.cols() != expected.cols() {
        return Err(ExcelError::Na.into());
    }
    let rows = actual.rows();
    let cols = actual.cols();
    let mut statistic = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let Some(actual_cell) = actual.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            let Some(expected_cell) = expected.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            let actual_value = match actual_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => *number,
                Value::Empty | Value::Missing => 0.0,
                _ => return Err(ExcelError::Value.into()),
            };
            let expected_value = match expected_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => *number,
                Value::Empty | Value::Missing => 0.0,
                _ => return Err(ExcelError::Value.into()),
            };
            if expected_value == 0.0 {
                if actual_value == 0.0 {
                    continue;
                }
                return Err(ExcelError::Div0.into());
            }
            let difference = actual_value - expected_value;
            statistic += difference * difference / expected_value;
        }
    }
    let df = if rows == 1 && cols == 1 {
        return Err(ExcelError::Na.into());
    } else if rows == 1 || cols == 1 {
        rows.max(cols) - 1
    } else {
        (rows - 1) * (cols - 1)
    };
    let p = special::regularized_gamma_q(df as f64 / 2.0, statistic / 2.0);
    finite_or_num(p)
}

fn fn_fisher(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    if !(x > -1.0 && x < 1.0) {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(0.5 * ((1.0 + x) / (1.0 - x)).ln())
}

fn fn_fisherinv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let y = required_number(ctx, args, 0)?;
    if !y.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let value = if y.abs() > 20.0 { y.signum() } else { y.tanh() };
    finite_or_num(value)
}

fn fn_standardize(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let standard_deviation = required_number(ctx, args, 2)?;
    if !positive_finite(standard_deviation) {
        return Err(ExcelError::Num.into());
    }
    finite_or_num((x - mean) / standard_deviation)
}

fn fn_prob(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x_array = array_arg(ctx, args, 0)?;
    let prob_array = array_arg(ctx, args, 1)?;
    if x_array.rows() != prob_array.rows() || x_array.cols() != prob_array.cols() {
        return Err(ExcelError::Na.into());
    }
    let lower = required_number(ctx, args, 2)?;
    let upper = if is_missing_slot(args, 3) {
        lower
    } else {
        required_number(ctx, args, 3)?
    };
    if lower > upper {
        return Err(ExcelError::Num.into());
    }
    let mut probability_total = 0.0;
    let mut selected = 0.0;
    let mut pairs = 0usize;
    for (x_value, prob_value) in x_array.values().iter().zip(prob_array.values()) {
        match (x_value, prob_value) {
            (Value::Error(error), _) | (_, Value::Error(error)) => {
                return Err((*error).into());
            }
            (Value::Number(x), Value::Number(probability)) => {
                if !(0.0..=1.0).contains(probability) {
                    return Err(ExcelError::Num.into());
                }
                pairs += 1;
                probability_total += probability;
                let matches_lower = *x >= lower;
                let matches_upper = if is_missing_slot(args, 3) {
                    (*x - lower).abs() <= f64::EPSILON
                } else {
                    *x <= upper
                };
                if matches_lower && matches_upper {
                    selected += probability;
                }
            }
            _ => {}
        }
    }
    if pairs == 0 || (probability_total - 1.0).abs() > 1e-9 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(selected)
}

fn fn_binom_dist_range(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let trials = required_integer(ctx, args, 0)?;
    let probability = required_number(ctx, args, 1)?;
    let first = required_integer(ctx, args, 2)?;
    let last = if is_missing_slot(args, 3) {
        first
    } else {
        required_integer(ctx, args, 3)?
    };
    if trials < 0
        || !(0.0..=1.0).contains(&probability)
        || first < 0
        || last < first
        || last > trials
    {
        return Err(ExcelError::Num.into());
    }
    let upper = binomial_cdf(last, trials, probability);
    let lower = if first == 0 {
        0.0
    } else {
        binomial_cdf(first - 1, trials, probability)
    };
    finite_or_num((upper - lower).clamp(0.0, 1.0))
}
