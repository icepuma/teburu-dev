use super::{
    CivilDate, CivilTime, DATE_1904_OFFSET, DateError, DateSystem, EXCEL_1900_LEAP_DAY_SERIAL,
    MAX_SERIAL_1900, MAX_SERIAL_1904, days_in_month, is_leap_year,
};

fn date(year: i32, month: u8, day: u8) -> CivilDate {
    CivilDate::new(year, month, day).expect("valid test date")
}

fn time(hour: u8, minute: u8, second: u8, nanosecond: u32) -> CivilTime {
    CivilTime::new(hour, minute, second, nanosecond).expect("valid test time")
}

#[test]
fn gregorian_leap_year_rules() {
    assert!(is_leap_year(2000));
    assert!(is_leap_year(2004));
    assert!(is_leap_year(2400));
    assert!(is_leap_year(1600));
    assert!(!is_leap_year(1900));
    assert!(!is_leap_year(2100));
    assert!(!is_leap_year(1999));
    assert!(!is_leap_year(2023));
    assert!(is_leap_year(2024));
}

#[test]
fn days_in_month_accounts_for_leap_years() {
    assert_eq!(days_in_month(2023, 1), Ok(31));
    assert_eq!(days_in_month(2023, 2), Ok(28));
    assert_eq!(days_in_month(2024, 2), Ok(29));
    assert_eq!(days_in_month(1900, 2), Ok(28));
    assert_eq!(days_in_month(2000, 2), Ok(29));
    assert_eq!(days_in_month(2023, 4), Ok(30));
    assert_eq!(days_in_month(2023, 12), Ok(31));
    assert_eq!(days_in_month(2023, 0), Err(DateError::InvalidMonth(0)));
    assert_eq!(days_in_month(2023, 13), Err(DateError::InvalidMonth(13)));
    assert_eq!(days_in_month(0, 1), Err(DateError::InvalidYear(0)));
    assert_eq!(
        days_in_month(10_000, 1),
        Err(DateError::InvalidYear(10_000))
    );
}

#[test]
fn civil_date_validation() {
    assert_eq!(date(1900, 1, 1).to_string(), "1900-01-01");
    assert_eq!(date(2000, 2, 29).year(), 2000);
    assert_eq!(date(2000, 2, 29).month(), 2);
    assert_eq!(date(2000, 2, 29).day(), 29);
    assert_eq!(date(9999, 12, 31).to_string(), "9999-12-31");
    assert_eq!(date(1, 1, 1).to_string(), "0001-01-01");

    assert_eq!(
        CivilDate::new(1900, 2, 29),
        Err(DateError::InvalidDay {
            year: 1900,
            month: 2,
            day: 29
        })
    );
    assert_eq!(
        CivilDate::new(2023, 2, 29),
        Err(DateError::InvalidDay {
            year: 2023,
            month: 2,
            day: 29
        })
    );
    assert_eq!(
        CivilDate::new(2023, 4, 31),
        Err(DateError::InvalidDay {
            year: 2023,
            month: 4,
            day: 31
        })
    );
    assert_eq!(
        CivilDate::new(2023, 1, 0),
        Err(DateError::InvalidDay {
            year: 2023,
            month: 1,
            day: 0
        })
    );
    assert_eq!(CivilDate::new(2023, 0, 1), Err(DateError::InvalidMonth(0)));
    assert_eq!(
        CivilDate::new(2023, 13, 1),
        Err(DateError::InvalidMonth(13))
    );
    assert_eq!(CivilDate::new(0, 1, 1), Err(DateError::InvalidYear(0)));
    assert_eq!(
        CivilDate::new(10_000, 1, 1),
        Err(DateError::InvalidYear(10_000))
    );
}

