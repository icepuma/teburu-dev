//! Excel date systems and civil date/time <-> serial number conversions.
//!
//! Teburu implements the conversions from scratch (no `chrono` or external crates)
//! using the proleptic Gregorian calendar and the two Excel epoch systems:
//!
//! # 1900 date system ([`DateSystem::Date1900`])
//!
//! The default Excel system for Windows. Its documented quirks are preserved:
//!
//! - Serial `1` is `1900-01-01`.
//! - Serial `59` is `1900-02-28`.
//! - Serial `60` is Excel's fictitious leap day `1900-02-29` (the Lotus 1-2-3
//!   compatibility bug). `1900-02-29` is not a valid Gregorian [`CivilDate`];
//!   converting serial `60` returns [`DateError::Excel1900LeapDay`], and
//!   [`DateSystem::date_to_serial`] rejects a hypothetical civil `1900-02-29`
//!   before conversion.
//! - Serial `61` is `1900-03-01`. All dates from March 1900 onward are therefore
//!   shifted by one serial relative to a pure day count.
//! - Serial `0` maps to `1899-12-31` in [`CivilDate`] (the proleptic date adjacent
//!   to Excel's fictional `1900-01-00` zero day). Round-tripping serial `0`
//!   therefore yields `1899-12-31 -> 0`.
//! - Negative serials are rejected with [`DateError::NegativeSerial`]: Excel does
//!   not represent dates before its epoch as date serials (display shows `#####`).
//!   [`DateSystem::date_to_serial`] returns [`DateError::BeforeEpoch`] for dates
//!   before `1899-12-31`.
//! - The maximum serial is `2_958_465` (`9999-12-31`); larger serials return
//!   [`DateError::SerialOutOfRange`].
//!
//! # 1904 date system ([`DateSystem::Date1904`])
//!
//! Used by some Mac workbooks. Serial `0` is `1904-01-01`, there is no fake leap
//! day, and `1904-02-29` (1904 is a Gregorian leap year) is serial `59`; serial
//! `60` is `1904-03-01`. Dates before `1904-01-01` return
//! [`DateError::BeforeEpoch`]. The maximum serial is `2_957_003` (`9999-12-31`),
//! exactly 1,462 less than the 1900-system maximum.
//!
//! # Fractional days and precision
//!
//! Excel stores dates and times in one `f64` where the integer part is the date
//! serial and the fraction is the time of day. [`CivilTime`] stores nanoseconds
//! for conversion convenience, while serial conversion rounds to the nearest
//! nanosecond. Because an `f64` has about 15–17 significant decimal digits, time
//! precision in a large date+time serial is limited by the ULP of the combined
//! value (tens of microseconds near serial 3,000,000); time-only fractions near
//! `[0, 1)` have sub-nanosecond resolution. This mirrors the precision envelope
//! of Excel's numeric cell format.
//!
//! # Examples
//!
//! ```
//! use teburu_core::date::{CivilDate, CivilTime, DateSystem};
//!
//! let system = DateSystem::Date1900;
//! let date = CivilDate::new(2000, 1, 1).expect("valid date");
//! assert_eq!(system.date_to_serial(date).expect("serial"), 36_526.0);
//!
//! let epoch = system.serial_to_date(1.0).expect("serial 1");
//! assert_eq!(epoch, CivilDate::new(1900, 1, 1).expect("valid date"));
//!
//! let time = CivilTime::from_hms(12, 0, 0).expect("noon");
//! let serial = system
//!     .date_time_to_serial(date, time)
//!     .expect("date + time");
//! assert_eq!(serial, 36_526.5);
//! ```

use std::fmt;

/// Number of nanoseconds in one civil day (24 * 60 * 60 * 1_000_000_000).
const NANOS_PER_SECOND: u64 = 1_000_000_000;
const NANOS_PER_MINUTE: u64 = 60 * NANOS_PER_SECOND;
const NANOS_PER_HOUR: u64 = 60 * NANOS_PER_MINUTE;
const NANOS_PER_DAY: u64 = 24 * NANOS_PER_HOUR;

/// Smallest supported Gregorian year (for [`CivilDate`]).
pub const MIN_YEAR: i32 = 1;
/// Largest supported Gregorian year (for [`CivilDate`]).
pub const MAX_YEAR: i32 = 9999;

/// Excel's fictitious `1900-02-29` serial number in the 1900 date system.
pub const EXCEL_1900_LEAP_DAY_SERIAL: f64 = 60.0;

/// Maximum date serial in the 1900 system (`9999-12-31`).
pub const MAX_SERIAL_1900: i64 = 2_958_465;

