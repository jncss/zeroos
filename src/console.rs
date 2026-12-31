//! `println!`: writes to both the HDMI screen and the UART, and keeps the latest messages for
//! the log.

use crate::{lock::Lock, screen, timer, uart};
use core::{
    fmt,
    sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::Relaxed},
};

const HISTORY_SIZE: usize = 64 * 1024;

/// Latest messages, each line with its time. The byte in position `n` goes in `n` modulo the
/// size. They are only accessed with the lock.
static HISTORY: [AtomicU8; HISTORY_SIZE] = [const { AtomicU8::new(0) }; HISTORY_SIZE];
/// How many bytes there have been in total.
static WRITTEN: AtomicUsize = AtomicUsize::new(0);
static IS_LINE_STARTED: AtomicBool = AtomicBool::new(false);

static LOCK: Lock = Lock::new();

struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        uart::write(s); // the UART first: it has fewer things that can fail
        screen::write(s);
        for line in s.split_inclusive('\n') {
            if !IS_LINE_STARTED.load(Relaxed) {
                let time = timer::uptime_ms();
                let _ = write!(History, "[{:>5}.{:03}] ", time / 1000, time % 1000);
            }
            History.write_str(line)?;
            IS_LINE_STARTED.store(!line.ends_with('\n'), Relaxed);
        }
        Ok(())
    }
}

struct History;

impl fmt::Write for History {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let start = WRITTEN.load(Relaxed);
        for (position, byte) in (start..).zip(s.bytes()) {
            HISTORY[position % HISTORY_SIZE].store(byte, Relaxed);
        }
        WRITTEN.store(start + s.len(), Relaxed);
        Ok(())
    }
}

/// Position after the last message.
pub fn written() -> usize {
    LOCK.with(|| WRITTEN.load(Relaxed))
}

/// Copies to `buffer` the messages from `position` on. Returns how many bytes are lost, because
/// there have been too many messages since then, and how many it has copied after those.
pub fn history(position: usize, buffer: &mut [u8]) -> (usize, usize) {
    LOCK.with(|| {
        let end = WRITTEN.load(Relaxed);
        let start = position.max(end.saturating_sub(HISTORY_SIZE));
        let count = buffer.len().min(end - start);
        for (position, byte) in (start..).zip(&mut buffer[..count]) {
            *byte = HISTORY[position % HISTORY_SIZE].load(Relaxed);
        }
        (start - position, count)
    })
}

/// Writes a whole message, not mixed with any other: neither from an interrupt nor from
/// another core.
pub fn print(args: fmt::Arguments) {
    LOCK.with(|| {
        let _ = fmt::Write::write_fmt(&mut Console, args);
    });
}

#[macro_export]
macro_rules! println {
    () => { $crate::console::print(format_args!("\n")) };
    ($($arg:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}
