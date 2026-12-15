//! M6-12 financial function tests: TVM, cash flows, depreciation, day-count
//! bases, bonds/T-bills, effective/fractional-dollar helpers, solvers, errors,
//! arrays, omitted arguments, and locale/date-system behavior.
//!
//! Reference values are derived from the standard financial identities and
//! Microsoft documentation examples; tolerances follow `PARITY-NOTES.md` FIN-*.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{FunctionRegistry, Limits, Locale, MockEnvironment};
use teburu_core::value::ExcelError;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn num(fixture: &Fixture, formula: &str) -> f64 {
    fixture.eval_number("Sheet1", formula)
}

fn err(fixture: &Fixture, formula: &str) -> ExcelError {
    fixture.eval_error("Sheet1", formula)
}

fn date(fixture: &mut Fixture, cell: &str, year: i32, month: u32, day: u32) {
    let serial = if year >= 1900 {
        // 1900 date system serial for a Gregorian date after 1900-03-01.
        let days_before_year = |y: i32| -> i64 {
            let y_prev = i64::from(y - 1);
            y_prev * 365 + y_prev / 4 - y_prev / 100 + y_prev / 400
        };
        let days_before_month = |y: i32, m: u32| -> i64 {
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let table = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
            let mut days = table[(m as usize - 1).min(11)];
            if leap && m > 2 {
                days += 1;
            }
            days
        };
        let days = days_before_year(year) - days_before_year(1900)
            + days_before_month(year, month)
            + i64::from(day);
        // Excel's 1900 leap-day bug adds one day for March 1900 onward.
        (days + 1) as f64
    } else {
        0.0
    };
    fixture.set_number("Sheet1", cell, serial);
}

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

#[test]
fn locale_coerced_numeric_arguments() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let locale = Locale::new(',', Some('.')).with_currency_symbol('€');
    let mut env = MockEnvironment::default().with_locale(locale);
    // Formula syntax uses invariant commas; numeric text coercion uses locale.
    let value = fixture
        .eval_with(
            "Sheet1",
            "=FV(0,10,\"-200\",\"-500\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("eval")
        .value;
    match value {
        Value::Number(number) => close(number, 2500.0, 1e-12),
        other => panic!("expected number, got {other:?}"),
    }
}

#[test]
fn omitted_arguments_use_defaults() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=FV(0.05,10,-100)"),
        num(&fixture, "=FV(0.05,10,-100,0,0)"),
        1e-12,
    );
    close(
        num(&fixture, "=PV(0.05,10,-100)"),
        num(&fixture, "=PV(0.05,10,-100,0,0)"),
        1e-12,
    );
    close(
        num(&fixture, "=PV(0.05,10,-100,,1)"),
        num(&fixture, "=PV(0.05,10,-100,0,1)"),
        1e-12,
    );
}

#[test]
fn errors_propagate_and_nonfinite_outputs_map_to_num() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(err(&fixture, "=SLN(1/0,0,1)"), ExcelError::Div0);
    assert_eq!(err(&fixture, "=PV(0.05,1e9,-100,0,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=SLN(\"bad\",0,1)"), ExcelError::Value);
}

#[test]
fn fv_pv_with_future_value_and_type_due() {
    let fixture = Fixture::new(&["Sheet1"]);
    let pv = num(&fixture, "=PV(0.05,5,-100,-500,1)");
    close(
        num(&fixture, &format!("=FV(0.05,5,-100,{pv},1)")),
        -500.0,
        1e-7,
    );
    let payment = num(&fixture, "=PMT(0.05,5,1000,500,0)");
    close(
        num(&fixture, &format!("=FV(0.05,5,{payment},1000,0)")),
        500.0,
        1e-7,
    );
    close(num(&fixture, "=PV(0.05,5,-100,0,1)"), 454.5950501379, 1e-8);
}

#[test]
fn fv_and_pv_rate_minus_one_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(err(&fixture, "=FV(-1,5,-100,1000)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=PV(-1,5,-100,1000)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=PMT(0.05,0,1000)"), ExcelError::Num);
}

