//! Boundary cases for financial functions.
use super::*;

#[test]
fn payment_solver_recovers_from_a_large_initial_guess() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            ("=RATE(360,0,-1,2,0,100)", 2_f64.powf(1. / 360.) - 1.),
            ("=FVSCHEDULE(100,{0.1,0.2})", 132.),
        ],
    );
    errors(
        &f,
        ExcelError::Num,
        &[
            "=RATE(12,1,100,10)",
            "=CUMIPMT(0,12,100,1,2,0)",
            "=CUMPRINC(0,12,100,1,2,0)",
            "=CUMIPMT(0.1,12,100,2,1,0)",
            "=CUMPRINC(0.1,12,100,1,13,0)",
            "=CUMIPMT(0.1,12,100,1,2,2)",
            "=CUMPRINC(0.1,12,100,1,2,2)",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &["=FVSCHEDULE(100,{0.1,#N/A})", "=NPV(0.1,{1,#N/A})"],
    );
}

#[test]
fn yield_search_extends_past_the_initial_interval() {
    let f = Fixture::new(&["S"]);
    // A single zero-coupon year gives redemption / price - 1.
    numbers(
        &f,
        &[("=YIELD(DATE(2023,1,1),DATE(2024,1,1),0,0.5,100,1)", 199.)],
    );
    errors(
        &f,
        ExcelError::Num,
        &[
            "=ACCRINTM(100,200,0,100)",
            "=ACCRINT(100,150,200,0,100,2)",
            "=DISC(100,200,0,100)",
            "=PRICEDISC(100,200,0,100)",
            "=YIELDDISC(100,200,0,100)",
            "=INTRATE(100,200,0,100)",
            "=RECEIVED(100,200,0,0.1)",
            "=PRICEMAT(100,200,90,-1,0.1)",
            "=YIELDMAT(100,200,90,0.1,0)",
            "=PRICE(100,200,-1,0.1,100,2)",
            "=YIELD(100,200,0.1,0,100,2)",
            "=DURATION(100,200,-1,0.1,2)",
            "=MDURATION(100,200,0.1,-1,2)",
            "=TBILLEQ(100,200,10)",
        ],
    );
}

#[test]
fn payment_schedule_checks_empty_inputs_and_numeric_overflow() {
    let f = Fixture::new(&["S"]);
    errors(&f, ExcelError::Value, &["=FVSCHEDULE(10,A1:A2)"]);
    errors(
        &f,
        ExcelError::Num,
        &[
            "=FVSCHEDULE(1E308,{2,3})",
            "=PMT(1,3,100,0,2)",
            "=FV(-1,5,1)",
            "=PV(-1,5,1)",
            "=CUMPRINC(0.1,12,100,0,2,0)",
            "=CUMIPMT(0.1,12,100,0,2,0)",
        ],
    );
    errors(&f, ExcelError::Div0, &["=PMT(0,0,100)"]);
}