/// Maximum date serial in the 1904 system (`9999-12-31`).
pub const MAX_SERIAL_1904: i64 = 2_957_003;

/// Offset between 1900-system and 1904-system serials for the same date.
pub const DATE_1904_OFFSET: i64 = 1_462;

/// Result type with [`DateError`] used by date conversion APIs.
pub type DateResult<T> = Result<T, DateError>;

/// Errors produced by date/time validation and serial conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateError {
    /// Year outside [`MIN_YEAR`]..=[`MAX_YEAR`].
    InvalidYear(i32),
    /// Month outside 1..=12.
    InvalidMonth(u8),
    /// Day outside the valid range for the year/month (including 1900-02-29).
    InvalidDay {
        /// Year of the rejected date.
        year: i32,
        /// Month of the rejected date.
        month: u8,
        /// Day of the rejected date.
        day: u8,
    },
    /// Hour outside 0..=23.
    InvalidHour(u8),
    /// Minute outside 0..=59.
    InvalidMinute(u8),
    /// Second outside 0..=59.
    InvalidSecond(u8),
    /// Nanosecond outside 0..=999_999_999.
    InvalidNanosecond(u32),
    /// Serial was `NaN` or infinite.
    NonFiniteSerial,
    /// Serial was negative; Excel date serials start at 0.
    NegativeSerial,
    /// Serial exceeds the maximum representable date (`9999-12-31`) in the system.
    SerialOutOfRange,
    /// Serial 60 in the 1900 system denotes the nonexistent date 1900-02-29.
    Excel1900LeapDay,
    /// The civil date precedes the system's epoch (1899-12-31 or 1904-01-01).
    BeforeEpoch,
    /// A time-of-day fraction was outside `[0, 1)` or non-finite.
    FractionOutOfRange,
}

impl fmt::Display for DateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidYear(year) => {
                write!(
                    formatter,
                    "year {year} is out of range ({MIN_YEAR}..={MAX_YEAR})"
                )
            }
            Self::InvalidMonth(month) => {
                write!(formatter, "month {month} is out of range (1..=12)")
            }
            Self::InvalidDay { year, month, day } => {
                write!(formatter, "day {day} is invalid for {year:04}-{month:02}")
            }
            Self::InvalidHour(hour) => write!(formatter, "hour {hour} is out of range (0..=23)"),
            Self::InvalidMinute(minute) => {
                write!(formatter, "minute {minute} is out of range (0..=59)")
            }
            Self::InvalidSecond(second) => {
                write!(formatter, "second {second} is out of range (0..=59)")
            }
            Self::InvalidNanosecond(nanos) => {
                write!(
                    formatter,
                    "nanosecond {nanos} is out of range (0..=999999999)"
                )
            }
            Self::NonFiniteSerial => formatter.write_str("serial value must be finite"),
            Self::NegativeSerial => {
                formatter.write_str("date serial cannot be negative in Excel date systems")
            }
            Self::SerialOutOfRange => formatter.write_str("date serial exceeds 9999-12-31"),
            Self::Excel1900LeapDay => {
                formatter.write_str("serial 60 in the 1900 system is the fictional 1900-02-29")
            }
            Self::BeforeEpoch => formatter.write_str("date precedes the date system's epoch"),
            Self::FractionOutOfRange => {
                formatter.write_str("time fraction must be finite and in [0, 1)")
            }
        }
    }
}

impl std::error::Error for DateError {}

/// Excel date system (epoch) selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DateSystem {
    /// 1900 date system (default on Windows), including the serial-60 leap-year bug.
    #[default]
    Date1900,
    /// 1904 date system (historically used on Mac), with epoch 1904-01-01 = 0.
    Date1904,
}

impl DateSystem {
    /// Returns whether this is the 1904 date system.
    #[must_use]
    pub const fn is_1904(self) -> bool {
        matches!(self, Self::Date1904)
    }

    /// Maximum valid date serial (`9999-12-31`) for this system.
    #[must_use]
    pub const fn max_serial(self) -> i64 {
        match self {
            Self::Date1900 => MAX_SERIAL_1900,
            Self::Date1904 => MAX_SERIAL_1904,
        }
    }

    /// Offset added to a 1904-system serial to obtain the equivalent 1900-system serial.
    #[must_use]
    pub const fn serial_offset_from_1900(self) -> i64 {
        match self {
            Self::Date1900 => 0,
            Self::Date1904 => DATE_1904_OFFSET,
        }
    }

