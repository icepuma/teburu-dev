use super::*;

#[test]
fn npv_discounted_order_and_documented_value() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=NPV(0.1,-10000,3000,4200,6800)"),
        1188.4434123352,
        1e-8,
    );
    close(num(&fixture, "=NPV(0,100,200)"), 300.0, 1e-12);
}

#[test]
fn npv_arrays_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 100.0);
    fixture.set_number("Sheet1", "A2", 200.0);
    close(
        num(&fixture, "=NPV(0.1,A1:A2)"),
        100.0 / 1.1 + 200.0 / 1.21,
        1e-9,
    );
    assert_eq!(err(&fixture, "=NPV(-1,100)"), ExcelError::Div0);
    assert_eq!(err(&fixture, "=NPV(0.1,1/0)"), ExcelError::Div0);
}

#[test]
fn irr_round_trip_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for (index, value) in [-10000.0, 3000.0, 4200.0, 6800.0].iter().enumerate() {
        fixture.set_number("Sheet1", &format!("A{}", index + 1), *value);
    }
    let irr = num(&fixture, "=IRR(A1:A4)");
    close(num(&fixture, &format!("=NPV({irr},A2:A4)+A1")), 0.0, 1e-6);
    assert_eq!(err(&fixture, "=IRR({100,200,300})"), ExcelError::Num);
    assert_eq!(err(&fixture, "=IRR({-100})"), ExcelError::Num);
}

#[test]
fn xnpv_and_xirr_round_trip() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2020, 1, 1);
    date(&mut fixture, "A2", 2020, 7, 1);
    date(&mut fixture, "A3", 2021, 1, 1);
    fixture.set_number("Sheet1", "B1", -1000.0);
    fixture.set_number("Sheet1", "B2", 500.0);
    fixture.set_number("Sheet1", "B3", 600.0);
    let rate = num(&fixture, "=XIRR(B1:B3,A1:A3,0.1)");
    close(
        num(&fixture, &format!("=XNPV({rate},B1:B3,A1:A3)")),
        0.0,
        1e-6,
    );
    assert_eq!(err(&fixture, "=XIRR({100,200},{1,2})"), ExcelError::Num);
    assert_eq!(err(&fixture, "=XNPV(-1,{100},{1})"), ExcelError::Num);
}

#[test]
fn mirr_property_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let mirr = num(
        &fixture,
        "=MIRR({-120000,39000,30000,21000,37000,46000},0.1,0.12)",
    );
    close(mirr, 0.1260941303, 1e-6);
    assert_eq!(err(&fixture, "=MIRR({100,200},0.1,0.1)"), ExcelError::Div0);
    assert_eq!(err(&fixture, "=MIRR({-100},0.1,0.1)"), ExcelError::Num);
}

#[test]
fn sln_and_syd_depreciation() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=SLN(30000,7500,10)"), 2250.0, 1e-12);
    assert_eq!(err(&fixture, "=SLN(100,0,0)"), ExcelError::Div0);
    let mut total = 0.0;
    for period in 1..=10 {
        total += num(&fixture, &format!("=SYD(30000,7500,10,{period})"));
    }
    close(total, 22500.0, 1e-9);
    assert_eq!(err(&fixture, "=SYD(100,0,5,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=SYD(100,0,5,6)"), ExcelError::Num);
}

#[test]
fn db_fixed_declining_rate_and_month() {
    let fixture = Fixture::new(&["Sheet1"]);
    let period1 = num(&fixture, "=DB(10000,1000,5,1)");
    close(period1, 3690.0, 1e-9);
    let period2 = num(&fixture, "=DB(10000,1000,5,2)");
    close(period2, (10000.0 - period1) * 0.369, 1e-9);
    let partial = num(&fixture, "=DB(10000,1000,5,1,6)");
    close(partial, period1 * 0.5, 1e-9);
    assert_eq!(err(&fixture, "=DB(10000,1000,5,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=DB(100,200,5,1)"), ExcelError::Num);
}