#[test]
fn ipmt_first_period_and_type_one_totals() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=IPMT(0.08,1,12,1000)"), -80.0, 1e-10);
    let payment = num(&fixture, "=PMT(0.08,12,1000,0,1)");
    let mut total_interest = 0.0;
    let mut total_principal = 0.0;
    for per in 1..=12 {
        total_interest += num(&fixture, &format!("=IPMT(0.08,{per},12,1000,0,1)"));
        total_principal += num(&fixture, &format!("=PPMT(0.08,{per},12,1000,0,1)"));
    }
    close(total_interest + total_principal, payment * 12.0, 1e-8);
    close(total_principal, -1000.0, 1e-7);
}

#[test]
fn nper_with_future_value_and_type_due() {
    let fixture = Fixture::new(&["Sheet1"]);
    let nper = num(&fixture, "=NPER(0.06,-100,1000,500,1)");
    let fv = num(&fixture, &format!("=FV(0.06,{nper},-100,1000,1)"));
    close(fv, 500.0, 1e-7);
    assert_eq!(err(&fixture, "=NPER(0.06,0,1000,0)"), ExcelError::Num);
}

#[test]
fn rate_with_future_value_and_type_due() {
    let fixture = Fixture::new(&["Sheet1"]);
    let rate = num(&fixture, "=RATE(24,-100,2000,500,1,0.05)");
    let fv = num(&fixture, &format!("=FV({rate},24,-100,2000,1)"));
    close(fv, 500.0, 1e-6);
    assert_eq!(err(&fixture, "=RATE(-1,-100,1000)"), ExcelError::Num);
}

#[test]
fn cumipmt_and_cumprinc_annuity_due() {
    let fixture = Fixture::new(&["Sheet1"]);
    let payment = num(&fixture, "=PMT(0.06,10,5000,0,1)");
    let interest = num(&fixture, "=CUMIPMT(0.06,10,5000,1,10,1)");
    let principal = num(&fixture, "=CUMPRINC(0.06,10,5000,1,10,1)");
    close(principal, -5000.0, 1e-7);
    close(interest + principal, payment * 10.0, 1e-7);
    assert_eq!(
        err(&fixture, "=CUMIPMT(0.06,10,5000,1,10,2)"),
        ExcelError::Num
    );
}

#[test]
fn npv_ignores_text_and_blank_reference_cells() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 100.0);
    fixture.set_text("Sheet1", "A2", "text");
    fixture.set_number("Sheet1", "A4", 200.0);
    close(
        num(&fixture, "=NPV(0.1,A1:A4)"),
        100.0 / 1.1 + 200.0 / 1.21,
        1e-9,
    );
}

#[test]
fn npv_rate_minus_one_and_numeric_text_locale() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(err(&fixture, "=NPV(-1,100)"), ExcelError::Div0);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let locale = Locale::new(',', Some('.')).with_currency_symbol('€');
    let mut env = MockEnvironment::default().with_locale(locale);
    let value = fixture
        .eval_with(
            "Sheet1",
            "=NPV(\"0,1\",\"100\",\"200\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("eval")
        .value;
    match value {
        Value::Number(number) => close(number, 100.0 / 1.1 + 200.0 / 1.21, 1e-9),
        other => panic!("expected number, got {other:?}"),
    }
}

#[test]
fn irr_with_guess_and_multiple_sign_changes() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", -1000.0);
    fixture.set_number("Sheet1", "A2", 500.0);
    fixture.set_number("Sheet1", "A3", 400.0);
    fixture.set_number("Sheet1", "A4", 300.0);
    let rate = num(&fixture, "=IRR(A1:A4,0.2)");
    close(num(&fixture, &format!("=NPV({rate},A2:A4)+A1")), 0.0, 1e-6);
    let multiple = num(&fixture, "=IRR({-100,230,-132})");
    assert!(multiple.is_finite());
}

#[test]
fn xirr_and_xnpv_without_guess_and_mismatched_lengths() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2020, 1, 1);
    date(&mut fixture, "A2", 2020, 7, 1);
    date(&mut fixture, "A3", 2021, 1, 1);
    fixture.set_number("Sheet1", "B1", -1000.0);
    fixture.set_number("Sheet1", "B2", 500.0);
    fixture.set_number("Sheet1", "B3", 600.0);
    let rate = num(&fixture, "=XIRR(B1:B3,A1:A3)");
    close(
        num(&fixture, &format!("=XNPV({rate},B1:B3,A1:A3)")),
        0.0,
        1e-6,
    );
    assert_eq!(err(&fixture, "=XNPV(0.1,B1:B2,A1:A3)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=XIRR({-100,100,50},{1,2})"), ExcelError::Num);
}

