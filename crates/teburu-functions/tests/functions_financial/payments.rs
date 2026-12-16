use super::*;

#[test]
fn fv_zero_rate_and_documented_rate() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=FV(0,10,-200,-500)"), 2500.0, 1e-12);
    close(
        num(&fixture, "=FV(0.06/12,10,-200,-500,1)"),
        2581.4033740601,
        1e-9,
    );
}

#[test]
fn fv_pv_pmt_round_trip() {
    let fixture = Fixture::new(&["Sheet1"]);
    for rate in [0.0, 0.03, 0.08 / 12.0, 0.15] {
        for nper in [1.0, 12.0, 30.0] {
            let payment = num(&fixture, &format!("=PMT({rate},{nper},10000,0,0)"));
            let fv = num(&fixture, &format!("=FV({rate},{nper},{payment},10000,0)"));
            close(fv, 0.0, 1e-8);
            let pv = num(&fixture, &format!("=PV({rate},{nper},{payment},0,0)"));
            close(pv, 10000.0, 1e-8);
        }
    }
}

#[test]
fn pmt_documented_example() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=PMT(0.08/12,10,10000)"),
        -1037.0320893592,
        1e-9,
    );
}

#[test]
fn pv_documented_example() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=PV(0.08/12,12*20,500,0,0)"),
        -59777.1458511878,
        1e-8,
    );
}

#[test]
fn pmt_annuity_due_and_fv_type() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ordinary = num(&fixture, "=PMT(0.05,10,1000,0,0)");
    let due = num(&fixture, "=PMT(0.05,10,1000,0,1)");
    close(due, ordinary / 1.05, 1e-10);
    close(num(&fixture, "=FV(0,5,100,0,1)"), -500.0, 1e-12);
}

#[test]
fn ipmt_ppmt_sum_to_pmt_and_zero_rate() {
    let fixture = Fixture::new(&["Sheet1"]);
    for per in 1..=5 {
        let payment = num(&fixture, "=PMT(0.1,5,10000)");
        let interest = num(&fixture, &format!("=IPMT(0.1,{per},5,10000)"));
        let principal = num(&fixture, &format!("=PPMT(0.1,{per},5,10000)"));
        close(interest + principal, payment, 1e-9);
    }
    close(num(&fixture, "=IPMT(0,1,5,10000)"), 0.0, 1e-12);
}

#[test]
fn ipmt_annuity_due_first_period_is_zero() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=IPMT(0.1,1,3,1000,0,1)"), 0.0, 1e-12);
    let second = num(&fixture, "=IPMT(0.1,2,3,1000,0,1)");
    let payment = num(&fixture, "=PMT(0.1,3,1000,0,1)");
    close(second, -(1000.0 + payment) * 0.1, 1e-9);
}

#[test]
fn ipmt_ppmt_invalid_period_and_type() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(err(&fixture, "=IPMT(0.1,0,5,1000)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=IPMT(0.1,6,5,1000)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=PMT(0.1,5,1000,0,2)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=PPMT(0.1,6,5,1000)"), ExcelError::Num);
}

#[test]
fn nper_inverts_fv_and_zero_rate() {
    let fixture = Fixture::new(&["Sheet1"]);
    for rate in [0.0, 0.04, 0.1] {
        let nper = num(&fixture, &format!("=NPER({rate},-200,1000,0,0)"));
        let fv = num(&fixture, &format!("=FV({rate},{nper},-200,1000,0)"));
        close(fv, 0.0, 1e-7);
    }
    assert_eq!(err(&fixture, "=NPER(0,0,1000)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=NPER(-1,100,1000)"), ExcelError::Num);
}

#[test]
fn rate_solver_matches_pmt_and_documented_examples() {
    let fixture = Fixture::new(&["Sheet1"]);
    let rate = num(&fixture, "=RATE(48,-200,8000)");
    let payment = num(&fixture, &format!("=PMT({rate},48,8000)"));
    close(payment, -200.0, 1e-7);
    let rate2 = num(&fixture, "=RATE(12,-100,1000,0,1)");
    let payment2 = num(&fixture, &format!("=PMT({rate2},12,1000,0,1)"));
    close(payment2, -100.0, 1e-7);
}

#[test]
fn rate_zero_when_pmt_cancels() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=RATE(10,-100,1000)"), 0.0, 1e-10);
    assert_eq!(err(&fixture, "=RATE(0,-100,1000)"), ExcelError::Num);
}

#[test]
fn pduration_documented_identity() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=PDURATION(0.025,2000,2200)"),
        3.859866162622655,
        1e-9,
    );
    assert_eq!(err(&fixture, "=PDURATION(0,2000,2200)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=PDURATION(0.1,-1,2)"), ExcelError::Num);
}

#[test]
fn rri_inverts_compound_growth() {
    let fixture = Fixture::new(&["Sheet1"]);
    let rri = num(&fixture, "=RRI(10,1000,2000)");
    close((1.0 + rri).powi(10) * 1000.0, 2000.0, 1e-9);
    assert_eq!(err(&fixture, "=RRI(0,1000,2000)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=RRI(5,-1,2)"), ExcelError::Num);
}

#[test]
fn fvschedule_multiplies_rates_and_supports_arrays() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=FVSCHEDULE(1000,{0.09,0.11,0.1})"),
        1330.89,
        1e-9,
    );
    let mut sheet = Fixture::new(&["Sheet1"]);
    sheet.set_number("Sheet1", "A1", 0.05);
    sheet.set_number("Sheet1", "A2", 0.07);
    close(num(&sheet, "=FVSCHEDULE(100, A1:A2)"), 112.35, 1e-9);
    assert_eq!(err(&fixture, "=FVSCHEDULE(100,{})"), ExcelError::Value);
}

#[test]
fn cumipmt_cumprinc_identities_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let payment = num(&fixture, "=PMT(0.09/12,360,125000)");
    let interest = num(&fixture, "=CUMIPMT(0.09/12,360,125000,13,24,0)");
    let principal = num(&fixture, "=CUMPRINC(0.09/12,360,125000,13,24,0)");
    close(interest + principal, payment * 12.0, 1e-7);
    assert!(interest < 0.0 && principal < 0.0);
    assert_eq!(
        err(&fixture, "=CUMIPMT(0.09/12,360,125000,0,24,0)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=CUMPRINC(0.09/12,360,125000,13,361,0)"),
        ExcelError::Num
    );
}

#[test]
fn ispmt_documented_example() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=ISPMT(0.1/12,1,36,8000000)"),
        -64814.8148148148,
        1e-9,
    );
    assert_eq!(err(&fixture, "=ISPMT(0.1,1,0,1000)"), ExcelError::Div0);
}
