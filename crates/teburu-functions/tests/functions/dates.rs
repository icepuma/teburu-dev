use super::*;

#[test]
fn date_construction_year_month_day_and_calendar_normalization() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2024,2,29)"),
        sheet_serial(2024, 2, 29)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2024,3,1)"),
        sheet_serial(2024, 3, 1)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2023,13,1)"),
        sheet_serial(2024, 1, 1)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2024,1,0)"),
        sheet_serial(2023, 12, 31)
    );
    assert_eq!(fixture.eval_number("Sheet1", "=DATE(0,1,1)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=DATE(1900,2,29)"), 60.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(10000,1,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(-1,1,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(1,-1e20,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(1,1,-1e20)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=YEAR(DATE(2024,7,4))"),
        2024.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MONTH(DATE(2024,7,4))"), 7.0);
    assert_eq!(fixture.eval_number("Sheet1", "=DAY(DATE(2024,7,4))"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=YEAR(60)"), 1900.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MONTH(60)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=DAY(60)"), 29.0);
    assert_eq!(fixture.eval_error("Sheet1", "=YEAR(-1)"), ExcelError::Num);
}

#[test]
fn today_and_now_convert_environment_civil_time_using_date_system() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::from_civil(2026, 7, 4, 18, 45, 30).expect("env");
    let today = fixture
        .eval_with("Sheet1", "=TODAY()", &mut env, &limits, &registry)
        .expect("today")
        .value;
    assert_eq!(today, Value::Number(sheet_serial(2026, 7, 4)));
    let now = fixture
        .eval_with("Sheet1", "=NOW()", &mut env, &limits, &registry)
        .expect("now")
        .value;
    let expected_now = DateSystem::Date1900
        .date_time_to_serial(
            CivilDate::new(2026, 7, 4).expect("date"),
            CivilTime::from_hms(18, 45, 30).expect("time"),
        )
        .expect("serial");
    assert_eq!(now, Value::Number(expected_now));

    fixture.workbook.set_calc_settings(
        teburu_core::workbook::CalcSettings::new().with_date_system(DateSystem::Date1904),
    );
    let mut env1904 = MockEnvironment::from_civil(2024, 1, 1, 0, 0, 0).expect("env");
    let today1904 = fixture
        .eval_with("Sheet1", "=TODAY()", &mut env1904, &limits, &registry)
        .expect("today 1904")
        .value;
    let expected = DateSystem::Date1904
        .date_to_serial(CivilDate::new(2024, 1, 1).expect("date"))
        .expect("serial");
    assert_eq!(today1904, Value::Number(expected));
}

#[test]
fn edate_and_eomonth_add_months_clamp_days_and_report_overflow() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=EDATE(DATE(2024,1,31),1)"),
        sheet_serial(2024, 2, 29)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EDATE(DATE(2024,1,31),-1)"),
        sheet_serial(2023, 12, 31)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EDATE(DATE(2024,1,15),12)"),
        sheet_serial(2025, 1, 15)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EOMONTH(DATE(2024,1,15),0)"),
        sheet_serial(2024, 1, 31)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EOMONTH(DATE(2024,1,15),1)"),
        sheet_serial(2024, 2, 29)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EOMONTH(DATE(2023,1,15),1)"),
        sheet_serial(2023, 2, 28)
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EDATE(-1,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EOMONTH(DATE(9999,12,31),1)"),
        ExcelError::Num
    );
}

#[test]
fn choose_is_lazy_and_index_handles_rows_columns_slices_and_ref_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let matrix = [
        ("A1", 1.0),
        ("B1", 2.0),
        ("A2", 3.0),
        ("B2", 4.0),
        ("A3", 5.0),
        ("B3", 6.0),
    ];
    for (cell, value) in matrix {
        fixture.set_number("Sheet1", cell, value);
    }
    assert_eq!(
        fixture.eval_text("Sheet1", "=CHOOSE(2,\"a\",\"b\",\"c\")"),
        "b"
    );
    assert_eq!(fixture.eval_number("Sheet1", "=CHOOSE(1,42,1/0)"), 42.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHOOSE(2,1,1/0)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHOOSE(0,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHOOSE(3,1,2)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=INDEX(A1:B3,2,2)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=INDEX(A1:B3,3,1)"), 5.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=INDEX(A1:B3,2,3)"),
        ExcelError::Ref
    );
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=INDEX(A1:B3,0,1)").value),
        vec![Value::Number(1.0), Value::Number(3.0), Value::Number(5.0)]
    );
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=INDEX(A1:B3,2,0)").value),
        vec![Value::Number(3.0), Value::Number(4.0)]
    );
    assert_eq!(fixture.eval_number("Sheet1", "=INDEX({10,20,30},2)"), 20.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=INDEX(A1:B3,4,1)"),
        ExcelError::Ref
    );
}