    /// Returns whether an integer date serial denotes the 1900-system fictional leap day.
    #[must_use]
    pub const fn is_fake_1900_leap_day(self, date_serial: i64) -> bool {
        matches!(self, Self::Date1900) && date_serial == 60
    }

    /// Converts a civil date to an exact integer date serial.
    ///
    /// # Errors
    ///
    /// Returns [`DateError::BeforeEpoch`] if the date is earlier than `1899-12-31`
    /// (1900 system) or `1904-01-01` (1904 system), and
    /// [`DateError::SerialOutOfRange`] if the computed serial exceeds this system's
    /// maximum.
    pub fn date_to_serial_integer(self, date: CivilDate) -> DateResult<i64> {
        let serial = match self {
            Self::Date1900 => {
                let days = date.days_since_unix_epoch() - days_from_civil(1899, 12, 31);
                if days < 0 {
                    return Err(DateError::BeforeEpoch);
                }
                if days >= 60 {
                    // 1900-03-01 and later: add the fictitious 1900-02-29 serial.
                    days + 1
                } else {
                    days
                }
            }
            Self::Date1904 => {
                let days = date.days_since_unix_epoch() - days_from_civil(1904, 1, 1);
                if days < 0 {
                    return Err(DateError::BeforeEpoch);
                }
                days
            }
        };
        if serial > self.max_serial() {
            return Err(DateError::SerialOutOfRange);
        }
        Ok(serial)
    }

    /// Converts a civil date to an integer-valued Excel serial as `f64`.
    ///
    /// # Errors
    ///
    /// See [`Self::date_to_serial_integer`].
    pub fn date_to_serial(self, date: CivilDate) -> DateResult<f64> {
        self.date_to_serial_integer(date)
            .map(|serial| serial as f64)
    }

    /// Converts an integer date serial to a Gregorian civil date.
    ///
    /// # Errors
    ///
    /// Returns [`DateError::NegativeSerial`] for negative serials,
    /// [`DateError::Excel1900LeapDay`] for serial 60 in the 1900 system,
    /// [`DateError::SerialOutOfRange`] above the system maximum, and
    /// [`DateError::InvalidYear`] if the resulting year is outside the representable
    /// civil range.
    pub fn serial_to_date_integer(self, serial: i64) -> DateResult<CivilDate> {
        if serial < 0 {
            return Err(DateError::NegativeSerial);
        }
        if serial > self.max_serial() {
            return Err(DateError::SerialOutOfRange);
        }
        let days_since_unix = match self {
            Self::Date1900 => {
                if serial == 60 {
                    return Err(DateError::Excel1900LeapDay);
                }
                let base = days_from_civil(1899, 12, 31);
                if serial < 60 {
                    base + serial
                } else {
                    base + serial - 1
                }
            }
            Self::Date1904 => days_from_civil(1904, 1, 1) + serial,
        };
        let (year, month, day) = civil_from_days(days_since_unix);
        let date = CivilDate::new(year, month, day)?;
        Ok(date)
    }

    /// Converts a finite, non-negative date serial to a civil date.
    ///
    /// The fractional part is ignored (`floor(serial)` selects the calendar day);
    /// use [`Self::serial_to_date_time`] to keep the time of day. Serial `0` maps
    /// to `1899-12-31` in the 1900 system and `1904-01-01` in the 1904 system.
    ///
    /// # Errors
    ///
    /// Returns [`DateError::NonFiniteSerial`] for `NaN`/infinity,
    /// [`DateError::NegativeSerial`] for negative values,
    /// [`DateError::SerialOutOfRange`] if the day exceeds the system maximum, and
    /// [`DateError::Excel1900LeapDay`] for serials whose day is 60 in the 1900 system.
    pub fn serial_to_date(self, serial: f64) -> DateResult<CivilDate> {
        let day = validate_serial(serial, self.max_serial())?;
        self.serial_to_date_integer(day)
    }

    /// Converts a civil date and time of day to a fractional Excel serial.
    ///
    /// # Errors
    ///
    /// See [`Self::date_to_serial_integer`]; the time component is already validated
    /// by [`CivilTime`].
    pub fn date_time_to_serial(self, date: CivilDate, time: CivilTime) -> DateResult<f64> {
        let serial = self.date_to_serial_integer(date)?;
        Ok(serial as f64 + time.to_fraction())
    }

    /// Converts a fractional Excel serial to a civil date and time of day.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::serial_to_date`], plus
    /// [`DateError::FractionOutOfRange`] if the residual fraction cannot be
    /// normalized into a valid [`CivilTime`].
    pub fn serial_to_date_time(self, serial: f64) -> DateResult<(CivilDate, CivilTime)> {
        let day = validate_serial(serial, self.max_serial())?;
        let date = self.serial_to_date_integer(day)?;
        let fraction = serial - day as f64;
        let time = CivilTime::from_fraction(fraction)?;
        Ok((date, time))
    }