#[test]
fn civil_time_validation_and_display() {
    let noon = time(12, 0, 0, 0);
    assert_eq!(noon.hour(), 12);
    assert_eq!(noon.minute(), 0);
    assert_eq!(noon.second(), 0);
    assert_eq!(noon.nanosecond(), 0);
    assert_eq!(noon.to_string(), "12:00:00");
    assert_eq!(time(1, 2, 3, 0).to_string(), "01:02:03");
    assert_eq!(time(1, 2, 3, 450_000_000).to_string(), "01:02:03.45");

    assert_eq!(CivilTime::new(24, 0, 0, 0), Err(DateError::InvalidHour(24)));
    assert_eq!(
        CivilTime::new(0, 60, 0, 0),
        Err(DateError::InvalidMinute(60))
    );
    assert_eq!(
        CivilTime::new(0, 0, 60, 0),
        Err(DateError::InvalidSecond(60))
    );
    assert_eq!(
        CivilTime::new(0, 0, 0, 1_000_000_000),
        Err(DateError::InvalidNanosecond(1_000_000_000))
    );
    assert!(CivilTime::new(23, 59, 59, 999_999_999).is_ok());
}

#[test]
fn time_fraction_conversions() {
    let cases = [
        (time(0, 0, 0, 0), 0.0),
        (time(6, 0, 0, 0), 0.25),
        (time(12, 0, 0, 0), 0.5),
        (time(18, 0, 0, 0), 0.75),
        (time(1, 0, 0, 0), 1.0 / 24.0),
        (time(0, 1, 0, 0), 1.0 / 1440.0),
        (time(0, 0, 1, 0), 1.0 / 86400.0),
    ];
    for (value, expected) in cases {
        assert!(
            (value.to_fraction() - expected).abs() < 1e-15,
            "fraction for {value}"
        );
        let round_trip = CivilTime::from_fraction(value.to_fraction()).expect("valid fraction");
        assert_eq!(round_trip, value, "round trip for {value}");
    }

    let precise = time(12, 34, 56, 789_123_456);
    let fraction = precise.to_fraction();
    assert_eq!(
        CivilTime::from_fraction(fraction).expect("precise round trip"),
        precise
    );

    let almost_midnight = time(23, 59, 59, 0);
    assert_eq!(
        CivilTime::from_fraction(almost_midnight.to_fraction()).expect("valid"),
        almost_midnight
    );
}

#[test]
fn time_fraction_boundaries_and_errors() {
    assert_eq!(
        CivilTime::from_fraction(0.0).expect("midnight"),
        time(0, 0, 0, 0)
    );
    // 0.9999999999999999 rounds to a full day and wraps to midnight.
    let wrapped = CivilTime::from_fraction(0.999_999_999_999_999_9).expect("wraps");
    assert_eq!(wrapped, time(0, 0, 0, 0));
    assert_eq!(
        CivilTime::from_fraction(1.0),
        Err(DateError::FractionOutOfRange)
    );
    assert_eq!(
        CivilTime::from_fraction(-0.001),
        Err(DateError::FractionOutOfRange)
    );
    assert_eq!(
        CivilTime::from_fraction(f64::NAN),
        Err(DateError::FractionOutOfRange)
    );
    assert_eq!(
        CivilTime::from_fraction(f64::INFINITY),
        Err(DateError::FractionOutOfRange)
    );
    assert_eq!(
        CivilTime::from_fraction(f64::NEG_INFINITY),
        Err(DateError::FractionOutOfRange)
    );
}

#[test]
fn date_1900_key_serial_numbers() {
    let system = DateSystem::Date1900;
    assert_eq!(system.date_to_serial(date(1900, 1, 1)), Ok(1.0));
    assert_eq!(system.date_to_serial_integer(date(1900, 1, 1)), Ok(1));
    assert_eq!(system.date_to_serial(date(1900, 2, 28)), Ok(59.0));
    assert_eq!(system.date_to_serial(date(1900, 3, 1)), Ok(61.0));
    assert_eq!(system.date_to_serial(date(2000, 1, 1)), Ok(36_526.0));
    assert_eq!(system.date_to_serial(date(2024, 2, 29)), Ok(45_351.0));
    assert_eq!(system.date_to_serial(date(2024, 3, 1)), Ok(45_352.0));
    assert_eq!(system.date_to_serial(date(9999, 12, 31)), Ok(2_958_465.0));
    assert_eq!(EXCEL_1900_LEAP_DAY_SERIAL, 60.0);
    assert!(system.is_fake_1900_leap_day(60));
    assert!(!system.is_fake_1900_leap_day(61));
}

