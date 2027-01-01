//! Date and time. The board has no clock of its own: it does not know them until the
//! network tells it.

use crate::{calendar::Date, lock::Mutex, timer, zone::Zone};
use core::{
    fmt,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// Milliseconds from 1970 until the board was started, or 0 if unknown.
static BOOT_TIME: AtomicU64 = AtomicU64::new(0);

/// The same as the clocks around show it, for whoever cannot wait for `ZONE`.
static LOCAL_BOOT_TIME: AtomicU64 = AtomicU64::new(0);

/// The one of the board, once it is set.
static ZONE: Mutex<Option<Zone>> = Mutex::new(None);

/// Sets the clock and its time zone. Returns by how many milliseconds it moved, if it was already set.
pub fn set(boot_time: u64, zone: Zone) -> Option<i64> {
    ZONE.with(|current| *current = Some(zone));
    let before = BOOT_TIME.swap(boot_time, Relaxed);
    update_offset();
    match before {
        0 => None,
        before => Some(boot_time as i64 - before as i64),
    }
}

/// To be called from time to time, as the offset of the time zone changes twice a year. It can
/// only be used from tasks.
pub fn update_offset() {
    if let Some(now) = now_ms() {
        let offset = to_local(now / 1000) as i64 - (now / 1000) as i64;
        let boot_time = BOOT_TIME.load(Relaxed);
        LOCAL_BOOT_TIME.store(boot_time.saturating_add_signed(offset * 1000), Relaxed);
    }
}

/// Milliseconds since 1970 that the clocks around showed when the board started, if the time is
/// known now. It does not wait for anybody.
pub fn local_start() -> Option<u64> {
    match LOCAL_BOOT_TIME.load(Relaxed) {
        0 => None,
        boot_time => Some(boot_time),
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

/// Undoes `to_local`. In the hour that is repeated once a year, it may be one hour away.
pub fn from_local(local: u64) -> u64 {
    let zone = ZONE.with(|zone| *zone);
    let offset = |time| zone.map_or(0, |zone| zone.at(time).1);
    let close = local.saturating_add_signed(-offset(local));
    local.saturating_add_signed(-offset(close))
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
