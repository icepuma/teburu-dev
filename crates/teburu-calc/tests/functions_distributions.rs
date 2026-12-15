//! M6-11 distribution, hypothesis-test, regression, and accuracy tests.
//!
//! Reference values were derived independently (closed forms, standard
//! statistical tables, or Python numerical integration) and are not snapshots
//! of this implementation. Tolerance policy (`PARITY-NOTES.md` STAT-001):
//! closed-form density/CDF checks use relative tolerance `1e-9`; inverse
//! round-trips use `1e-8`; extreme-tail checks assert finiteness/bounds
//! rather than exact sub-ulp digits.

mod common;

use common::Fixture;
use teburu_calc::special;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn array_parts(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn assert_close_tol(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn array_numbers(value: &Value) -> Vec<f64> {
    let (_, _, values) = array_parts(value);
    values
        .into_iter()
        .map(|value| match value {
            Value::Number(number) => number,
            other => panic!("expected number array, got {other:?}"),
        })
        .collect()
}

fn special_cdf_kernel_test() {
    assert_close_tol(special::ln_gamma(10.0), 362_880.0_f64.ln(), 1e-12);
    assert_close_tol(special::gamma(5.0), 24.0, 1e-12);
    assert_close_tol(special::erf(1.0), 0.842_700_792_949_714_9, 1e-12);
    assert_close_tol(special::erfc(1.0), 0.157_299_207_050_285_1, 1e-12);
    assert_close_tol(special::normal_cdf(1.96), 0.975_002_104_851_779_5, 1e-12);
    assert_close_tol(
        special::normal_quantile(0.975),
        1.959_963_984_540_054,
        1e-12,
    );
    assert_close_tol(
        special::regularized_gamma_p(3.0, 1.0),
        1.0 - 2.5 * (-1.0_f64).exp(),
        1e-12,
    );
    assert_close_tol(special::regularized_beta_i(0.5, 2.0, 3.0), 0.6875, 1e-12);
    assert!(special::gamma(-2.0).is_nan());
    assert!(special::normal_quantile(1.0).is_nan());
}

#[test]
fn special_kernel_precision_and_domain() {
    special_cdf_kernel_test();
}

#[test]
fn norm_dist_modern_and_legacy_cdf_pdf() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.DIST(42,40,1.5,TRUE)"),
        0.908_788_780_274_132_1,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.DIST(42,40,1.5,FALSE)"),
        0.109_340_049_783_995_77,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORMDIST(42,40,1.5,TRUE)"),
        0.908_788_780_274_132_1,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORMDIST(42,40,1.5,FALSE)"),
        0.109_340_049_783_995_77,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.DIST(0,0,0,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn norm_inv_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.INV(0.9087887802741321,40,1.5)"),
        42.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORMINV(0.9087887802741321,40,1.5)"),
        42.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.INV(0.95,0,1)"),
        1.644_853_626_951_472_2,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.INV(0,0,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.INV(1,0,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.INV(0.5,0,-1)"),
        ExcelError::Num
    );
}

#[test]
fn norm_s_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.S.DIST(1.96,TRUE)"),
        0.975_002_104_851_779_5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.S.DIST(1.96,FALSE)"),
        0.058_440_944_333_451_476,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORMSDIST(1.96)"),
        0.975_002_104_851_779_5,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORMSDIST(1.96,TRUE)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.S.DIST(1.96)"),
        ExcelError::Value
    );
}

#[test]
fn norm_s_inv_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=NORM.S.INV(0.975)"),
        1.959_963_984_540_054,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NORMSINV(0.975)"),
        1.959_963_984_540_054,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.S.INV(0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORMSINV(1)"),
        ExcelError::Num
    );
}

#[test]
fn lognormal_distributions_and_inverses() {
    let fixture = Fixture::new(&["Sheet1"]);
    let cdf = fixture.eval_number("Sheet1", "=LOGNORM.DIST(4,3.5,1.2,TRUE)");
    assert_close(cdf, 0.039_083_555_706_800_5);
    assert_close(
        fixture.eval_number("Sheet1", "=LOGNORMDIST(4,3.5,1.2)"),
        cdf,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=LOGNORM.INV(0.0390835557068005,3.5,1.2)"),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=LOGINV(0.0390835557068005,3.5,1.2)"),
        4.0,
    );
    assert!(fixture.eval_number("Sheet1", "=LOGNORM.DIST(4,3.5,1.2,FALSE)") > 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=LOGNORM.DIST(0,0,1,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LOGNORM.INV(0.5,0,-1)"),
        ExcelError::Num
    );
}