#[test]
fn mirr_with_negative_rates_is_num_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(err(&fixture, "=MIRR({-100,200},-1,0.1)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=MIRR({-100,200},0.1,-1)"), ExcelError::Num);
}

#[test]
fn db_total_does_not_exceed_depreciable_base() {
    let fixture = Fixture::new(&["Sheet1"]);
    let mut total = 0.0;
    for period in 1..=5 {
        total += num(&fixture, &format!("=DB(10000,1000,5,{period})"));
    }
    assert!(total <= 9000.0 + 1e-6);
    assert!(total > 8000.0);
    assert_eq!(err(&fixture, "=DB(10000,1000,5,7)"), ExcelError::Num);
}

#[test]
fn ddb_custom_factor_and_zero_factor_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=DDB(1000,100,5,1,3)"), 600.0, 1e-9);
    close(num(&fixture, "=DDB(1000,100,5,2,3)"), 240.0, 1e-9);
    assert_eq!(err(&fixture, "=DDB(1000,100,5,1,0)"), ExcelError::Num);
}

#[test]
fn vdb_partial_start_end_and_no_switch_flag() {
    let fixture = Fixture::new(&["Sheet1"]);
    let partial = num(&fixture, "=VDB(1000,100,5,1,1.5)");
    assert!(partial > 0.0);
    let switched = num(&fixture, "=VDB(1000,100,5,1,4,2,FALSE)");
    let no_switch = num(&fixture, "=VDB(1000,100,5,1,4,2,TRUE)");
    assert!(switched >= no_switch);
    assert_eq!(err(&fixture, "=VDB(1000,100,5,1,6)"), ExcelError::Num);
}

#[test]
fn amortization_caps_at_salvage_and_handles_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2020, 1, 1);
    date(&mut fixture, "A2", 2020, 12, 31);
    let later = num(&fixture, "=AMORLINC(1000,A1,A2,900,50,0.2,0)");
    close(later, 0.0, 1e-12);
    assert_eq!(
        err(&fixture, "=AMORLINC(1000,A1,A2,900,1,-0.2,0)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=AMORDEGRC(1000,A1,A2,900,1,0.2,9)"),
        ExcelError::Num
    );
}

#[test]
fn coupon_day_counts_basis_two_four_and_frequency_one() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2011, 1, 25);
    date(&mut fixture, "A2", 2011, 11, 15);
    close(num(&fixture, "=COUPDAYS(A1,A2,2,2)"), 180.0, 1e-9);
    close(num(&fixture, "=COUPDAYS(A1,A2,2,4)"), 180.0, 1e-9);
    close(num(&fixture, "=COUPDAYS(A1,A2,1,0)"), 360.0, 1e-9);
    close(num(&fixture, "=COUPNUM(A1,A2,1,0)"), 1.0, 1e-9);
}

#[test]
fn coupon_settlement_on_coupon_date() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2011, 5, 15);
    date(&mut fixture, "A2", 2011, 11, 15);
    date(&mut fixture, "A3", 2011, 5, 15);
    date(&mut fixture, "A4", 2011, 11, 15);
    close(
        num(&fixture, "=COUPPCD(A1,A2,2,0)"),
        num(&fixture, "=A3"),
        1e-12,
    );
    close(
        num(&fixture, "=COUPNCD(A1,A2,2,0)"),
        num(&fixture, "=A4"),
        1e-12,
    );
    close(num(&fixture, "=COUPNUM(A1,A2,2,0)"), 1.0, 1e-12);
    assert_eq!(err(&fixture, "=COUPDAYS(A1,A2,2,5)"), ExcelError::Num);
}

#[test]
fn accrint_calc_method_false_uses_first_interest_date() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2020, 1, 1);
    date(&mut fixture, "A2", 2020, 4, 1);
    date(&mut fixture, "A3", 2020, 7, 1);
    let full = num(&fixture, "=ACCRINT(A1,A2,A3,0.1,1000,4,0,TRUE)");
    let partial = num(&fixture, "=ACCRINT(A1,A2,A3,0.1,1000,4,0,FALSE)");
    close(full, 1000.0 * 0.1 * 0.5, 1e-8);
    close(partial, 1000.0 * 0.1 * 0.25, 1e-8);
}