    /// Converts a fractional serial to its time-of-day component.
    ///
    /// The integer date part is discarded (for example `1.5` yields `12:00:00`).
    /// Negative serials are rejected with [`DateError::NegativeSerial`].
    ///
    /// # Errors
    ///
    /// Returns [`DateError::NonFiniteSerial`] for `NaN`/infinity,
    /// [`DateError::NegativeSerial`] for negative values, or
    /// [`DateError::FractionOutOfRange`] if the fractional part cannot be represented.
    pub fn serial_to_time(self, serial: f64) -> DateResult<CivilTime> {
        if !serial.is_finite() {
            return Err(DateError::NonFiniteSerial);
        }
        if serial < 0.0 {
            return Err(DateError::NegativeSerial);
        }
        let day = serial.floor();
        let fraction = serial - day;
        CivilTime::from_fraction(fraction)
    }

    /// Returns the fractional-day serial (`[0, 1)`) for a time of day.
    ///
    /// This value is independent of the date system.
    #[must_use]
    pub fn time_to_fraction(time: CivilTime) -> f64 {
        time.to_fraction()
    }

    /// Converts a fraction in `[0, 1)` into a [`CivilTime`].
    ///
    /// # Errors
    ///
    /// Returns [`DateError::FractionOutOfRange`] for non-finite or out-of-range input.
    pub fn fraction_to_time(fraction: f64) -> DateResult<CivilTime> {
        CivilTime::from_fraction(fraction)
    }
}

fn validate_serial(serial: f64, max_serial: i64) -> DateResult<i64> {
    if !serial.is_finite() {
        return Err(DateError::NonFiniteSerial);
    }
    if serial < 0.0 {
        return Err(DateError::NegativeSerial);
    }
    let day = serial.floor();
    if day > max_serial as f64 {
        return Err(DateError::SerialOutOfRange);
    }
    // `day` is finite, non-negative, and at most `max_serial`, so the cast is exact.
    Ok(day as i64)
}

/// Returns whether `year` is a leap year in the proleptic Gregorian calendar.
#[must_use]
pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Returns the number of days in a Gregorian month.
///
/// # Errors
///
/// Returns [`DateError::InvalidYear`] for years outside `1..=9999` and
/// [`DateError::InvalidMonth`] for months outside `1..=12`.
pub const fn days_in_month(year: i32, month: u8) -> DateResult<u8> {
    if year < MIN_YEAR || year > MAX_YEAR {
        return Err(DateError::InvalidYear(year));
    }
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 => {
            if is_leap_year(year) {
                Ok(29)
            } else {
                Ok(28)
            }
        }
        _ => Err(DateError::InvalidMonth(month)),
    }
}

/// A validated proleptic Gregorian civil date.
///
/// The year range is 1..=9999, matching the representable Excel date window
/// (1900/1904 through 9999). `1900-02-29` is rejected because it is not a
/// Gregorian date; see [`DateSystem`] for Excel's fictitious serial 60 handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    year: i32,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Creates and validates a civil date.
    ///
    /// # Errors
    ///
    /// Returns [`DateError::InvalidYear`], [`DateError::InvalidMonth`], or
    /// [`DateError::InvalidDay`] when a component is out of range.
    pub const fn new(year: i32, month: u8, day: u8) -> DateResult<Self> {
        if year < MIN_YEAR || year > MAX_YEAR {
            return Err(DateError::InvalidYear(year));
        }
        let max_day = match days_in_month(year, month) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if day == 0 || day > max_day {
            return Err(DateError::InvalidDay { year, month, day });
        }
        Ok(Self { year, month, day })
    }

    /// Returns the year.
    #[must_use]
    pub const fn year(self) -> i32 {
        self.year
    }

    /// Returns the month (1..=12).
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// Returns the day of month (1..=31).
    #[must_use]
    pub const fn day(self) -> u8 {
        self.day
    }

    const fn days_since_unix_epoch(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02}",
            self.year, self.month, self.day
        )
    }
}

/// A validated civil time of day with nanosecond precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilTime {
    hour: u8,
    minute: u8,
    second: u8,
    nanosecond: u32,
}