#[test]
fn date_1900_reverse_key_serial_numbers() {
    let system = DateSystem::Date1900;
    assert_eq!(system.serial_to_date(1.0), Ok(date(1900, 1, 1)));
    assert_eq!(system.serial_to_date_integer(59), Ok(date(1900, 2, 28)));
    assert_eq!(system.serial_to_date(61.0), Ok(date(1900, 3, 1)));
    assert_eq!(system.serial_to_date(36_526.0), Ok(date(2000, 1, 1)));
    assert_eq!(system.serial_to_date(45_351.0), Ok(date(2024, 2, 29)));
    assert_eq!(system.serial_to_date(2_958_465.0), Ok(date(9999, 12, 31)));
    assert_eq!(
        system.serial_to_date_integer(60),
        Err(DateError::Excel1900LeapDay)
    );
    assert_eq!(
        system.serial_to_date(60.0),
        Err(DateError::Excel1900LeapDay)
    );
    assert_eq!(
        system.serial_to_date(60.5),
        Err(DateError::Excel1900LeapDay)
    );
}

#[test]
fn date_1900_serial_zero_and_negative_boundaries() {
    let system = DateSystem::Date1900;
    assert_eq!(system.serial_to_date_integer(0), Ok(date(1899, 12, 31)));
    assert_eq!(system.serial_to_date(0.0), Ok(date(1899, 12, 31)));
    assert_eq!(system.date_to_serial(date(1899, 12, 31)), Ok(0.0));
    assert_eq!(
        system.date_to_serial(date(1899, 12, 30)),
        Err(DateError::BeforeEpoch)
    );
    assert_eq!(
        system.serial_to_date_integer(-1),
        Err(DateError::NegativeSerial)
    );
    assert_eq!(system.serial_to_date(-0.5), Err(DateError::NegativeSerial));
    assert_eq!(system.serial_to_date(-1.0), Err(DateError::NegativeSerial));
    assert_eq!(system.serial_to_date(-0.0), Ok(date(1899, 12, 31)));
    assert_eq!(
        system.serial_to_date(2_958_466.0),
        Err(DateError::SerialOutOfRange)
    );
    assert_eq!(
        system.serial_to_date(f64::NAN),
        Err(DateError::NonFiniteSerial)
    );
    assert_eq!(
        system.serial_to_date(f64::INFINITY),
        Err(DateError::NonFiniteSerial)
    );
    // Date plus time past the last representable day is still accepted within that day.
    let (max_date, max_time) = system
        .serial_to_date_time(2_958_465.75)
        .expect("max date with time");
    assert_eq!(max_date, date(9999, 12, 31));
    assert_eq!(max_time, time(18, 0, 0, 0));
    assert_eq!(
        system.serial_to_date_time(2_958_466.0),
        Err(DateError::SerialOutOfRange)
    );
}

#[test]
fn date_1904_key_serial_numbers() {
    let system = DateSystem::Date1904;
    assert!(system.is_1904());
    assert_eq!(system.date_to_serial(date(1904, 1, 1)), Ok(0.0));
    assert_eq!(system.date_to_serial(date(1904, 2, 29)), Ok(59.0));
    assert_eq!(system.date_to_serial(date(1904, 3, 1)), Ok(60.0));
    assert_eq!(system.serial_to_date(0.0), Ok(date(1904, 1, 1)));
    assert_eq!(system.serial_to_date(59.0), Ok(date(1904, 2, 29)));
    assert_eq!(system.serial_to_date(60.0), Ok(date(1904, 3, 1)));
    assert!(!system.is_fake_1900_leap_day(60));
    assert_eq!(system.date_to_serial(date(2000, 1, 1)), Ok(35_064.0));
    assert_eq!(system.serial_to_date(35_064.0), Ok(date(2000, 1, 1)));
    assert_eq!(system.date_to_serial(date(9999, 12, 31)), Ok(2_957_003.0));
    assert_eq!(system.serial_to_date(2_957_003.0), Ok(date(9999, 12, 31)));
    assert_eq!(
        system.serial_to_date(2_957_004.0),
        Err(DateError::SerialOutOfRange)
    );
    assert_eq!(
        system.date_to_serial(date(1903, 12, 31)),
        Err(DateError::BeforeEpoch)
    );
    assert_eq!(system.serial_to_date(-0.25), Err(DateError::NegativeSerial));
}