#[test]
fn discount_rates_across_bases() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 1, 1);
    date(&mut fixture, "A2", 2008, 7, 1);
    let basis0 = num(&fixture, "=DISC(A1,A2,97,100,0)");
    let basis2 = num(&fixture, "=DISC(A1,A2,97,100,2)");
    let basis3 = num(&fixture, "=DISC(A1,A2,97,100,3)");
    close(basis0, 0.06, 1e-9);
    close(basis2, 0.03 / (182.0 / 360.0), 1e-9);
    close(basis3, 0.03 / (182.0 / 365.0), 1e-9);
    assert_eq!(err(&fixture, "=DISC(A1,A2,0,100,0)"), ExcelError::Num);
    assert_eq!(
        err(&fixture, "=PRICEDISC(A1,A2,-0.1,100,0)"),
        ExcelError::Num
    );
}

#[test]
fn security_valuation_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 1, 1);
    date(&mut fixture, "A2", 2008, 7, 1);
    assert_eq!(err(&fixture, "=YIELDDISC(A1,A2,0,100,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=INTRATE(A1,A2,0,100,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=RECEIVED(A1,A2,1000,0,0)"), ExcelError::Num);
    assert_eq!(
        err(&fixture, "=PRICEMAT(A2,A1,A1,0.05,0.06,0)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=YIELDMAT(A1,A2,A1,0.05,0,0)"),
        ExcelError::Num
    );
}

#[test]
fn price_frequency_four_and_basis_actual() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2020, 2, 15);
    date(&mut fixture, "A2", 2025, 8, 15);
    let price = num(&fixture, "=PRICE(A1,A2,0.05,0.06,100,4,1)");
    assert!(price > 90.0 && price < 110.0);
    let yld = num(&fixture, &format!("=YIELD(A1,A2,0.05,{price},100,4,1)"));
    close(yld, 0.06, 1e-8);
}

#[test]
fn tbill_edge_cases_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 1, 1);
    date(&mut fixture, "A2", 2008, 7, 1);
    assert_eq!(err(&fixture, "=TBILLPRICE(A1,A2,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=TBILLYIELD(A1,A2,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=TBILLYIELD(A1,A2,101)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=TBILLEQ(A1,A2,0)"), ExcelError::Num);
    date(&mut fixture, "A3", 2008, 1, 1);
    assert_eq!(err(&fixture, "=TBILLPRICE(A1,A3,0.05)"), ExcelError::Num);
}

#[test]
fn effect_nominal_fractional_period_truncation() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=EFFECT(0.1,4.9)"),
        num(&fixture, "=EFFECT(0.1,4)"),
        1e-12,
    );
    close(
        num(&fixture, "=NOMINAL(0.1,4.9)"),
        num(&fixture, "=NOMINAL(0.1,4)"),
        1e-12,
    );
    assert_eq!(err(&fixture, "=EFFECT(-0.1,4)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=NOMINAL(-0.1,4)"), ExcelError::Num);
}

#[test]
fn dollar_fraction_edge_cases() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=DOLLARDE(1.1,10)"), 1.1, 1e-12);
    close(num(&fixture, "=DOLLARFR(1.1,10)"), 1.1, 1e-12);
    close(
        num(&fixture, "=DOLLARDE(-1.1,16)"),
        -1.0 + (-0.1 * 100.0 / 16.0),
        1e-12,
    );
    close(num(&fixture, "=DOLLARDE(1.5,1)"), 1.5, 1e-12);
    assert_eq!(err(&fixture, "=DOLLARFR(1,0)"), ExcelError::Div0);
}

#[test]
fn odd_coupon_functions_validate_inputs() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    date(&mut fixture, "A1", 2008, 11, 11);
    date(&mut fixture, "A2", 2018, 3, 1);
    date(&mut fixture, "A3", 2008, 10, 15);
    date(&mut fixture, "A4", 2009, 3, 1);
    assert_eq!(
        err(&fixture, "=ODDFPRICE(A1,A2,A3,A4,0.0785,0.0625,100,3,1)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=ODDLPRICE(A1,A2,A3,0.1,0.08,0,2,0)"),
        ExcelError::Num
    );
    assert_eq!(
        err(&fixture, "=ODDFYIELD(A1,A2,A3,A4,0.0785,0,100,2,1)"),
        ExcelError::Num
    );
}

