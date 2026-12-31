//! Date and time. The board has no clock of its own: it asks an internet server for the time, a
//! few seconds after it starts.

pub use crate::calendar::Date;
use crate::{Error, abi, call};

/// A moment, the same all over the world.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Time {
    /// Milliseconds since the start of 1970, in universal time.
    pub unix_ms: u64,
}

impl Time {
    /// `None` if the board does not know it yet.
    pub fn now() -> Option<Self> {
        Self::wait(0).ok()
    }

    /// The same, waiting for it for `timeout_ms` at most.
    pub fn wait(timeout_ms: u32) -> Result<Self, Error> {
        let unix_ms = call(abi::TIME, [timeout_ms as usize, 0, 0, 0])? as u64;
        Ok(Self { unix_ms })
    }

    /// The date in the time zone of the board, which is chosen in its settings.
    pub fn local(self) -> Date {
        let utc = self.unix_ms / 1000;
        let local = call(abi::LOCAL_TIME, [utc as usize, 0, 0, 0]);
        Date::new(local.map_or(utc, |local| local as u64))
    }
}