#[test]
fn phi_and_gauss_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=PHI(0)"),
        0.398_942_280_401_432_7,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PHI(1.96)"),
        0.058_440_944_333_451_476,
    );
    assert_close(fixture.eval_number("Sheet1", "=GAUSS(0)"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=GAUSS(1.96)"),
        0.475_002_104_851_779_5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAUSS(-1.96)"),
        -0.475_002_104_851_779_5,
    );
}

#[test]
fn gamma_and_log_gamma_functions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=GAMMA(5)"), 24.0);
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMA(0.5)"),
        std::f64::consts::PI.sqrt(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMA(-0.5)"),
        -2.0 * std::f64::consts::PI.sqrt(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMALN(10)"),
        362_880.0_f64.ln(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMALN.PRECISE(10)"),
        362_880.0_f64.ln(),
    );
    assert_eq!(fixture.eval_error("Sheet1", "=GAMMA(0)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=GAMMA(-2)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=GAMMALN(0)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=GAMMA(200)"), ExcelError::Num);
}

#[test]
fn gamma_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMA.DIST(2,3,2,TRUE)"),
        0.080_301_397_071_394_19,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMA.DIST(2,3,2,FALSE)"),
        0.091_969_860_292_860_64,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMADIST(2,3,2,TRUE)"),
        0.080_301_397_071_394_19,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GAMMA.DIST(-1,3,2,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GAMMA.DIST(1,0,2,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn gamma_inv_modern_and_legacy_round_trip() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMA.INV(0.08030139707139419,3,2)"),
        2.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=GAMMAINV(0.08030139707139419,3,2)"),
        2.0,
    );
    let roundtrip = fixture.eval_number("Sheet1", "=GAMMA.DIST(GAMMA.INV(0.7,4,1.5),4,1.5,TRUE)");
    assert_close_tol(roundtrip, 0.7, 1e-8);
    assert_eq!(
        fixture.eval_error("Sheet1", "=GAMMA.INV(0,3,2)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GAMMA.INV(1,3,2)"),
        ExcelError::Num
    );
}

#[test]
fn beta_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=BETA.DIST(0.5,2,3,TRUE)"),
        0.6875,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BETA.DIST(0.5,2,3,FALSE)"),
        1.5,
    );
    assert_close(fixture.eval_number("Sheet1", "=BETADIST(0.5,2,3)"), 0.6875);
    assert_close(
        fixture.eval_number("Sheet1", "=BETA.DIST(0.3,2,5,TRUE)"),
        0.579_825,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BETA.DIST(2,2,3,TRUE,1,3)"),
        0.6875,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BETADIST(2,2,3,1,3)"),
        0.6875,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BETA.DIST(1.5,2,3,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BETA.DIST(0.5,0,3,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn beta_inv_modern_and_legacy_offset_bounds() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=BETA.INV(0.6875,2,3)"), 0.5);
    assert_close(fixture.eval_number("Sheet1", "=BETAINV(0.6875,2,3)"), 0.5);
    assert_close(
        fixture.eval_number("Sheet1", "=BETA.INV(0.6875,2,3,1,3)"),
        2.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=BETA.INV(1,2,3,1,3)"), 3.0);
    let roundtrip = fixture.eval_number("Sheet1", "=BETA.DIST(BETA.INV(0.4,2.5,4),2.5,4,TRUE)");
    assert_close_tol(roundtrip, 0.4, 1e-8);
    assert_eq!(
        fixture.eval_error("Sheet1", "=BETA.INV(0,2,3)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BETA.INV(0.5,2,3,3,1)"),
        ExcelError::Num
    );
}

#[test]
fn chi_square_distributions_and_legacy_names() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=CHISQ.DIST(3,2,TRUE)"),
        0.776_869_839_851_570_2,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CHISQ.DIST(3,2,FALSE)"),
        0.111_565_080_074_214_91,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CHISQ.DIST.RT(3,2)"),
        0.223_130_160_148_429_82,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CHIDIST(3,2)"),
        0.223_130_160_148_429_82,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.DIST(-1,2,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.DIST(1,0,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn chi_square_inverses_and_legacy_names() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=CHISQ.INV(0.7768698398515702,2)"),
        3.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CHISQ.INV.RT(0.22313016014842982,2)"),
        3.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CHIINV(0.22313016014842982,2)"),
        3.0,
    );
    assert_eq!(fixture.eval_number("Sheet1", "=CHISQ.INV(0,2)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CHISQ.INV.RT(1,2)"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.INV(1,2)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.INV.RT(0,2)"),
        ExcelError::Num
    );
    let roundtrip = fixture.eval_number("Sheet1", "=CHISQ.DIST(CHISQ.INV(0.35,5),5,TRUE)");
    assert_close_tol(roundtrip, 0.35, 1e-8);
}

#[test]
fn chi_square_test_independence() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=CHISQ.TEST({58,35;11,25;10,23},{45.35,47.65;17.56,18.44;16.09,16.91})",
        ),
        0.000_308_192_017_008_309_36,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=CHITEST({58,35;11,25;10,23},{45.35,47.65;17.56,18.44;16.09,16.91})",
        ),
        0.000_308_192_017_008_309_36,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CHISQ.TEST({10,20},{10,20})"),
        1.0,
    );
}

