use super::*;

#[test]
fn coupon_errors_and_end_of_month_schedule() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2011, 1, 25);
    date(&mut fixture, "A2", 2011, 11, 15);
    assert_eq!(err(&fixture, "=COUPNCD(A2,A1,2)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=COUPDAYS(A1,A2,3)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=COUPNUM(A1,A2,2,5)"), ExcelError::Num);
    let mut eom = Fixture::new(&["Sheet1"]);
    date(&mut eom, "A1", 2020, 8, 15);
    date(&mut eom, "A2", 2021, 2, 28);
    date(&mut eom, "A3", 2020, 8, 31);
    close(num(&eom, "=COUPNCD(A1,A2,2,1)"), num(&eom, "=A3"), 1e-12);
}

#[test]
fn price_yield_round_trip_and_accrued_interest() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 2, 15);
    date(&mut fixture, "A2", 2017, 11, 15);
    let price = num(&fixture, "=PRICE(A1,A2,0.0575,0.065,100,2,0)");
    assert!(price > 0.0 && price < 120.0);
    let yld = num(&fixture, &format!("=YIELD(A1,A2,0.0575,{price},100,2,0)"));
    close(yld, 0.065, 1e-8);
    date(&mut fixture, "A3", 2008, 1, 1);
    date(&mut fixture, "A4", 2008, 7, 1);
    let discount_price = num(&fixture, "=PRICEDISC(A3,A4,0.05,100,0)");
    let discount_yield = num(
        &fixture,
        &format!("=YIELDDISC(A3,A4,{discount_price},100,0)"),
    );
    close(discount_yield, 0.05 / (1.0 - 0.05 * 0.5), 1e-8);
}

#[test]
fn price_errors_and_frequency_basis_validation() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 2, 15);
    date(&mut fixture, "A2", 2017, 11, 15);
    assert_eq!(
        err(&fixture, "=PRICE(A1,A2,0.05,0.06,100,3,0)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=PRICE(A2,A1,0.05,0.06,100,2,0)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=YIELD(A1,A2,0.05,0,100,2,0)"),
        ExcelError::Num
    );
}

#[test]
fn duration_and_mduration_relationship() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2018, 1, 1);
    date(&mut fixture, "A2", 2028, 1, 1);
    let duration = num(&fixture, "=DURATION(A1,A2,0.05,0.06,2,0)");
    let modified = num(&fixture, "=MDURATION(A1,A2,0.05,0.06,2,0)");
    close(modified, duration / 1.03, 1e-9);
    assert!(duration > 7.0 && duration < 9.0);
    assert_eq!(
        err(&fixture, "=DURATION(A1,A2,-0.01,0.06,2,0)"),
        ExcelError::Num
    );
}

#[test]
fn accrint_and_accrintm_day_count() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 4, 1);
    date(&mut fixture, "A2", 2008, 6, 15);
    let months = num(&fixture, "=ACCRINTM(A1,A2,0.1,1000,3)");
    close(months, 1000.0 * 0.1 * 75.0 / 365.0, 1e-8);
    let issue = num(&fixture, "=ACCRINT(A1,A1,A2,0.1,1000,2,3,TRUE)");
    close(issue, months, 1e-8);
    assert_eq!(err(&fixture, "=ACCRINTM(A2,A1,0.1,1000)"), ExcelError::Num);
}

#[test]
fn discount_and_received_security_round_trips() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 1, 1);
    date(&mut fixture, "A2", 2008, 7, 1);
    let disc = num(&fixture, "=DISC(A1,A2,97,100,0)");
    close(disc, 0.06, 1e-9);
    let price = num(&fixture, "=PRICEDISC(A1,A2,0.06,100,0)");
    close(price, 97.0, 1e-8);
    let received = num(&fixture, "=RECEIVED(A1,A2,1000,0.06,0)");
    close(received, 1000.0 / (1.0 - 0.06 * 0.5), 1e-8);
    let invest = num(&fixture, &format!("=INTRATE(A1,A2,1000,{received},0)"));
    close(invest, 0.06 / (1.0 - 0.06 * 0.5), 1e-8);
    assert_eq!(err(&fixture, "=RECEIVED(A1,A2,1000,2,0)"), ExcelError::Num);
}