#[test]
fn ddb_declining_balance_and_salvage_floor() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=DDB(2400,300,10,1,2)"), 480.0, 1e-12);
    close(num(&fixture, "=DDB(2400,300,10,2,2)"), 384.0, 1e-12);
    close(num(&fixture, "=DDB(2400,300,10,10,2)"), 22.1225472, 1e-7);
    assert_eq!(err(&fixture, "=DDB(2400,300,10,11)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=DDB(2400,3000,10,1)"), ExcelError::Num);
}

#[test]
fn vdb_full_life_and_partial_periods() {
    let fixture = Fixture::new(&["Sheet1"]);
    let full = num(&fixture, "=VDB(2400,300,10,0,10)");
    close(full, 2100.0, 1e-6);
    let partial = num(&fixture, "=VDB(2400,300,10,0,0.5)");
    let first = num(&fixture, "=VDB(2400,300,10,0,1)");
    close(partial, first * 0.5, 1e-9);
    let no_switch = num(&fixture, "=VDB(2400,300,10,0,10,2,TRUE)");
    close(
        no_switch,
        num(&fixture, "=VDB(2400,300,10,0,10,2,FALSE)").max(0.0),
        1e-6,
    );
    assert_eq!(err(&fixture, "=VDB(100,0,5,4,3)"), ExcelError::Num);
}

#[test]
fn amorlinc_and_amordegrc_basic_and_period_zero() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 8, 19);
    date(&mut fixture, "A2", 2008, 12, 31);
    let period1 = num(&fixture, "=AMORLINC(2400,A1,A2,300,1,0.15,1)");
    close(period1, 360.0, 1e-9);
    let period0 = num(&fixture, "=AMORLINC(2400,A1,A2,300,0,0.15,1)");
    let expected0 = 2400.0 * 0.15 * (134.0 / 366.0);
    close(period0, expected0, 1e-6);
    let degrc = num(&fixture, "=AMORDEGRC(2400,A1,A2,300,1,0.15,1)");
    assert!(degrc.is_finite() && degrc > 0.0);
    assert_eq!(
        err(&fixture, "=AMORLINC(2400,A2,A1,300,1,0.15,1)"),
        ExcelError::Num
    );
}

#[test]
fn coupon_schedule_dates_and_counts() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2011, 1, 25);
    date(&mut fixture, "A2", 2011, 11, 15);
    date(&mut fixture, "A3", 2010, 11, 15);
    date(&mut fixture, "A4", 2011, 5, 15);
    let previous = num(&fixture, "=COUPPCD(A1,A2,2,1)");
    let next = num(&fixture, "=COUPNCD(A1,A2,2,1)");
    close(previous, num(&fixture, "=A3"), 1e-12);
    close(next, num(&fixture, "=A4"), 1e-12);
}

#[test]
fn coupon_num_and_day_counts_by_basis() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2011, 1, 25);
    date(&mut fixture, "A2", 2011, 11, 15);
    close(num(&fixture, "=COUPNUM(A1,A2,2,0)"), 2.0, 1e-12);
    close(num(&fixture, "=COUPDAYBS(A1,A2,2,1)"), 71.0, 1e-9);
    close(num(&fixture, "=COUPDAYS(A1,A2,2,1)"), 181.0, 1e-9);
    close(num(&fixture, "=COUPDAYSNC(A1,A2,2,1)"), 110.0, 1e-9);
    close(num(&fixture, "=COUPDAYS(A1,A2,2,0)"), 180.0, 1e-9);
    close(num(&fixture, "=COUPDAYBS(A1,A2,2,0)"), 70.0, 1e-9);
    close(num(&fixture, "=COUPDAYS(A1,A2,2,3)"), 182.5, 1e-9);
    close(num(&fixture, "=COUPDAYS(A1,A2,4,2)"), 90.0, 1e-9);
}
