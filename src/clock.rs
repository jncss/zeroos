//! Date and time. The board has no clock of its own: it does not know them until the
//! network tells it.

use crate::{lock::Mutex, timer, zone::Zone};
use core::{
    fmt,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

pub const DAY: u64 = 86_400;

/// Milliseconds from 1970 until the board was started, or 0 if unknown.
static BOOT_TIME: AtomicU64 = AtomicU64::new(0);

/// The one of the board, once it is set.
static ZONE: Mutex<Option<Zone>> = Mutex::new(None);

/// Sets the clock and its time zone. Returns by how many milliseconds it moved, if it was already set.
pub fn set(boot_time: u64, zone: Zone) -> Option<i64> {
    ZONE.with(|current| *current = Some(zone));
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

/// The time now, as the clocks around show it, in seconds since 1970: for the dates of the
/// files. It can only be used from tasks.
pub fn local_time() -> Option<u64> {
    let time = at(timer::uptime_ms())?;
    let (_, offset) = ZONE.with(|zone| *zone)?.at(time);
    Some(time.saturating_add_signed(offset))
}

/// A moment, in seconds since 1970, to be shown in a time zone.
pub struct Moment(pub u64, pub Zone);

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Moment(time, zone) = self;
        let (name, offset) = zone.at(*time);
        let local = time.saturating_add_signed(offset);
        let (year, month, day) = date(local / DAY);
        let second = local % DAY;
        let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
        write!(
            f,
            "{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} {name}"
        )
    }
}

/// Year, month and day, from the days since January 1, 1970.
pub fn date(days: u64) -> (u64, u64, u64) {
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

/// Days from January 1, 1970 until the first one of a month.
pub fn days_until(year: u64, month: u64) -> u64 {
    let years: u64 = (1970..year).map(year_days).sum();
    let months: u64 = (1..month).map(|month| month_days(year, month)).sum();
    years + months
}

fn year_days(year: u64) -> u64 {
    337 + month_days(year, 2)
}

pub fn month_days(year: u64, month: u64) -> u64 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