#[test]
fn date_1900_and_1904_serials_differ_by_1462() {
    assert_eq!(DateSystem::Date1900.max_serial(), MAX_SERIAL_1900);
    assert_eq!(DateSystem::Date1904.max_serial(), MAX_SERIAL_1904);
    assert_eq!(MAX_SERIAL_1900 - MAX_SERIAL_1904, DATE_1904_OFFSET);
    assert_eq!(DATE_1904_OFFSET, 1462);
    assert_eq!(DateSystem::Date1900.serial_offset_from_1900(), 0);
    assert_eq!(DateSystem::Date1904.serial_offset_from_1900(), 1462);

    for d in [
        date(1904, 1, 1),
        date(1904, 2, 29),
        date(2000, 1, 1),
        date(2024, 12, 31),
        date(9999, 12, 31),
    ] {
        let serial_1900 = DateSystem::Date1900
            .date_to_serial_integer(d)
            .expect("1900 serial");
        let serial_1904 = DateSystem::Date1904
            .date_to_serial_integer(d)
            .expect("1904 serial");
        assert_eq!(serial_1900 - serial_1904, DATE_1904_OFFSET, "date {d}");
    }
    assert_eq!(DateSystem::default(), DateSystem::Date1900);
}

#[test]
fn date_time_fractional_serial_conversions() {
    let system = DateSystem::Date1900;
    let noon = time(12, 0, 0, 0);
    assert_eq!(
        system
            .date_time_to_serial(date(1900, 1, 1), noon)
            .expect("date time"),
        1.5
    );
    assert_eq!(
        system.serial_to_date_time(1.5).expect("serial"),
        (date(1900, 1, 1), noon)
    );
    assert_eq!(
        system.serial_to_date_time(0.5).expect("time only"),
        (date(1899, 12, 31), noon)
    );
    assert_eq!(system.serial_to_time(1.5).expect("time part"), noon);
    assert_eq!(system.serial_to_time(0.5).expect("time part"), noon);
    assert_eq!(
        system.serial_to_time(1.25).expect("time part"),
        time(6, 0, 0, 0)
    );
    assert_eq!(
        system.serial_to_time(0.0).expect("midnight"),
        time(0, 0, 0, 0)
    );
    assert_eq!(system.serial_to_time(-0.25), Err(DateError::NegativeSerial));
    assert_eq!(
        system.serial_to_time(f64::NAN),
        Err(DateError::NonFiniteSerial)
    );
    assert_eq!(DateSystem::time_to_fraction(noon), 0.5);
    assert_eq!(
        DateSystem::fraction_to_time(0.25).expect("quarter"),
        time(6, 0, 0, 0)
    );
    assert_eq!(
        DateSystem::fraction_to_time(1.0),
        Err(DateError::FractionOutOfRange)
    );

    assert_eq!(
        system
            .date_time_to_serial(date(1904, 1, 1), time(18, 0, 0, 0))
            .expect("1900 epoch"),
        1_462.75
    );
    assert_eq!(
        DateSystem::Date1904
            .date_time_to_serial(date(1904, 1, 1), time(18, 0, 0, 0))
            .expect("1904 epoch"),
        0.75
    );
    assert_eq!(
        system
            .serial_to_date_time(61.5)
            .expect("1900 march with time"),
        (date(1900, 3, 1), noon)
    );
    assert_eq!(
        DateSystem::Date1904
            .serial_to_date_time(60.75)
            .expect("1904 march with time"),
        (date(1904, 3, 1), time(18, 0, 0, 0))
    );
    assert_eq!(
        system.serial_to_date_time(60.5),
        Err(DateError::Excel1900LeapDay)
    );
}

