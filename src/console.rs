//! `println!`: writes to both the HDMI screen and the UART, and keeps the latest messages for
//! the log.

use crate::{clock, lock::Lock, screen, timer, uart};
use alloc::{format, vec, vec::Vec};
use core::{
    fmt,
    sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::Relaxed},
};

const HISTORY_SIZE: usize = 64 * 1024;

/// Latest messages, each line with the date, if it is known, and the time since the start. The byte in position `n` goes in `n` modulo the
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
                if let Some(date) = clock::local_date(time) {
                    let _ = write!(History, "{date} ");
                }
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
        let position = position.min(end);
        let start = position.max(end.saturating_sub(HISTORY_SIZE));
        let count = buffer.len().min(end - start);
        for (position, byte) in (start..).zip(&mut buffer[..count]) {
            *byte = HISTORY[position % HISTORY_SIZE].load(Relaxed);
        }
        (start - position, count)
    })
}

/// Adds the date to the lines without it: those from before it was known, if it is now.
pub fn with_dates(text: &[u8]) -> Vec<u8> {
    let mut dated = Vec::with_capacity(text.len());
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        if let Some(date) = line_time(line).and_then(clock::local_date) {
            dated.extend(format!("{date} ").bytes());
        }
        dated.extend(line);
    }
    dated
}

/// Milliseconds since the start of a line that begins with them, like `[   12.345] `.
fn line_time(line: &[u8]) -> Option<u64> {
    let end = line.iter().position(|&byte| byte == b']')?;
    let time = str::from_utf8(line[..end].strip_prefix(b"[")?).ok()?;
    let (seconds, thousandths) = time.trim_start().split_once('.')?;
    let is_time = thousandths.len() == 3 && line[end..].starts_with(b"] ");
    let (seconds, thousandths) = (seconds.parse::<u64>(), thousandths.parse::<u64>());
    is_time.then_some(seconds.ok()?.checked_mul(1000)? + thousandths.ok()?)
}

/// Messages from `position` on, for the computer. Before them there is a line with the position to
/// ask from the next time and, if any are lost, how many bytes.
pub fn messages(position: usize) -> Vec<u8> {
    const MAX_SIZE: usize = 16 << 10;
    // It may be from before the board restarted.
    let position = position.min(written());
    let mut text = vec![0; MAX_SIZE];
    let (lost, count) = history(position, &mut text);
    // Whole lines, if possible.
    let line_end = text[..count].iter().rposition(|&byte| byte == b'\n');
    text.truncate(line_end.map_or(count, |end| end + 1));
    let next = position + lost + text.len();
    [format!("{next} {lost}\n").as_bytes(), &with_dates(&text)].concat()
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
