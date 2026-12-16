use super::*;

#[test]
fn datedif_errors_and_partial_units() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,15),DATE(2024,3,14),\"Y\")"),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,15),DATE(2024,3,14),\"YM\")"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,15),DATE(2024,3,14),\"MD\")"),
        28.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATEDIF(DATE(2024,1,1),DATE(2020,1,1),\"D\")"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"X\")"),
        ExcelError::Num
    );
}

#[test]
fn days_and_days360() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS(DATE(2024,3,1),DATE(2024,2,1))"),
        29.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS(DATE(2024,2,1),DATE(2024,3,1))"),
        -29.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS360(DATE(2024,1,1),DATE(2024,7,1))"),
        180.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS360(DATE(2024,1,31),DATE(2024,3,31),TRUE)"),
        60.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS360(DATE(2024,1,31),DATE(2024,3,31))"),
        60.0,
    );
}

#[test]
fn yearfrac_bases() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),0)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),1)"),
        182.0 / 366.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),2)"),
        182.0 / 360.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),3)"),
        182.0 / 365.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),4)"),
        0.5,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),5)"),
        ExcelError::Num
    );
}

#[test]
fn isoweeknum_and_week_numbers() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=ISOWEEKNUM(DATE(2024,1,1))"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ISOWEEKNUM(DATE(2023,1,1))"),
        52.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ISOWEEKNUM(DATE(2024,12,31))"),
        1.0,
    );
}

#[test]
fn networkdays_basic_and_holidays() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=DATE(2024,1,1)");
    assert_close(
        fixture.eval_number("Sheet1", "=NETWORKDAYS(DATE(2024,1,1),DATE(2024,1,31))"),
        23.0,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS(DATE(2024,1,1),DATE(2024,1,5),A1:A1)",
        ),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NETWORKDAYS(DATE(2024,1,5),DATE(2024,1,1))"),
        -5.0,
    );
}

#[test]
fn networkdays_intl_weekend_codes_and_masks() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,31),11)",
        ),
        27.0,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),7)",
        ),
        5.0,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),\"0000011\")",
        ),
        5.0,
    );
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),\"1111111\")",
        ),
        ExcelError::Value
    );
}

#[test]
fn workday_and_workday_intl() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=DATE(2024,1,5)");
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY(DATE(2024,1,5),1)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,8)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY(DATE(2024,1,8),-1)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,5)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY.INTL(DATE(2024,1,5),1,7)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,7)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY(DATE(2024,1,4),1,A1:A1)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,8)"),
    );
}

#[test]
fn date_and_time_value_parsing() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"2024-03-15\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"3/15/2024\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"15-Mar-2024\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"Mar 15, 2024\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TIMEVALUE(\"18:30\")"),
        0.770_833_333_333_333_4,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TIMEVALUE(\"6:30 PM\")"),
        0.770_833_333_333_333_4,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATEVALUE(\"not a date\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TIMEVALUE(\"25:00\")"),
        ExcelError::Value
    );
}

#[test]
fn hour_minute_second_components() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=HOUR(TIME(1,2,3))"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=MINUTE(TIME(1,2,3))"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=SECOND(TIME(1,2,3))"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=HOUR(0.5)"), 12.0);
    assert_eq!(fixture.eval_error("Sheet1", "=HOUR(-1)"), ExcelError::Num);
}

#[test]
fn date_serial_boundaries_through_formulas() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=DATE(1900,2,28)"), 59.0);
    assert_close(fixture.eval_number("Sheet1", "=DATE(1900,3,1)"), 61.0);
    assert_close(fixture.eval_number("Sheet1", "=DAY(61)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=MONTH(61)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=YEAR(61)"), 1900.0);
}