impl CivilTime {
    /// Creates and validates a time of day.
    ///
    /// # Errors
    ///
    /// Returns [`DateError::InvalidHour`], [`DateError::InvalidMinute`],
    /// [`DateError::InvalidSecond`], or [`DateError::InvalidNanosecond`] when a
    /// component is out of range.
    pub const fn new(hour: u8, minute: u8, second: u8, nanosecond: u32) -> DateResult<Self> {
        if hour > 23 {
            return Err(DateError::InvalidHour(hour));
        }
        if minute > 59 {
            return Err(DateError::InvalidMinute(minute));
        }
        if second > 59 {
            return Err(DateError::InvalidSecond(second));
        }
        if nanosecond >= 1_000_000_000 {
            return Err(DateError::InvalidNanosecond(nanosecond));
        }
        Ok(Self {
            hour,
            minute,
            second,
            nanosecond,
        })
    }

    /// Creates a time of day with zero nanoseconds.
    ///
    /// # Errors
    ///
    /// See [`Self::new`].
    pub const fn from_hms(hour: u8, minute: u8, second: u8) -> DateResult<Self> {
        Self::new(hour, minute, second, 0)
    }

    /// Returns the hour (0..=23).
    #[must_use]
    pub const fn hour(self) -> u8 {
        self.hour
    }

    /// Returns the minute (0..=59).
    #[must_use]
    pub const fn minute(self) -> u8 {
        self.minute
    }

    /// Returns the second (0..=59).
    #[must_use]
    pub const fn second(self) -> u8 {
        self.second
    }

    /// Returns the nanosecond within the second (0..=999_999_999).
    #[must_use]
    pub const fn nanosecond(self) -> u32 {
        self.nanosecond
    }

    /// Converts the time of day to a fraction of a day in `[0, 1)`.
    ///
    /// Midnight is `0.0`, noon is `0.5`, and 23:59:59.999999999 is just under `1.0`.
    #[must_use]
    pub fn to_fraction(self) -> f64 {
        let nanos = u64::from(self.hour) * NANOS_PER_HOUR
            + u64::from(self.minute) * NANOS_PER_MINUTE
            + u64::from(self.second) * NANOS_PER_SECOND
            + u64::from(self.nanosecond);
        nanos as f64 / NANOS_PER_DAY as f64
    }

    /// Converts a fraction of a day in `[0, 1)` to a civil time, rounding to the
    /// nearest nanosecond.
    ///
    /// A fraction that rounds up to exactly one full day wraps to `00:00:00`
    /// (this can happen for values within half a nanosecond of `1.0`). Non-finite
    /// values and values outside `[0, 1)` return [`DateError::FractionOutOfRange`].
    pub fn from_fraction(fraction: f64) -> DateResult<Self> {
        if !fraction.is_finite() || !(0.0..1.0).contains(&fraction) {
            return Err(DateError::FractionOutOfRange);
        }
        let rounded_nanos = (fraction * NANOS_PER_DAY as f64).round();
        // `rounded_nanos` is in [0, NANOS_PER_DAY]; cast is safe after clamping.
        let mut total_nanos = rounded_nanos as u64;
        if total_nanos >= NANOS_PER_DAY {
            total_nanos %= NANOS_PER_DAY;
        }
        let hour = (total_nanos / NANOS_PER_HOUR) as u8;
        let remainder = total_nanos % NANOS_PER_HOUR;
        let minute = (remainder / NANOS_PER_MINUTE) as u8;
        let remainder = remainder % NANOS_PER_MINUTE;
        let second = (remainder / NANOS_PER_SECOND) as u8;
        let nanosecond = (remainder % NANOS_PER_SECOND) as u32;
        Ok(Self {
            hour,
            minute,
            second,
            nanosecond,
        })
    }
}

impl fmt::Display for CivilTime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:02}:{:02}:{:02}",
            self.hour, self.minute, self.second
        )?;
        if self.nanosecond != 0 {
            let mut fraction = format!("{:09}", self.nanosecond);
            while fraction.ends_with('0') {
                fraction.pop();
            }
            write!(formatter, ".{fraction}")?;
        }
        Ok(())
    }
}

/// Days from 1970-01-01 to the given proleptic Gregorian civil date.
///
/// Uses Howard Hinnant's civil-calendar algorithm, valid for the full supported
/// year range and well beyond.
const fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let year_of_era = y - era * 400;
    let m = month as i64;
    let day_of_year = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`]: returns `(year, month, day)` for days since 1970-01-01.
const fn civil_from_days(days_since_unix: i64) -> (i32, u8, u8) {
    let z = days_since_unix + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let y = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    (year as i32, month as u8, day as u8)
}

#[cfg(test)]
mod tests {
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
}