#[test]
fn odd_coupons_match_published_examples_and_reject_invalid_dates() {
    // Microsoft Support examples, within half a unit of the last displayed digit.
    let f = Fixture::new(&["Sheet1"]);
    for (formula, expected, tolerance) in [
        (
            "=ODDFPRICE(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.0785,0.0625,100,2,1)",
            113.60,
            0.005,
        ),
        (
            "=ODDFYIELD(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.0575,84.5,100,2,0)",
            0.0772,
            0.00005,
        ),
        (
            "=ODDLPRICE(DATE(2008,2,7),DATE(2008,6,15),DATE(2007,10,15),0.0375,0.0405,100,2,0)",
            99.88,
            0.005,
        ),
        (
            "=ODDLYIELD(DATE(2008,4,20),DATE(2008,6,15),DATE(2007,12,24),0.0375,99.875,100,2,0)",
            0.04519,
            0.000005,
        ),
    ] {
        let actual = num(&f, formula);
        assert!(
            (actual - expected).abs() <= tolerance,
            "{formula}: {actual}"
        );
    }
    for formula in [
        "=ODDFPRICE(44000,45000,44000,44270,0.05,0.03,100,2)",
        "=ODDFYIELD(44270,45000,44000,44270,0.05,100,100,2)",
        "=ODDLPRICE(44000,45000,44000,0.05,0.03,100,2)",
        "=ODDLYIELD(44000,45000,44001,0.05,100,100,2)",
    ] {
        assert_eq!(err(&f, formula), ExcelError::Num);
    }
}

#[test]
fn published_depreciation_examples_and_exhausted_salvage() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, expected) in [
        ("=AMORLINC(2400,39679,39813,300,1,0.15,1)", 360.0),
        ("=AMORDEGRC(2400,39679,39813,300,1,0.15,1)", 776.0),
        ("=VDB(2400,300,120,6,18)", 396.31),
        ("=VDB(2400,300,120,6,18,1.5)", 311.81),
        ("=VDB(2400,300,10,0,0.875,1.5)", 315.0),
        ("=AMORLINC(1000,40000,40000,700,2,0.2)", 100.0),
        ("=AMORLINC(1000,40000,40000,700,3,0.2)", 0.0),
    ] {
        let actual = num(&f, formula);
        assert!((actual - expected).abs() < 0.005, "{formula}: {actual}");
    }
}

#[test]
fn vdb_limits_the_schedule_even_for_one_late_period() {
    let f = Fixture::new(&["Sheet1"]);
    assert_eq!(
        err(&f, "=VDB(1000,0,1E12,999999999999,1E12)"),
        ExcelError::Num
    );
    assert_eq!(num(&f, "=VDB(1000,0,1E12,1E12,1E12)"), 0.0);
}

#[test]
fn long_odd_coupon_has_one_payment_and_no_extra_coupon_at_maturity() {
    let f = Fixture::new(&["Sheet1"]);
    // 18 months at 6% gives 9 of interest. Settlement follows 6 months of accrual.
    for basis in [0, 4] {
        let dates = "DATE(2021,7,1),DATE(2022,7,1),DATE(2021,1,1)";
        close(
            num(&f, &format!("=ODDLPRICE({dates},0.06,0,100,2,{basis})")),
            106.0,
            1e-10,
        );
        close(
            num(&f, &format!("=ODDLPRICE({dates},0.06,0.09,100,2,{basis})")),
            97.0,
            1e-10,
        );
        close(
            num(&f, &format!("=ODDLYIELD({dates},0.06,97,100,2,{basis})")),
            0.09,
            1e-10,
        );
        // Long first coupon of 9, then two regular coupons of 3, less accrued 3.
        close(
            num(
                &f,
                &format!(
                    "=ODDFPRICE(DATE(2021,7,1),DATE(2023,7,1),DATE(2021,1,1),DATE(2022,7,1),0.06,0,100,2,{basis})"
                ),
            ),
            112.0,
            1e-10,
        );
    }
}

