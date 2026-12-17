use super::*;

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
    let registry = teburu_functions::builtin_registry();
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

#[test]
fn odd_coupon_leap_day_cash_flows_across_all_bases() {
    let f = Fixture::new(&["Sheet1"]);
    // A long coupon spans Aug 31 2023 to Aug 31 2024. The settlement
    // on Feb 29 divides it into 182 and 184 actual days. On 30/360
    // the ends count as 30, except the European Feb 29 start remains 29.
    let first = "DATE(2024,2,29),DATE(2025,2,28),DATE(2023,8,31),DATE(2024,8,31)";
    let last = "DATE(2024,2,29),DATE(2024,8,31),DATE(2023,8,31)";
    for (basis, before, after) in [
        (0, 179. / 180., 1.),
        (1, 1., 1.),
        (2, 182. / 180., 184. / 180.),
        (3, 182. / 182.5, 184. / 182.5),
        (4, 179. / 180., 181. / 180.),
    ] {
        // 6% coupon, 8% yield. Discount each payment independently.
        let price = 3. * (before + after) / 1.04_f64.powf(after) + 103. / 1.04_f64.powf(after + 1.)
            - 3. * before;
        for (stub, dates, expected) in [("F", first, price), ("L", last, 106. / 1.04 - 3.)] {
            let quote = format!("=ODD{stub}PRICE({dates},0.06,0.08,100,2,{basis})");
            close(num(&f, &quote), expected, 1e-11);
            let inverse = format!("=ODD{stub}YIELD({dates},0.06,{expected:.14},100,2,{basis})");
            close(num(&f, &inverse), 0.08, 1e-9);
        }
    }
}

#[test]
fn depreciation_prorates_final_stub_and_caps_at_salvage() {
    let f = Fixture::new(&["Sheet1"]);
    // Straight line over 2.5 years costs 400 per year, including 200 in the last half.
    for (a, b, charge) in [
        (0., 2.5, 1000.),
        (2., 2.5, 200.),
        (1.75, 2.25, 200.),
        (2.25, 2.5, 100.),
    ] {
        close(
            num(&f, &format!("=VDB(1000,0,2.5,{a},{b},1)")),
            charge,
            1e-12,
        );
    }
    // Without switching, the last half-year costs 360 * 40% * 0.5.
    close(num(&f, "=VDB(1000,0,2.5,2,2.5,1,TRUE)"), 72., 1e-12);
    // 5-year asset with a half-year opening. Book value falls to 173
    // after period 3. Round 86.5 to 87, then exhaust the balance.
    for (p, charge) in [200., 320., 192., 115., 87., 86., 0.]
        .into_iter()
        .enumerate()
    {
        let formula = format!("=AMORDEGRC(1000,DATE(2020,1,1),DATE(2020,7,1),0,{p},0.2,0)");
        assert_eq!(num(&f, &formula), charge);
    }
    for (p, charge) in [200., 320., 30., 0.].into_iter().enumerate() {
        assert_eq!(
            num(
                &f,
                &format!("=AMORDEGRC(1000,DATE(2020,1,1),DATE(2020,7,1),450,{p},0.2,0)")
            ),
            charge
        );
    }
}
