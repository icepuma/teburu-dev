//! Deterministic special functions for statistical worksheet functions.
//!
//! This module provides the shared numerical kernels used by the statistical
//! distribution, hypothesis-test, and regression functions. Everything is
//! implemented with plain IEEE-754 `f64` arithmetic and `std` elementary
//! functions only (no host math library FFI, no `rand`, no ambient state), so
//! native and wasm builds use the same code path and produce deterministic
//! results. Results are checked by the worksheet wrappers for finiteness before
//! being exposed as [`crate::value::Value`].
//!
//! Implementations follow standard textbook algorithms: Lanczos approximation
//! for `ln Γ`, the regularized incomplete gamma series/continued fraction for
//! `erf`/`erfc`/gamma/chi-square probabilities, Lentz's continued fraction for
//! the regularized incomplete beta function, and the Acklam rational
//! approximation refined with Newton/Halley steps for the standard normal
//! quantile. Domain violations return `NaN` (callers map them to `#NUM!`).
//!
//! Tolerances used by worksheet tests are documented in `PARITY-NOTES.md`
//! (`STAT-001`): approximately `1e-10` absolute or relative for distribution
//! probabilities and inverses, tightened to `1e-12` for direct closed-form
//! kernels where documented reference values are available.

use std::f64::consts::{PI, SQRT_2};

/// Square root of `2*pi`.
pub const SQRT_2PI: f64 = 2.506_628_274_631_000_5;
/// `ln(2*pi)`.
const LN_2PI: f64 = 1.837_877_066_409_345_5;
/// `ln(pi)`.
const LN_PI: f64 = 1.144_729_885_849_400_2;
/// Relative convergence tolerance for series/continued fractions.
const EPS: f64 = 1e-15;
/// Smallest denominator guard for Lentz continued fractions.
const FPMIN: f64 = 1e-300;
/// Maximum iterations for series/continued fractions.
const MAX_ITERATIONS: usize = 1000;

/// Returns the natural logarithm of the gamma function for positive `x`.
///
/// Uses the Lanczos approximation (`g = 7`, 9 coefficients). Returns `NaN`
/// for `x <= 0` or non-finite inputs; `GAMMALN`/`GAMMALN.PRECISE` validate the
/// domain in their worksheet wrappers.
#[must_use]
pub fn ln_gamma(x: f64) -> f64 {
    const COEFFICIENTS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_312e-7,
    ];
    if !x.is_finite() || x <= 0.0 {
        return f64::NAN;
    }
    if x < 0.5 {
        // Reflection: Gamma(x) Gamma(1-x) = pi / sin(pi x).
        return LN_PI - (PI * x).sin().abs().ln() - ln_gamma(1.0 - x);
    }
    let z = x - 1.0;
    let mut series = COEFFICIENTS[0];
    for (offset, coefficient) in COEFFICIENTS.iter().enumerate().skip(1) {
        series += coefficient / (z + offset as f64);
    }
    let t = z + 7.5;
    0.5 * LN_2PI + (z + 0.5) * t.ln() - t + series.ln()
}

/// Returns the gamma function `Γ(x)`.
///
/// Returns `NaN` at non-positive integers and non-finite inputs; positive
/// overflow yields infinity (worksheet wrappers map non-finite results to
/// `#NUM!`).
#[must_use]
pub fn gamma(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    if x <= 0.0 {
        if x.fract() == 0.0 {
            return f64::NAN;
        }
        let reflected = PI / ((PI * x).sin() * gamma(1.0 - x));
        return reflected;
    }
    if x > 171.624_376_956_906_9 {
        return f64::INFINITY;
    }
    ln_gamma(x).exp()
}

/// Returns the regularized lower incomplete gamma function `P(a, x)`.
///
/// Domain `a > 0`, `x >= 0`. Returns `NaN` outside the domain.
#[must_use]
pub fn regularized_gamma_p(a: f64, x: f64) -> f64 {
    if !a.is_finite() || !x.is_finite() || a <= 0.0 || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return 0.0;
    }
    if x < a + 1.0 {
        gamma_series(a, x)
    } else {
        let q = gamma_continued_fraction(a, x);
        (1.0 - q).clamp(0.0, 1.0)
    }
}

