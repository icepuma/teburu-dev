use super::*;

#[test]
fn locale_coerced_numeric_arguments() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
fn financial_solvers_and_schedules_charge_fuel() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default().with_max_eval_steps(64);
    let mut env = MockEnvironment::default();
    for formula in [
        "=CUMIPMT(0.05/12,1000,100000,1,500,0)",
        "=CUMPRINC(0.05/12,1000,100000,1,500,0)",
        "=PRICE(44000,80000,0.05,0.04,100,4,0)",
        "=YIELD(44000,80000,0.05,101,100,4,0)",
        "=DURATION(44000,80000,0.05,0.04,4,0)",
        "=IRR({-100,10,10,10,10,10,10,10,10,10,10,10,10},0.9)",
    ] {
        let result = fixture.eval_with("Sheet1", formula, &mut env, &limits, &registry);
        assert!(
            matches!(result, Err(teburu_calc::EvalError::FuelExhausted { .. })),
            "{formula}: {result:?}"
        );
    }
    let tight = Limits::default().with_max_eval_steps(15);
    let rate = fixture.eval_with(
        "Sheet1",
        "=RATE(24,-100,2000,500,1,0.5)",
        &mut env,
        &tight,
        &registry,
    );
    assert!(
        matches!(rate, Err(teburu_calc::EvalError::FuelExhausted { .. })),
        "RATE: {rate:?}"
    );
}