#[test]
fn date_time_round_trips_for_sampled_dates_and_times() {
    let times = [
        time(0, 0, 0, 0),
        time(0, 0, 0, 500_000_000),
        time(6, 30, 15, 0),
        time(12, 0, 0, 0),
        time(18, 45, 30, 250_000_000),
        time(23, 59, 59, 0),
    ];
    let dates = [
        date(1900, 1, 1),
        date(1900, 2, 28),
        date(1900, 3, 1),
        date(1904, 1, 1),
        date(1999, 12, 31),
        date(2000, 2, 29),
        date(2024, 7, 4),
        date(9999, 12, 31),
    ];
    for system in [DateSystem::Date1900, DateSystem::Date1904] {
        for &d in &dates {
            if system == DateSystem::Date1904 && d < date(1904, 1, 1) {
                assert_eq!(
                    system.date_to_serial(d),
                    Err(DateError::BeforeEpoch),
                    "date {d} before 1904 epoch"
                );
                continue;
            }
            for &t in &times {
                let serial = system.date_time_to_serial(d, t).expect("serial");
                let (round_date, round_time) =
                    system.serial_to_date_time(serial).expect("round trip");
                assert_eq!(round_date, d, "date round trip for {d} {t}");
                // Combined date+time serials lose sub-microsecond precision
                // as the serial magnitude grows (see module docs); require
                // the time to round-trip within 100 microseconds.
                let diff_nanos = time_diff_nanos(round_time, t);
                assert!(
                    diff_nanos <= 100_000,
                    "time round trip for {d} {t} differed by {diff_nanos} ns (got {round_time})"
                );
                assert_eq!(system.serial_to_date(serial), Ok(d));
            }
        }
    }
}

fn time_diff_nanos(left: CivilTime, right: CivilTime) -> i128 {
    let left_ns = (left.to_fraction() * 86_400_000_000_000.0) as i128;
    let right_ns = (right.to_fraction() * 86_400_000_000_000.0) as i128;
    (left_ns - right_ns).abs()
}

#[test]
fn generated_date_serial_round_trips() {
    let mut seed: u64 = 0x0ddc_0ffe_e1ee_d123;
    let mut next = || {
        seed = seed
            .wrapping_mul(2_862_933_555_777_941_757)
            .wrapping_add(3_037_000_493);
        seed >> 16
    };
    for system in [DateSystem::Date1900, DateSystem::Date1904] {
        let max_serial = system.max_serial();
        for _ in 0..300 {
            let serial = (next() % (max_serial as u64 + 1)) as i64;
            if system.is_fake_1900_leap_day(serial) {
                assert_eq!(
                    system.serial_to_date_integer(serial),
                    Err(DateError::Excel1900LeapDay)
                );
                continue;
            }
            let d = system.serial_to_date_integer(serial).expect("valid serial");
            let round_trip = system.date_to_serial_integer(d).expect("round trip serial");
            assert_eq!(round_trip, serial, "system {system:?} date {d}");
            // Civil components are always valid.
            assert!(d.year() >= 1 && d.year() <= 9999);
            assert!((1..=12).contains(&d.month()));
            assert!(d.day() >= 1 && d.day() <= 31);
        }
        // Every single day in a leap-year span round-trips exactly.
        let start = system
            .date_to_serial_integer(date(2000, 1, 1))
            .expect("start");
        for offset in 0..=400 {
            let serial = start + offset;
            let d = system.serial_to_date_integer(serial).expect("valid day");
            assert_eq!(system.date_to_serial_integer(d), Ok(serial));
        }
    }
}

#[test]
fn errors_have_human_readable_messages() {
    assert!(DateError::InvalidYear(0).to_string().contains("year"));
    assert!(DateError::InvalidMonth(13).to_string().contains("month"));
    assert!(
        DateError::InvalidDay {
            year: 2023,
            month: 2,
            day: 29
        }
        .to_string()
        .contains("2023-02")
    );
    assert!(DateError::InvalidHour(24).to_string().contains("hour"));
    assert!(DateError::InvalidMinute(60).to_string().contains("minute"));
    assert!(DateError::InvalidSecond(60).to_string().contains("second"));
    assert!(
        DateError::InvalidNanosecond(1_000_000_000)
            .to_string()
            .contains("nanosecond")
    );
    assert!(DateError::NonFiniteSerial.to_string().contains("finite"));
    assert!(DateError::NegativeSerial.to_string().contains("negative"));
    assert!(
        DateError::SerialOutOfRange
            .to_string()
            .contains("9999-12-31")
    );
    assert!(
        DateError::Excel1900LeapDay
            .to_string()
            .contains("1900-02-29")
    );
    assert!(DateError::BeforeEpoch.to_string().contains("epoch"));
    assert!(DateError::FractionOutOfRange.to_string().contains("[0, 1)"));
}