#[test]
fn chi_square_test_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.TEST({1,2},{1,2;3,4})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.TEST({1},{0})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.TEST({1},{2})"),
        ExcelError::Na
    );
}

#[test]
fn t_distribution_pdf_cdf_and_tails() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=T.DIST(0,10,TRUE)"), 0.5);
    assert_close(
        fixture.eval_number("Sheet1", "=T.DIST(0,10,FALSE)"),
        0.389_108_383_966_031_6,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=T.DIST(2,10,TRUE)"),
        0.963_305_982_614_630_2,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=T.DIST(-2,10,TRUE)"),
        0.036_694_017_385_369_76,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=T.DIST.RT(2.228138852,10)"),
        0.025,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=T.DIST.2T(2.228138852,10)"),
        0.05,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TDIST(2.228138852,10,1)"),
        0.025,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TDIST(2.228138852,10,2)"),
        0.05,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.DIST.2T(-1,10)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TDIST(-1,10,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TDIST(1,10,3)"),
        ExcelError::Num
    );
}

#[test]
fn t_inverses_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=T.INV(0.975,10)"),
        2.228_138_852_2,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=T.INV.2T(0.05,10)"),
        2.228_138_852_2,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TINV(0.05,10)"),
        2.228_138_852_2,
    );
    assert_close(fixture.eval_number("Sheet1", "=T.INV.2T(1,10)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=T.INV(0.5,10)"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.INV(0,10)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.INV.2T(0,10)"),
        ExcelError::Num
    );
    let roundtrip = fixture.eval_number("Sheet1", "=T.DIST(T.INV(0.83,7),7,TRUE)");
    assert_close_tol(roundtrip, 0.83, 1e-8);
}

#[test]
fn t_test_paired_and_one_two_tailed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let a = "{3,4,5,8,9,1,2,4,5}";
    let b = "{6,19,3,2,14,4,5,17,1}";
    assert_close(
        fixture.eval_number("Sheet1", &format!("=T.TEST({a},{b},2,1)")),
        0.196_015_784_919_789_66,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=TTEST({a},{b},2,1)")),
        0.196_015_784_919_789_66,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=T.TEST({b},{a},1,1)")),
        0.098_007_892_459_894_83,
    );
}

#[test]
fn t_test_two_sample_equal_and_unequal_variance() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=T.TEST({1,2,3},{4,5,6},2,2)"),
        0.021_311_641_128_756_754,
    );
    assert_close_tol(
        fixture.eval_number("Sheet1", "=T.TEST({1,2,3,4},{4,5,6},2,3)"),
        0.034_647_553_288_285_685,
        1e-8,
    );
}

#[test]
fn t_test_errors_and_validation() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.TEST({1,2,3},{1,2,3},3,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.TEST({1,2,3},{1,2,3},2,4)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.TEST({1,2,3},{1,2},2,1)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.TEST({1},{2},2,1)"),
        ExcelError::Div0
    );
}

