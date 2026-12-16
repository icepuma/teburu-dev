//! Boundary cases for calendar functions.
use super::*;

#[test]
fn workdays_count_backwards_across_weekends_and_holidays() {
    let f = Fixture::new(&["S"]);
    for code in (1..=7).chain(11..=17) {
        let days = if code < 10 { 5. } else { 6. };
        numbers(&f, &[(&format!("=NETWORKDAYS.INTL(101,107,{code})"), days)]);
    }
    // 2024-01-08 is Monday. Exclude Friday twice to check deduplication.
    numbers(
        &f,
        &[
            ("=WORKDAY.INTL(45299,-1,1,{45296,45296})", 45295.),
            ("=WORKDAY(45299,-1)", 45296.),
            ("=WORKDAY.INTL(45299,0,1)", 45299.),
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=WORKDAY.INTL(100,1,8)",
            "=NETWORKDAYS.INTL(100,110,\"1111111\")",
            "=WORKDAY.INTL(100,1,\"000000x\")",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=WORKDAY.INTL(100,1,#N/A)",
            "=NETWORKDAYS(100,110,#N/A)",
            "=WORKDAY(100,1,{101,#N/A})",
        ],
    );
}

#[test]
fn calendar_rollovers_and_invalid_dates() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            ("=DAYS360(DATE(2023,12,1),DATE(2023,12,31))", 30.),
            ("=DATEDIF(DATE(2022,2,2),DATE(2024,1,1),\"Y\")", 1.),
            ("=DATEDIF(DATE(2023,12,2),DATE(2024,1,1),\"M\")", 0.),
            ("=DATEDIF(DATE(2023,12,2),DATE(2024,1,1),\"MD\")", 30.),
            ("=WEEKDAY(DATE(2024,1,1),12)", 7.),
            ("=WEEKNUM(DATE(2024,1,2),12)", 2.),
            ("=ISOWEEKNUM(DATE(2018,12,31))", 1.),
        ],
    );
    errors(
        &f,
        ExcelError::Num,
        &[
            "=TIME(-1,0,0)",
            "=TIME(0,-1,0)",
            "=TIME(0,0,-1)",
            "=WEEKNUM(100,8)",
            "=WEEKDAY(100,8)",
            "=EDATE(1,-12)",
            "=EOMONTH(DATE(9999,12,1),1)",
            "=YEARFRAC(100,200,9)",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=HOUR(#N/A)",
            "=EDATE(#N/A,1)",
            "=DAYS(1,#N/A)",
            "=ISOWEEKNUM(#N/A)",
            "=WEEKNUM(1,#N/A)",
            "=WEEKDAY(1,#N/A)",
        ],
    );
}

#[test]
fn date_and_time_arguments_outside_integer_limits() {
    let f = Fixture::new(&["S"]);
    errors(
        &f,
        ExcelError::Num,
        &[
            "=DATE(-1,1,1)",
            "=DATE(9999,13,1)",
            "=DATE(9999,12,32)",
            "=DATE(1900,-12,1)",
            "=DATE(1E30,1,1)",
            "=DATE(2024,1E30,1)",
            "=DATE(2024,1,1E30)",
            "=TIME(1E30,0,0)",
            "=TIME(0,1E30,0)",
            "=TIME(0,0,1E30)",
            "=EDATE(100,1E30)",
            "=WEEKDAY(1E30)",
            "=WEEKNUM(1E30)",
            "=ISOWEEKNUM(1E30)",
            "=YEAR(1E30)",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=EDATE(100,\"x\")",
            "=YEAR(\"x\")",
            "=HOUR(\"x\")",
            "=DAYS(\"x\",1)",
            "=WEEKDAY(\"x\")",
            "=WEEKNUM(\"x\")",
            "=ISOWEEKNUM(\"x\")",
        ],
    );
}
