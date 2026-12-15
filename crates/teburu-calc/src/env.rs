//! Deterministic calculation environment, injected clock/RNG/locale hooks, and
//! evaluation fuel metering.
//!
//! Calculation logic never reads ambient time, randomness, locale, or host
//! state directly. The embedding application supplies a [`CalcEnvironment`]
//! implementation; [`MockEnvironment`] is a deterministic default suitable for
//! tests and headless evaluation.

use std::collections::BTreeMap;
use std::fmt;

use teburu_core::date::{CivilDate, CivilTime};

use crate::coerce::Locale;
use crate::error::EvalError;

/// Injected host environment for volatile functions, randomness, locale, and
/// capability/provider hooks.
///
/// All methods are deterministic when driven by a deterministic implementation.
/// The trait intentionally does not require `Send`/`Sync`; sessions are
/// single-owner and single-threaded.
pub trait CalcEnvironment {
    /// Returns the current civil date and time of day.
    fn now(&self) -> (CivilDate, CivilTime);

    /// Returns today's civil date (defaults to the date part of [`Self::now`]).
    fn today(&self) -> CivilDate {
        self.now().0
    }

    /// Returns today's serial number in `system`, or `None` if the
    /// environment date precedes the system epoch or is out of range.
    fn today_serial(&self, system: teburu_core::date::DateSystem) -> Option<f64> {
        system.date_to_serial(self.today()).ok()
    }

    /// Returns the current date-time serial in `system`, or `None` if out of
    /// range.
    fn now_serial(&self, system: teburu_core::date::DateSystem) -> Option<f64> {
        let (date, time) = self.now();
        system.date_time_to_serial(date, time).ok()
    }

    /// Returns the active numeric locale.
    fn locale(&self) -> &Locale;

    /// Returns the next deterministic pseudo-random number in `[0, 1)`.
    ///
    /// Implementations must advance their own state deterministically; the
    /// evaluator calls this only from functions declared volatile.
    fn next_random(&mut self) -> f64;

    /// Returns an optional host capability/provider text value by name.
    ///
    /// Used by host-dependent functions (`WEBSERVICE`, linked data, etc.) in
    /// later slices; by default no capability is available.
    fn capability(&self, name: &str) -> Option<String> {
        let _ = name;
        None
    }
}

/// Deterministic default/test environment with fixed clock, seeded SplitMix64
/// RNG, configurable locale, and an optional capability map.
#[derive(Debug, Clone)]
pub struct MockEnvironment {
    date: CivilDate,
    time: CivilTime,
    locale: Locale,
    rng_state: u64,
    capabilities: BTreeMap<String, String>,
}

impl MockEnvironment {
    /// Fixed default date used by [`MockEnvironment::default`] (2026-01-01).
    pub const DEFAULT_YEAR: i32 = 2026;
    /// Fixed default month used by [`MockEnvironment::default`].
    pub const DEFAULT_MONTH: u8 = 1;
    /// Fixed default day used by [`MockEnvironment::default`].
    pub const DEFAULT_DAY: u8 = 1;
    /// Fixed default RNG seed used by [`MockEnvironment::default`].
    pub const DEFAULT_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

    /// Creates an environment with the given clock and midnight time, invariant
    /// locale, default seed, and no capabilities.
    #[must_use]
    pub fn new(date: CivilDate, time: CivilTime) -> Self {
        Self {
            date,
            time,
            locale: Locale::en_us(),
            rng_state: Self::DEFAULT_SEED,
            capabilities: BTreeMap::new(),
        }
    }

    /// Creates an environment at midnight on 2026-01-01 with default settings.
    ///
    /// The fixed date/time constants are guaranteed valid; construction never
    /// depends on untrusted input.
    #[must_use]
    pub fn at_default_date() -> Self {
        let date = CivilDate::new(Self::DEFAULT_YEAR, Self::DEFAULT_MONTH, Self::DEFAULT_DAY)
            .expect("fixed default civil date 2026-01-01 is valid");
        let time =
            CivilTime::from_hms(0, 0, 0).expect("fixed default civil time 00:00:00 is valid");
        Self::new(date, time)
    }