#[test]
fn f_distribution_pdf_cdf_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=F.DIST(2,3,4,TRUE)"),
        0.743_612_802_471_823,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=F.DIST(2,3,4,FALSE)"),
        0.139_427_400_463_466_88,
    );
    assert_close_tol(
        fixture.eval_number("Sheet1", "=F.DIST.RT(6.591382,3,4)"),
        0.05,
        1e-7,
    );
    assert_close_tol(
        fixture.eval_number("Sheet1", "=FDIST(6.591382,3,4)"),
        0.05,
        1e-7,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=F.DIST(-1,3,4,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=F.DIST(1,0,4,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn f_inverses_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close_tol(
        fixture.eval_number("Sheet1", "=F.INV(0.95,3,4)"),
        6.591_382,
        1e-4,
    );
    assert_close_tol(
        fixture.eval_number("Sheet1", "=F.INV.RT(0.05,3,4)"),
        6.591_382,
        1e-4,
    );
    assert_close_tol(
        fixture.eval_number("Sheet1", "=FINV(0.05,3,4)"),
        6.591_382,
        1e-4,
    );
    assert_eq!(fixture.eval_number("Sheet1", "=F.INV(0,3,4)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=F.INV.RT(1,3,4)"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=F.INV(1,3,4)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=F.INV.RT(0,3,4)"),
        ExcelError::Num
    );
    let roundtrip = fixture.eval_number("Sheet1", "=F.DIST(F.INV(0.42,2,6),2,6,TRUE)");
    assert_close_tol(roundtrip, 0.42, 1e-8);
}

#[test]
fn f_test_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=F.TEST({6,7,9,15,21},{20,28,31,38,40})"),
        0.648_317_846_786_176,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=FTEST({6,7,9,15,21},{20,28,31,38,40})"),
        0.648_317_846_786_176,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=F.TEST({1},{2,3})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=F.TEST({1,1},{2,3})"),
        ExcelError::Div0
    );
}

#[test]
fn binom_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST(2,5,0.5,FALSE)"),
        0.3125,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST(2,5,0.5,TRUE)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOMDIST(2,5,0.5,FALSE)"),
        0.3125,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOMDIST(2,5,0.5,TRUE)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST(0,5,0,TRUE)"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST(5,5,1,TRUE)"),
        1.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BINOM.DIST(6,5,0.5,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BINOM.DIST(1,5,1.5,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn binom_inv_and_critbinom() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=BINOM.INV(5,0.5,0.5)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=CRITBINOM(5,0.5,0.5)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=BINOM.INV(5,0.5,0.9)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=BINOM.INV(5,0.5,0)"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=BINOM.INV(5,0.5,1.5)"),
        ExcelError::Num
    );
}

#[test]
fn negbinom_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=NEGBINOM.DIST(10,5,0.25,FALSE)"),
        0.055_048_660_375_177_86,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NEGBINOM.DIST(10,5,0.25,TRUE)"),
        0.313_514_058_478_176_6,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NEGBINOMDIST(10,5,0.25)"),
        0.055_048_660_375_177_86,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NEGBINOM.DIST(1,0,0.5,FALSE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NEGBINOM.DIST(1,2,0,FALSE)"),
        ExcelError::Num
    );
}

#[test]
fn hypergeom_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=HYPGEOM.DIST(1,4,8,20,FALSE)"),
        0.363_261_093_911_248_7,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=HYPGEOM.DIST(1,4,8,20,TRUE)"),
        0.465_428_276_573_787_44,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=HYPGEOMDIST(1,4,8,20)"),
        0.363_261_093_911_248_7,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HYPGEOM.DIST(5,4,8,20,FALSE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HYPGEOM.DIST(1,21,8,20,FALSE)"),
        ExcelError::Num
    );
}

