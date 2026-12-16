use super::*;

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