    /// Creates an environment at a civil date/time with the invariant locale.
    ///
    /// # Errors
    ///
    /// Returns [`teburu_core::date::DateError`] if year/month/day/time are
    /// invalid.
    pub fn from_civil(
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<Self, teburu_core::date::DateError> {
        let date = CivilDate::new(year, month, day)?;
        let time = CivilTime::from_hms(hour, minute, second)?;
        Ok(Self::new(date, time))
    }

    /// Sets the clock date.
    #[must_use]
    pub const fn with_date(mut self, date: CivilDate) -> Self {
        self.date = date;
        self
    }

    /// Sets the clock time.
    #[must_use]
    pub const fn with_time(mut self, time: CivilTime) -> Self {
        self.time = time;
        self
    }

    /// Sets the numeric locale.
    #[must_use]
    pub fn with_locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    /// Sets the deterministic RNG seed.
    #[must_use]
    pub const fn with_seed(mut self, seed: u64) -> Self {
        self.rng_state = seed;
        self
    }

    /// Adds a host capability/provider text value.
    #[must_use]
    pub fn with_capability(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.capabilities.insert(name.into(), value.into());
        self
    }

    /// Returns the current clock date.
    #[must_use]
    pub const fn date(&self) -> CivilDate {
        self.date
    }

    /// Returns the current clock time.
    #[must_use]
    pub const fn time(&self) -> CivilTime {
        self.time
    }
}

impl Default for MockEnvironment {
    fn default() -> Self {
        Self::at_default_date()
    }
}

impl CalcEnvironment for MockEnvironment {
    fn now(&self) -> (CivilDate, CivilTime) {
        (self.date, self.time)
    }

    fn locale(&self) -> &Locale {
        &self.locale
    }

    fn next_random(&mut self) -> f64 {
        self.rng_state = self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        // Take the top 53 bits to produce an exact f64 in [0, 1).
        let fraction = (z >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0);
        if fraction >= 1.0 { 0.0 } else { fraction }
    }

    fn capability(&self, name: &str) -> Option<String> {
        self.capabilities.get(name).cloned()
    }
}

impl<T: CalcEnvironment + ?Sized> CalcEnvironment for &mut T {
    fn now(&self) -> (CivilDate, CivilTime) {
        (**self).now()
    }

    fn locale(&self) -> &Locale {
        (**self).locale()
    }

    fn next_random(&mut self) -> f64 {
        (**self).next_random()
    }

    fn capability(&self, name: &str) -> Option<String> {
        (**self).capability(name)
    }
}

/// Deterministic evaluation fuel/step counter.
///
/// Each recalculated expression node and metered function loop consumes steps.
/// Exhaustion is reported as [`EvalError::FuelExhausted`] with the configured
/// limit; no partial result is returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fuel {
    limit: u64,
    consumed: u64,
}

impl Fuel {
    /// Creates a fuel counter with the given maximum step budget.
    #[must_use]
    pub const fn new(limit: u64) -> Self {
        Self { limit, consumed: 0 }
    }

    /// Returns the configured step limit.
    #[must_use]
    pub const fn limit(&self) -> u64 {
        self.limit
    }

    /// Returns the number of consumed steps.
    #[must_use]
    pub const fn consumed(&self) -> u64 {
        self.consumed
    }

    /// Returns the remaining step budget.
    #[must_use]
    pub const fn remaining(&self) -> u64 {
        self.limit.saturating_sub(self.consumed)
    }

    /// Consumes `steps` from the budget.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::FuelExhausted`] when the budget would be exceeded.
    pub fn consume(&mut self, steps: u64) -> Result<(), EvalError> {
        let next = self.consumed.saturating_add(steps);
        if next > self.limit {
            return Err(EvalError::FuelExhausted { limit: self.limit });
        }
        self.consumed = next;
        Ok(())
    }
}

impl fmt::Display for Fuel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}/{}", self.consumed, self.limit)
    }
}