#[test]
fn poisson_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=POISSON.DIST(2,3,FALSE)"),
        0.224_041_807_655_387_75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=POISSON.DIST(2,3,TRUE)"),
        0.423_190_081_126_843_53,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=POISSON(2,3,FALSE)"),
        0.224_041_807_655_387_75,
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=POISSON.DIST(0,0,TRUE)"),
        1.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=POISSON.DIST(-1,3,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn expon_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    let cdf = 1.0 - (-2.0_f64).exp();
    let pdf = 2.0 * (-2.0_f64).exp();
    assert_close(fixture.eval_number("Sheet1", "=EXPON.DIST(1,2,TRUE)"), cdf);
    assert_close(fixture.eval_number("Sheet1", "=EXPON.DIST(1,2,FALSE)"), pdf);
    assert_close(fixture.eval_number("Sheet1", "=EXPONDIST(1,2,TRUE)"), cdf);
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXPON.DIST(-1,2,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXPON.DIST(1,0,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn weibull_dist_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=WEIBULL.DIST(2,2,3,TRUE)"),
        0.358_819_611_570_045_4,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WEIBULL.DIST(2,2,3,FALSE)"),
        0.284_969_061_524_424_25,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WEIBULL(2,2,3,TRUE)"),
        0.358_819_611_570_045_4,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=WEIBULL.DIST(-1,2,3,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn logistic_laplace_and_uniform_distributions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=LOGISTIC.DIST(1,0,2,TRUE)"),
        0.622_459_331_201_854_6,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=LOGISTIC.DIST(1,0,2,FALSE)"),
        0.117_501_856_100_797_25,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=LAPLACE.DIST(1,0,2,TRUE)"),
        0.696_734_670_143_683_3,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=LAPLACE.DIST(1,0,2,FALSE)"),
        0.151_632_664_928_158_36,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=UNIFORM.DIST(2,0,4,TRUE)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=UNIFORM.DIST(2,0,4,FALSE)"),
        0.25,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LOGISTIC.DIST(1,0,0,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LAPLACE.DIST(1,0,0,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=UNIFORM.DIST(5,0,4,TRUE)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=UNIFORM.DIST(1,4,4,TRUE)"),
        ExcelError::Num
    );
}

#[test]
fn distribution_domain_errors_never_leak_nan() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (formula, expected) in [
        ("=NORM.DIST(0,0,0,TRUE)", ExcelError::Num),
        ("=NORM.S.INV(2)", ExcelError::Num),
        ("=GAMMA(-3)", ExcelError::Num),
        ("=GAMMALN(-1)", ExcelError::Num),
        ("=CHISQ.INV.RT(-0.1,2)", ExcelError::Num),
        ("=F.INV(2,3,4)", ExcelError::Num),
        ("=T.DIST(0,0,TRUE)", ExcelError::Num),
        ("=BINOM.DIST(-1,5,0.5,TRUE)", ExcelError::Num),
        ("=HYPGEOM.DIST(1,4,8,20,TRUE,0)", ExcelError::Value),
    ] {
        assert_eq!(fixture.eval_error("Sheet1", formula), expected, "{formula}");
    }
}

#[test]
fn confidence_norm_and_t_intervals() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=CONFIDENCE.NORM(0.05,2.5,50)"),
        0.692_951_912_174_838_9,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CONFIDENCE(0.05,2.5,50)"),
        0.692_951_912_174_838_9,
    );
    assert_close_tol(
        fixture.eval_number("Sheet1", "=CONFIDENCE.T(0.05,2.5,50)"),
        0.710_492,
        1e-4,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CONFIDENCE.T(0.05,2.5,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CONFIDENCE.NORM(0,2.5,50)"),
        ExcelError::Num
    );
}

#[test]
fn z_test_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=Z.TEST({1,2,3,4},2,1)"),
        0.158_655_253_931_457_07,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ZTEST({1,2,3,4},2,1)"),
        0.158_655_253_931_457_07,
    );
    assert!(fixture.eval_number("Sheet1", "=Z.TEST({1,2,3,4},2)") > 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=Z.TEST({1,2},2,0)"),
        ExcelError::Num
    );
    let mut empty_fixture = Fixture::new(&["Sheet1"]);
    empty_fixture.set_text("Sheet1", "A1", "text");
    assert_eq!(
        empty_fixture.eval_error("Sheet1", "=Z.TEST(A1:A2,1)"),
        ExcelError::Na
    );
}

#[test]
fn slope_intercept_rsq_and_steyx() {
    let fixture = Fixture::new(&["Sheet1"]);
    let y = "{2,4,5,9}";
    let x = "{1,2,3,4}";
    assert_close(
        fixture.eval_number("Sheet1", &format!("=SLOPE({y},{x})")),
        2.2,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=INTERCEPT({y},{x})")),
        -0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=RSQ({y},{x})")),
        24.2 / 26.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=STEYX({y},{x})")),
        0.9_f64.sqrt(),
    );
}

