//! Date and time. The board has no clock of its own: it does not know them until the
//! network tells it.

use core::{
    fmt,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

const DAY: u64 = 86_400;

/// Milliseconds from 1970 until the board was started, or 0 if unknown.
static BOOT_TIME: AtomicU64 = AtomicU64::new(0);

/// Sets the clock. Returns by how many milliseconds it moved, if it was already set.
pub fn set(boot_time: u64) -> Option<i64> {
    match BOOT_TIME.swap(boot_time, Relaxed) {
        0 => None,
        before => Some(boot_time as i64 - before as i64),
    }
}

/// Seconds from 1970 until `uptime_ms`, if the time is known.
pub fn at(uptime_ms: u64) -> Option<u64> {
    match BOOT_TIME.load(Relaxed) {
        0 => None,
        boot_time => Some((boot_time + uptime_ms) / 1000),
    }
}

/// Time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Utc,
    /// Central European Time, with daylight saving.
    CentralEurope,
}

impl Zone {
    /// Time zone of a country, if known. For Spain, that of the mainland.
    pub fn of_country(country: [u8; 2]) -> Self {
        match &country {
            b"AD" | b"AT" | b"BE" | b"CH" | b"CZ" | b"DE" | b"DK" | b"ES" | b"FR" | b"HR"
            | b"HU" | b"IT" | b"LI" | b"LU" | b"MC" | b"MT" | b"NL" | b"NO" | b"PL" | b"SE"
            | b"SI" | b"SK" | b"SM" => Zone::CentralEurope,
            _ => Zone::Utc,
        }
    }

    /// Seconds ahead of universal time at the moment `time`.
    fn offset(self, time: u64) -> u64 {
        const HOUR: u64 = 3_600;
        if self == Zone::Utc {
            return 0;
        }
        // From the last Sunday of March to that of October, at 1:00 universal time.
        let (year, ..) = date(time / DAY);
        let change = |month| last_sunday(year, month) * DAY + HOUR;
        if (change(3)..change(10)).contains(&time) {
            2 * HOUR
        } else {
            HOUR
        }
    }
}

/// A moment, in seconds since 1970, to be shown in a time zone.
pub struct Moment(pub u64, pub Zone);

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Moment(time, zone) = *self;
        let local = time + zone.offset(time);
        let (year, month, day) = date(local / DAY);
        let second = local % DAY;
        let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
        write!(
            f,
            "{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        )?;
        match zone {
            Zone::Utc => write!(f, " UTC"),
            Zone::CentralEurope => Ok(()),
        }
    }
}

/// Year, month and day, from the days since January 1, 1970.
fn date(days: u64) -> (u64, u64, u64) {
    let (mut year, mut day) = (1970, days);
    while day >= year_days(year) {
        day -= year_days(year);
        year += 1;
    }
    let mut month = 1;
    while day >= month_days(year, month) {
        day -= month_days(year, month);
        month += 1;
    }
    (year, month, day + 1)
}

/// Last Sunday of a month with 31 days, in days since 1970.
fn last_sunday(year: u64, month: u64) -> u64 {
    let years: u64 = (1970..year).map(year_days).sum();
    let months: u64 = (1..month).map(|month| month_days(year, month)).sum();
    let last = years + months + 30;
    // Day 0 was a Thursday: day 3 was a Sunday.
    last - (last + 4) % 7
}

fn year_days(year: u64) -> u64 {
    337 + month_days(year, 2)
}

fn month_days(year: u64, month: u64) -> u64 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
