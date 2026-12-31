//! Date and time. The board has no clock of its own: it does not know them until the
//! network tells it.

use crate::{calendar::Date, lock::Mutex, timer, zone::Zone};
use core::{
    fmt,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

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

/// Milliseconds from 1970 until now, if the time is known.
pub fn now_ms() -> Option<u64> {
    match BOOT_TIME.load(Relaxed) {
        0 => None,
        boot_time => Some(boot_time + timer::uptime_ms()),
    }
}

/// The time now, as the clocks around show it, in seconds since 1970: for the dates of the
/// files. It can only be used from tasks.
pub fn local_time() -> Option<u64> {
    at(timer::uptime_ms()).map(to_local)
}

/// Converts seconds since 1970 to those that the clocks around show, or leaves them as they are if
/// the time zone is not known yet. It can only be used from tasks.
pub fn to_local(time: u64) -> u64 {
    let offset = ZONE.with(|zone| *zone).map_or(0, |zone| zone.at(time).1);
    time.saturating_add_signed(offset)
}

/// A moment, in seconds since 1970, to be shown in a time zone.
pub struct Moment(pub u64, pub Zone);

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Moment(time, zone) = self;
        let (name, offset) = zone.at(*time);
        let local = time.saturating_add_signed(offset);
        write!(f, "{} {name}", Date::new(local))
    }
}