#[test]
fn forecast_linear_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    let y = "{2,4,5,9}";
    let x = "{1,2,3,4}";
    assert_close(
        fixture.eval_number("Sheet1", &format!("=FORECAST.LINEAR(5,{y},{x})")),
        10.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=FORECAST(5,{y},{x})")),
        10.5,
    );
    let values = array_numbers(
        &fixture
            .eval("Sheet1", &format!("=FORECAST.LINEAR({{5,6}},{y},{x})"))
            .value,
    );
    assert_eq!(values.len(), 2);
    assert_close(values[0], 10.5);
    assert_close(values[1], 12.7);
}

#[test]
fn trend_linear_and_new_x() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = array_numbers(
        &fixture
            .eval("Sheet1", "=TREND({2,4,5,9},{1,2,3,4},{5,6})")
            .value,
    );
    assert_eq!(values.len(), 2);
    assert_close(values[0], 10.5);
    assert_close(values[1], 12.7);
    let (rows, cols, _) = array_parts(&fixture.eval("Sheet1", "=TREND({5;7;9;11})").value);
    assert_eq!((rows, cols), (4, 1));
    let fitted = array_numbers(&fixture.eval("Sheet1", "=TREND({5;7;9;11})").value);
    for (index, expected) in [5.0, 7.0, 9.0, 11.0].into_iter().enumerate() {
        assert_close(fitted[index], expected);
    }
}

#[test]
fn growth_and_logest_exponential_fits() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = array_numbers(
        &fixture
            .eval("Sheet1", "=GROWTH({3,6,12,24},{0,1,2,3},{4})")
            .value,
    );
    assert_eq!(values.len(), 1);
    assert_close_tol(values[0], 48.0, 1e-8);
    let coeffs = array_numbers(
        &fixture
            .eval("Sheet1", "=LOGEST({3,6,12,24},{0,1,2,3})")
            .value,
    );
    assert_eq!(coeffs.len(), 2);
    assert_close_tol(coeffs[0], 2.0, 1e-8);
    assert_close_tol(coeffs[1], 3.0, 1e-8);
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROWTH({1,0,2},{1,2,3})"),
        ExcelError::Num
    );
}

#[test]
fn linest_coefficients_and_statistics_layout() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=LINEST({2,4,5,9},{1,2,3,4},TRUE,TRUE)")
            .value,
    );
    assert_eq!((rows, cols), (5, 2));
    let numbers: Vec<f64> = values
        .iter()
        .map(|value| match value {
            Value::Number(number) => *number,
            other => panic!("expected number, got {other:?}"),
        })
        .collect();
    assert_close(numbers[0], 2.2);
    assert_close(numbers[1], -0.5);
    assert_close(numbers[2], (0.9_f64 / 5.0).sqrt());
    assert_close(numbers[3], 1.35_f64.sqrt());
    assert_close(numbers[4], 24.2 / 26.0);
    assert_close(numbers[5], 0.9_f64.sqrt());
    assert_close(numbers[6], 24.2 / 0.9);
    assert_close(numbers[7], 2.0);
    assert_close(numbers[8], 24.2);
    assert_close(numbers[9], 1.8);
    let coeffs = array_numbers(&fixture.eval("Sheet1", "=LINEST({2,4,5,9},{1,2,3,4})").value);
    assert_eq!(coeffs.len(), 2);
    assert_close(coeffs[0], 2.2);
    assert_close(coeffs[1], -0.5);
}

#[test]
fn linest_multiple_regression_and_trend_prediction() {
    let fixture = Fixture::new(&["Sheet1"]);
    let coeffs = array_numbers(
        &fixture
            .eval("Sheet1", "=LINEST({3;8;7;12},{1,0;2,1;3,0;4,1})")
            .value,
    );
    assert_eq!(coeffs.len(), 3);
    assert_close_tol(coeffs[0], 3.0, 1e-8);
    assert_close_tol(coeffs[1], 2.0, 1e-8);
    assert_close_tol(coeffs[2], 1.0, 1e-8);
    let predictions = array_numbers(
        &fixture
            .eval("Sheet1", "=TREND({3;8;7;12},{1,0;2,1;3,0;4,1},{5,1;6,0})")
            .value,
    );
    assert_eq!(predictions.len(), 2);
    assert_close_tol(predictions[0], 14.0, 1e-8);
    assert_close_tol(predictions[1], 13.0, 1e-8);
}