#[test]
fn pricemat_and_yieldmat_round_trip() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 2, 15);
    date(&mut fixture, "A2", 2008, 11, 15);
    date(&mut fixture, "A3", 2008, 1, 1);
    let price = num(&fixture, "=PRICEMAT(A1,A2,A3,0.05,0.06,0)");
    let yld = num(&fixture, &format!("=YIELDMAT(A1,A2,A3,0.05,{price},0)"));
    close(yld, 0.06, 1e-9);
    assert!(price > 0.0 && price < 120.0);
}

#[test]
fn tbill_equivalents_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 1, 1);
    date(&mut fixture, "A2", 2008, 7, 1);
    let price = num(&fixture, "=TBILLPRICE(A1,A2,0.06)");
    close(price, 100.0 * (1.0 - 0.06 * 182.0 / 360.0), 1e-9);
    let yield_value = num(&fixture, &format!("=TBILLYIELD(A1,A2,{price})"));
    close(yield_value, (100.0 - price) / price * 360.0 / 182.0, 1e-9);
    let eq = num(&fixture, "=TBILLEQ(A1,A2,0.06)");
    close(eq, 365.0 * 0.06 / (360.0 - 0.06 * 182.0), 1e-9);
    date(&mut fixture, "A3", 2009, 2, 1);
    assert_eq!(err(&fixture, "=TBILLPRICE(A1,A3,0.06)"), ExcelError::Num);
}

#[test]
fn effect_and_nominal_inverse() {
    let fixture = Fixture::new(&["Sheet1"]);
    let effect = num(&fixture, "=EFFECT(0.12,12)");
    close(effect, (1.01_f64).powi(12) - 1.0, 1e-12);
    let nominal = num(&fixture, &format!("=NOMINAL({effect},12)"));
    close(nominal, 0.12, 1e-9);
    assert_eq!(err(&fixture, "=EFFECT(0,12)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=NOMINAL(0.1,0)"), ExcelError::Num);
}

#[test]
fn dollarde_dollarfr_round_trip_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=DOLLARDE(1.02,16)"), 1.125, 1e-12);
    close(num(&fixture, "=DOLLARDE(1.1,32)"), 1.3125, 1e-12);
    close(num(&fixture, "=DOLLARFR(1.125,16)"), 1.02, 1e-12);
    close(num(&fixture, "=DOLLARFR(1.3125,32)"), 1.1, 1e-12);
    close(num(&fixture, "=DOLLARDE(-1.02,16)"), -1.125, 1e-12);
    assert_eq!(err(&fixture, "=DOLLARDE(1,0)"), ExcelError::Div0);
    assert_eq!(err(&fixture, "=DOLLARFR(1,-2)"), ExcelError::Num);
}

#[test]
fn odd_first_and_last_structures_round_trip() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 11, 11);
    date(&mut fixture, "A2", 2018, 3, 1);
    date(&mut fixture, "A3", 2008, 10, 15);
    date(&mut fixture, "A4", 2009, 3, 1);
    let price = num(&fixture, "=ODDFPRICE(A1,A2,A3,A4,0.0785,0.0625,100,2,1)");
    assert!(price.is_finite() && price > 0.0);
    let yld = num(
        &fixture,
        &format!("=ODDFYIELD(A1,A2,A3,A4,0.0785,{price},100,2,1)"),
    );
    close(yld, 0.0625, 1e-4);
}

#[test]
fn odd_last_structure_round_trip() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 1, 5);
    date(&mut fixture, "A2", 2008, 6, 1);
    date(&mut fixture, "A3", 2007, 12, 1);
    let price = num(&fixture, "=ODDLPRICE(A1,A2,A3,0.1,0.08,100,2,0)");
    assert!(price.is_finite() && price > 0.0);
    let yld = num(
        &fixture,
        &format!("=ODDLYIELD(A1,A2,A3,0.1,{price},100,2,0)"),
    );
    close(yld, 0.08, 1e-4);
}
