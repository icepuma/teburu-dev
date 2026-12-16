use super::*;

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