#[test]
fn linest_and_logest_with_const_false() {
    let fixture = Fixture::new(&["Sheet1"]);
    let coeffs = array_numbers(
        &fixture
            .eval("Sheet1", "=LINEST({2,4,6},{1,2,3},FALSE)")
            .value,
    );
    assert_eq!(coeffs.len(), 2);
    assert_close(coeffs[0], 2.0);
    assert_close(coeffs[1], 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=FORECAST.LINEAR(4,{2,4,6},{1,2,3})"),
        8.0,
    );
    let trend = array_numbers(
        &fixture
            .eval("Sheet1", "=TREND({2,4,6},{1,2,3},4,FALSE)")
            .value,
    );
    assert_eq!(trend.len(), 1);
    assert_close(trend[0], 8.0);
}

#[test]
fn regression_errors_and_degenerate_inputs() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SLOPE({1,2},{1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SLOPE({1,2,3},{5,5,5})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=INTERCEPT({1,2,3},{5,5,5})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=STEYX({1,2},{1,2})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.LINEAR(2,{1,2},{1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LINEST({1,2},{1;2;3})"),
        ExcelError::Na
    );
}

#[test]
fn regression_metadata_and_prefixed_forms() {
    let registry = teburu_calc::FunctionRegistry::with_builtins();
    for name in [
        "NORM.DIST",
        "NORM.INV",
        "NORM.S.DIST",
        "NORM.S.INV",
        "LOGNORM.DIST",
        "LOGNORM.INV",
        "PHI",
        "GAUSS",
        "GAMMA",
        "GAMMALN",
        "GAMMALN.PRECISE",
        "GAMMA.DIST",
        "GAMMA.INV",
        "BETA.DIST",
        "BETA.INV",
        "CHISQ.DIST",
        "CHISQ.DIST.RT",
        "CHISQ.INV",
        "CHISQ.INV.RT",
        "CHISQ.TEST",
        "T.DIST",
        "T.DIST.RT",
        "T.DIST.2T",
        "T.INV",
        "T.INV.2T",
        "T.TEST",
        "F.DIST",
        "F.DIST.RT",
        "F.INV",
        "F.INV.RT",
        "F.TEST",
        "BINOM.DIST",
        "BINOM.INV",
        "NEGBINOM.DIST",
        "HYPGEOM.DIST",
        "POISSON.DIST",
        "EXPON.DIST",
        "WEIBULL.DIST",
        "LOGISTIC.DIST",
        "LAPLACE.DIST",
        "UNIFORM.DIST",
        "CONFIDENCE.NORM",
        "CONFIDENCE.T",
        "Z.TEST",
        "FORECAST.LINEAR",
        "FORECAST",
        "TREND",
        "GROWTH",
        "LINEST",
        "LOGEST",
        "SLOPE",
        "INTERCEPT",
        "RSQ",
        "STEYX",
    ] {
        assert!(registry.contains(name), "missing {name}");
    }
    assert_eq!(
        registry
            .metadata("NORM.DIST")
            .expect("meta")
            .prefix
            .as_deref(),
        Some("_xlfn.")
    );
    assert_eq!(registry.metadata("NORMDIST").expect("meta").prefix, None);
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=_xlfn.NORM.DIST(42,40,1.5,TRUE)"),
        0.908_788_780_274_132_1,
    );
}

#[test]
fn extreme_values_and_inverse_roundtrip_matrix() {
    let fixture = Fixture::new(&["Sheet1"]);
    let tiny = fixture.eval_number("Sheet1", "=NORM.S.DIST(-8,TRUE)");
    assert!(tiny.is_finite() && (0.0..1e-14).contains(&tiny));
    let cdf = fixture.eval_number("Sheet1", "=NORM.S.DIST(8,TRUE)");
    assert!(cdf.is_finite() && cdf <= 1.0 && cdf > 0.999_999_999_999);
    let high = fixture.eval_number("Sheet1", "=NORM.S.INV(0.999999)");
    assert_close(high, 4.753_424_308_822_899);
    // EXPON.DIST returns 1.0 at large x (no NaN/inf).
    assert_eq!(
        fixture.eval_number("Sheet1", "=EXPON.DIST(1000,1,TRUE)"),
        1.0
    );
    let checks = [
        ("=NORM.S.DIST(NORM.S.INV(0.3),TRUE)", 0.3),
        ("=GAMMA.DIST(GAMMA.INV(0.6,2.5,1.5),2.5,1.5,TRUE)", 0.6),
        ("=BETA.DIST(BETA.INV(0.45,1.5,2.5),1.5,2.5,TRUE)", 0.45),
        ("=CHISQ.DIST(CHISQ.INV(0.62,3),3,TRUE)", 0.62),
        ("=CHISQ.DIST.RT(CHISQ.INV.RT(0.37,4),4)", 0.37),
        ("=T.DIST(T.INV(0.72,5),5,TRUE)", 0.72),
        ("=T.DIST.2T(T.INV.2T(0.18,6),6)", 0.18),
        ("=F.DIST(F.INV(0.58,2,5),2,5,TRUE)", 0.58),
        ("=F.DIST.RT(F.INV.RT(0.31,3,6),3,6)", 0.31),
    ];
    for (formula, expected) in checks {
        let actual = fixture.eval_number("Sheet1", formula);
        assert!(
            (actual - expected).abs() <= 1e-8,
            "{formula}: expected {expected}, got {actual}"
        );
    }
}

#[test]
fn deterministic_results_repeat_across_evaluations() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formulas = [
        "=NORM.S.INV(0.123456)",
        "=GAMMA.INV(0.77,4.5,2.5)",
        "=BETA.INV(0.33,2.5,3.5)",
        "=T.INV(0.81,9)",
        "=F.INV(0.65,4,7)",
        "=LINEST({2,4,5,9},{1,2,3,4},TRUE,TRUE)",
    ];
    for formula in formulas {
        let first = fixture.eval("Sheet1", formula).value;
        let second = fixture.eval("Sheet1", formula).value;
        assert_eq!(first, second, "{formula}");
    }
}