/// Returns the regularized upper incomplete gamma function `Q(a, x)`.
///
/// Domain `a > 0`, `x >= 0`. Returns `NaN` outside the domain.
#[must_use]
pub fn regularized_gamma_q(a: f64, x: f64) -> f64 {
    if !a.is_finite() || !x.is_finite() || a <= 0.0 || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return 1.0;
    }
    if x < a + 1.0 {
        let p = gamma_series(a, x);
        (1.0 - p).clamp(0.0, 1.0)
    } else {
        gamma_continued_fraction(a, x).clamp(0.0, 1.0)
    }
}

fn gamma_series(a: f64, x: f64) -> f64 {
    let mut ap = a;
    let mut sum = 1.0 / a;
    let mut delta = sum;
    for _ in 0..MAX_ITERATIONS {
        ap += 1.0;
        delta *= x / ap;
        sum += delta;
        if delta.abs() <= sum.abs() * EPS {
            break;
        }
    }
    let log_factor = -x + a * x.ln() - ln_gamma(a);
    let factor = log_factor.exp();
    (sum * factor).clamp(0.0, 1.0)
}

fn gamma_continued_fraction(a: f64, x: f64) -> f64 {
    let mut b = x + 1.0 - a;
    let mut c = 1.0 / FPMIN;
    let mut d = 1.0 / b;
    let mut h = d;
    for index in 1..=MAX_ITERATIONS {
        let i = index as f64;
        let an = -i * (i - a);
        b += 2.0;
        d = an * d + b;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = b + an / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let delta = d * c;
        h *= delta;
        if (delta - 1.0).abs() <= EPS {
            break;
        }
    }
    let log_factor = -x + a * x.ln() - ln_gamma(a);
    let factor = log_factor.exp();
    factor * h
}

/// Returns the error function `erf(x)`.
///
/// Computed via the regularized incomplete gamma function:
/// `erf(x) = sign(x) * P(1/2, x^2)`.
#[must_use]
pub fn erf(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 {
        return 0.0;
    }
    let magnitude = regularized_gamma_p(0.5, x * x);
    if x < 0.0 { -magnitude } else { magnitude }
}

/// Returns the complementary error function `erfc(x) = 1 - erf(x)`.
///
/// Uses the upper incomplete gamma function for positive arguments and
/// `1 + P(1/2, x^2)` for negative arguments to avoid cancellation.
#[must_use]
pub fn erfc(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 {
        return 1.0;
    }
    if x > 0.0 {
        regularized_gamma_q(0.5, x * x)
    } else {
        (1.0 + regularized_gamma_p(0.5, x * x)).clamp(0.0, 2.0)
    }
}

/// Returns the standard normal probability density `φ(x)`.
#[must_use]
pub fn normal_pdf(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    (-0.5 * x * x).exp() / SQRT_2PI
}

/// Returns the standard normal cumulative distribution `Φ(x)`.
#[must_use]
pub fn normal_cdf(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == f64::INFINITY {
        return 1.0;
    }
    if x == f64::NEG_INFINITY {
        return 0.0;
    }
    0.5 * erfc(-x / SQRT_2)
}

/// Returns the standard normal quantile `Φ⁻¹(p)`.
///
/// Domain `0 < p < 1`. Uses the Acklam rational approximation followed by
/// Newton refinement against [`normal_cdf`]. Returns `NaN` outside the domain.
#[must_use]
pub fn normal_quantile(p: f64) -> f64 {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return f64::NAN;
    }
    if (p - 0.5).abs() < f64::EPSILON {
        return 0.0;
    }
    if p > 0.5 {
        return -normal_quantile_lower(1.0 - p);
    }
    normal_quantile_lower(p)
}

fn normal_quantile_lower(p: f64) -> f64 {
    // `p <= 0.5`, solution `x <= 0`.
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    let low = 0.02425;
    let mut x = if p < low {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    };
    for _ in 0..4 {
        let pdf = normal_pdf(x);
        if !(pdf.is_finite() && pdf > 0.0) {
            break;
        }
        let cdf = 0.5 * erfc(-x / SQRT_2);
        if !cdf.is_finite() {
            break;
        }
        let step = (cdf - p) / pdf;
        if !step.is_finite() {
            break;
        }
        x -= step;
        if step.abs() <= 1e-15 * x.abs().max(1.0) {
            break;
        }
    }
    x
}

