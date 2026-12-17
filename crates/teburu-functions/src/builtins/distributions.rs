//! M6-11 statistical distributions, inverses, and hypothesis tests.
//!
//! LOGISTIC.DIST and LAPLACE.DIST use location and positive scale.
//! UNIFORM.DIST accepts the closed interval between distinct ordered bounds.
//! These four-argument extensions select the CDF when cumulative is true,
//! otherwise the density. Out-of-domain inputs return `#NUM!`.
//! The special-function kernels delegate to [`teburu_calc::special`] and validate their
//! domains before computing. Non-finite or out-of-domain intermediate results
//! are mapped to `#NUM!`/`#VALUE!` error values by the wrappers (never leaked as
//! NaN/infinity). Legacy compatibility names (`NORMDIST`, `NORMSDIST`,
//! `BETADIST`, `TDIST`, `CHIDIST`, `FDIST`, `CRITBINOM`, ...) are registered as
//! distinct worksheet entries with their documented legacy arities.

mod continuous;
mod discrete;
mod hypothesis;

use continuous::{
    f_cdf_value, f_right_tail, fn_beta_dist, fn_beta_inv, fn_betadist, fn_chisq_dist,
    fn_chisq_dist_rt, fn_chisq_inv, fn_chisq_inv_rt, fn_expon_dist, fn_f_dist, fn_f_dist_rt,
    fn_f_inv, fn_f_inv_rt, fn_gamma, fn_gamma_dist, fn_gamma_inv, fn_gammaln, fn_gauss,
    fn_laplace_dist, fn_logistic_dist, fn_lognorm_dist, fn_lognorm_inv, fn_lognormdist,
    fn_norm_dist, fn_norm_inv, fn_norm_s_dist, fn_norm_s_inv, fn_normsdist, fn_phi, fn_t_dist,
    fn_t_dist_2t, fn_t_dist_rt, fn_t_inv, fn_t_inv_2t, fn_tdist, fn_tinv, fn_uniform_dist,
    fn_weibull_dist, t_right_tail,
};
use discrete::{
    binomial_cdf, fn_binom_dist, fn_binom_inv, fn_hypgeom_dist, fn_hypgeomdist, fn_negbinom_dist,
    fn_negbinomdist, fn_poisson_dist,
};
use hypothesis::{
    fn_binom_dist_range, fn_chisq_test, fn_confidence_norm, fn_confidence_t, fn_f_test, fn_fisher,
    fn_fisherinv, fn_prob, fn_standardize, fn_t_test, fn_z_test,
};

use std::f64::consts::SQRT_2;

use teburu_core::value::ExcelError;

use teburu_calc::error::FunctionResult;
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::special;
use teburu_calc::value::Value;

use super::stat_helpers::{
    array_arg, array_numbers, finite_or_num, required_bool, required_integer, required_number,
};
use super::{meta, register_native};
use teburu_calc::helpers::is_missing_slot;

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
