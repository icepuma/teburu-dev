use super::*;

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