/// Returns the natural logarithm of the beta function `ln B(a, b)`.
///
/// Domain `a > 0`, `b > 0`; returns `NaN` outside the domain.
#[must_use]
pub fn ln_beta(a: f64, b: f64) -> f64 {
    if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
        return f64::NAN;
    }
    ln_gamma(a) + ln_gamma(b) - ln_gamma(a + b)
}

/// Returns the regularized incomplete beta function `I_x(a, b)`.
///
/// Domain `a > 0`, `b > 0`, `0 <= x <= 1`. Uses symmetry and Lentz's
/// continued fraction; returns `NaN` outside the domain.
#[must_use]
pub fn regularized_beta_i(x: f64, a: f64, b: f64) -> f64 {
    if !x.is_finite() || !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
        return f64::NAN;
    }
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let log_front = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let front = log_front.exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        (front * beta_continued_fraction(a, b, x) / a).clamp(0.0, 1.0)
    } else {
        let tail = front * beta_continued_fraction(b, a, 1.0 - x) / b;
        (1.0 - tail).clamp(0.0, 1.0)
    }
}

fn beta_continued_fraction(a: f64, b: f64, x: f64) -> f64 {
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < FPMIN {
        d = FPMIN;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=MAX_ITERATIONS {
        let mf = m as f64;
        let m2 = 2.0 * mf;
        let aa = mf * (b - mf) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let delta = d * c;
        h *= delta;
        if (delta - 1.0).abs() <= EPS {
            break;
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn gamma_and_log_gamma_match_known_values() {
        assert_close(gamma(5.0), 24.0, 1e-13);
        assert_close(gamma(0.5), PI.sqrt(), 1e-13);
        assert_close(gamma(-0.5), -2.0 * PI.sqrt(), 1e-12);
        assert_close(ln_gamma(10.0), 362_880.0_f64.ln(), 1e-13);
        assert_close(ln_gamma(0.5), PI.sqrt().ln(), 1e-13);
        assert!(gamma(0.0).is_nan());
        assert!(gamma(-3.0).is_nan());
        assert!(ln_gamma(0.0).is_nan());
    }

    #[test]
    fn erf_erfc_and_normal_values() {
        assert_eq!(erf(0.0), 0.0);
        assert_eq!(erfc(0.0), 1.0);
        assert_close(erf(1.0), 0.842_700_792_949_714_9, 1e-13);
        assert_close(erfc(1.0), 0.157_299_207_050_285_1, 1e-13);
        assert_close(erf(-1.0), -0.842_700_792_949_714_9, 1e-13);
        assert_close(erfc(-1.0), 1.842_700_792_949_715, 1e-13);
        assert_close(normal_pdf(0.0), 1.0 / SQRT_2PI, 1e-14);
        assert_close(normal_cdf(0.0), 0.5, 1e-15);
        assert_close(normal_cdf(1.96), 0.975_002_104_851_787_1, 1e-12);
        assert_close(normal_quantile(0.975), 1.959_963_984_540_054, 1e-12);
        assert_close(normal_quantile(0.5), 0.0, 1e-15);
        assert_close(normal_quantile(1e-6), -4.753_424_308_822_899, 1e-11);
        assert!(normal_quantile(0.0).is_nan());
        assert!(normal_quantile(1.0).is_nan());
    }

    #[test]
    fn incomplete_gamma_and_beta_identities() {
        assert_close(regularized_gamma_p(1.0, 1.0), 1.0 - (-1.0_f64).exp(), 1e-13);
        assert_close(regularized_gamma_q(1.0, 1.0), (-1.0_f64).exp(), 1e-13);
        assert_close(
            regularized_gamma_p(2.0, 2.0),
            1.0 - 3.0 * (-2.0_f64).exp(),
            1e-13,
        );
        assert_close(regularized_beta_i(0.5, 1.0, 1.0), 0.5, 1e-14);
        assert_close(regularized_beta_i(0.25, 2.0, 3.0), 0.261_718_75, 1e-12);
        assert_close(ln_beta(2.0, 3.0), (1.0_f64 / 12.0).ln(), 1e-13);
        assert!(regularized_beta_i(0.5, 0.0, 1.0).is_nan());
    }
}