#[test]
fn french_depreciation_rejects_actual_360_and_invalid_asset_lives() {
    let f = Fixture::new(&["Sheet1"]);
    for function in ["AMORLINC", "AMORDEGRC"] {
        assert_eq!(
            err(&f, &format!("={function}(2400,39679,39813,300,1,0.15,2)")),
            ExcelError::Num
        );
    }
    for life in [0.5, 1.5, 2.5, 4.5] {
        assert_eq!(
            err(
                &f,
                &format!("=AMORDEGRC(2400,39679,39813,300,1,1/{life},1)")
            ),
            ExcelError::Num
        );
    }
    for (life, expected) in [(3, 600.0), (4, 450.0), (5, 480.0), (6, 400.0), (8, 375.0)] {
        assert_eq!(
            num(&f, &format!("=AMORDEGRC(1200,40000,40000,0,1,1/{life},1)")),
            expected
        );
    }
}

#[test]
fn depreciation_charges_each_period_including_periods_before_the_interval() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default().with_max_eval_steps(64);
    let mut env = MockEnvironment::default();
    for formula in [
        "=VDB(1000000,0,1000,998,999)",
        "=AMORDEGRC(1000000,40000,40100,0,999,0.001,0)",
    ] {
        let result = fixture.eval_with("Sheet1", formula, &mut env, &limits, &registry);
        assert!(
            matches!(result, Err(teburu_calc::EvalError::FuelExhausted { .. })),
            "{formula}: {result:?}"
        );
    }
}

#[test]
fn actual_actual_separates_anniversaries_from_long_intervals() {
    let mut f = Fixture::new(&["Sheet1"]);
    for (start, end, days, year) in [
        ((2023, 12, 31), (2024, 1, 1), 1., 365.),
        ((2023, 12, 31), (2024, 2, 29), 60., 366.),
        ((2024, 2, 29), (2025, 2, 28), 365., 366.),
        ((2024, 3, 1), (2025, 3, 1), 365., 365.),
        ((2024, 3, 1), (2025, 3, 2), 366., 365.5),
        ((2099, 7, 1), (2100, 7, 1), 365., 365.),
    ] {
        date(&mut f, "A1", start.0, start.1, start.2);
        date(&mut f, "A2", end.0, end.1, end.2);
        close(num(&f, "=YEARFRAC(A1,A2,1)"), days / year, 1e-12);
        close(
            num(&f, "=AMORLINC(1000,A1,A2,0,0,0.2,1)"),
            200. * days / year,
            1e-12,
        );
    }
}

#[test]
fn amorlinc_last_payment_exhausts_cost_less_salvage_for_each_basis() {
    let mut f = Fixture::new(&["Sheet1"]);
    date(&mut f, "A1", 2024, 1, 1);
    date(&mut f, "A2", 2024, 7, 1);
    for (basis, first) in [
        (0, 100.),
        (1, 200. * 182. / 366.),
        (3, 200. * 182. / 365.),
        (4, 100.),
    ] {
        let expected = [first, 200., 200., 200., 149. - first, 0.];
        let mut total = 0.;
        for (period, amount) in expected.iter().enumerate() {
            let actual = num(
                &f,
                &format!("=AMORLINC(1000,A1,A2,251,{period},0.2,{basis})"),
            );
            close(actual, *amount, 1e-12);
            total += actual;
        }
        close(total, 749., 1e-12);
    }
    assert_eq!(num(&f, "=AMORLINC(1000,A1,A2,960,0,0.2)"), 40.);
    assert_eq!(num(&f, "=AMORLINC(1000,A1,A2,960,1,0.2)"), 0.);
}

#[test]
fn vdb_switch_and_fractional_intervals_use_the_same_schedule() {
    let f = Fixture::new(&["Sheet1"]);
    for (flag, amounts) in [
        ("FALSE", [400., 240., 144., 108., 108.]),
        ("TRUE", [400., 240., 144., 86.4, 51.84]),
    ] {
        for (p, expected) in amounts.iter().enumerate() {
            close(
                num(&f, &format!("=VDB(1000,0,5,{p},{},2,{flag})", p + 1)),
                *expected,
                1e-12,
            );
        }
        close(
            num(&f, &format!("=VDB(1000,0,5,2.75,4.5,2,{flag})")),
            36. + amounts[3] + amounts[4] * 0.5,
            1e-12,
        );
    }
}