#[test]
fn fisher_fisherinv_and_standardize() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=FISHER(0.75)"),
        0.972_955_074_527_656_6,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=FISHERINV(0.9729550745276566)"),
        0.75,
    );
    assert_eq!(fixture.eval_error("Sheet1", "=FISHER(1)"), ExcelError::Num);
    assert_close(
        fixture.eval_number("Sheet1", "=STANDARDIZE(42,40,1.5)"),
        4.0 / 3.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=STANDARDIZE(1,0,0)"),
        ExcelError::Num
    );
}

#[test]
fn prob_and_binom_dist_range() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=PROB({0,1,2,3},{0.2,0.3,0.1,0.4},2)"),
        0.1,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PROB({0,1,2,3},{0.2,0.3,0.1,0.4},1,2)"),
        0.4,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PROB({0,1},{0.2,0.3},1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PROB({0,1},{0.2,0.8},0,2,0)"),
        ExcelError::Value
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST.RANGE(60,0.75,48)"),
        0.083_974_967_429_038_2,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST.RANGE(5,0.5,1,3)"),
        0.78125,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BINOM.DIST.RANGE(5,0.5,3,2)"),
        ExcelError::Num
    );
}

#[test]
fn supplemental_distributions_extremes_bounds_and_errors() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, expected) in [
        (
            "=LOGISTIC.DIST(1E308,-1E308,1E308,TRUE)",
            0.8807970779778823,
        ),
        (
            "=LOGISTIC.DIST(-1E308,1E308,1E308,TRUE)",
            0.11920292202211755,
        ),
        ("=LOGISTIC.DIST(0,0,1E308,FALSE)*1E308", 0.25),
        (
            "=LAPLACE.DIST(-1E308,1E308,1E308,TRUE)",
            0.06766764161830635,
        ),
        ("=LAPLACE.DIST(0,0,1E308,FALSE)*1E308", 0.5),
        ("=UNIFORM.DIST(0,-1E308,1E308,TRUE)", 0.5),
        ("=UNIFORM.DIST(0,-1E308,1E308,FALSE)*1E308", 0.5),
        ("=UNIFORM.DIST(3,3,7,TRUE)", 0.0),
        ("=UNIFORM.DIST(7,3,7,TRUE)", 1.0),
        ("=UNIFORM.DIST(7,3,7,FALSE)", 0.25),
    ] {
        assert_close(f.eval_number("Sheet1", formula), expected);
    }
    for name in ["LOGISTIC", "LAPLACE", "UNIFORM"] {
        for (args, error) in [
            ("1/0,0,1,TRUE", ExcelError::Div0),
            ("0,0,-1,FALSE", ExcelError::Num),
            (r#""x",0,1,TRUE"#, ExcelError::Value),
        ] {
            assert_eq!(
                f.eval_error("Sheet1", &format!("={name}.DIST({args})")),
                error
            );
        }
    }
}
