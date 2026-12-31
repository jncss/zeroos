//! Messages of the kernel and of the programs: on the HDMI screen, on the UART and, the latest ones,
//! kept for the log.
//!
//! Each line has when, how serious it is, who says it and what:
//!
//! ```text
//!        3.268        wifi     connected (channel 7, -29 dBm)
//!        3.301 ERROR  blink    not found
//!        6.395        hello  | Hello, world!
//! ```
//!
//! What a program writes has a `|`. The time is in seconds since the start, and `with_dates` changes
//! it for that of the clocks around.

use crate::{
    calendar::Date,
    clock,
    lock::Lock,
    screen::{self, Color},
    timer, uart,
};
use alloc::{format, vec, vec::Vec};
use core::{
    fmt::{self, Write},
    sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering::Relaxed},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Level {
    /// It is not on the screen, where it would hide the rest.
    Detail,
    Normal,
    /// The board has started, and can be used.
    Ready,
    /// It has started, but not everything is as it should be.
    Flawed,
    /// Something is not as it should be, but it goes on.
    Warning,
    Error,
    /// An error that stops the kernel.
    Fatal,
}

const HISTORY_SIZE: usize = 64 * 1024;
/// Characters of the time.
const TIME_SIZE: usize = 12;

/// Latest messages. The byte in position `n` goes in `n` modulo the size. They are only accessed
/// with the lock.
static HISTORY: [AtomicU8; HISTORY_SIZE] = [const { AtomicU8::new(0) }; HISTORY_SIZE];
/// How many bytes there have been in total.
static WRITTEN: AtomicUsize = AtomicUsize::new(0);
/// Which program has left a line without its end, as in `id_of`. 0: none.
static OPEN: AtomicU32 = AtomicU32::new(0);
static ERRORS: AtomicU32 = AtomicU32::new(0);
static WARNINGS: AtomicU32 = AtomicU32::new(0);
/// Whether the UART has colours: not all the terminals understand them.
static HAS_SERIAL_COLORS: AtomicBool = AtomicBool::new(false);

static LOCK: Lock = Lock::new();

impl Level {
    /// How it is written in the log, always with the same size.
    fn mark(self) -> &'static str {
        match self {
            Level::Detail => "detail",
            Level::Normal | Level::Ready | Level::Flawed => "      ",
            Level::Warning => "WARN  ",
            Level::Error => "ERROR ",
            Level::Fatal => "FATAL ",
        }
    }

    /// What there is before the text on the screen, so that the colour is not needed.
    fn label(self) -> &'static str {
        match self {
            Level::Detail | Level::Normal | Level::Ready | Level::Flawed => "",
            Level::Warning => "WARNING: ",
            Level::Error => "ERROR: ",
            Level::Fatal => "*** ",
        }
    }

    fn color(self) -> Color {
        match self {
            Level::Ready => Color::Green,
            Level::Flawed | Level::Warning => Color::Yellow,
            Level::Error | Level::Fatal => Color::Red,
            Level::Detail | Level::Normal => Color::Normal,
        }
    }
}

/// Who writes a line, and how.
#[derive(Clone, Copy)]
struct Writer<'a> {
    level: Level,
    origin: &'a str,
    /// It is the text of a program.
    is_program: bool,
}

impl Writer<'_> {
    fn color(self) -> Color {
        match self.is_program {
            true => Color::White,
            false => self.level.color(),
        }
    }

    fn start_line(self) {
        let time = timer::uptime_ms();
        let (seconds, thousandths) = (time / 1000, time % 1000);
        let (mark, origin) = (self.level.mark(), Origin(self.origin));
        let mut both = Both;
        if HAS_SERIAL_COLORS.load(Relaxed) {
            uart::write(self.color().code());
        }
        let _ = write!(both, "{seconds:>8}.{thousandths:03} {mark} ");
        let _ = match self.is_program {
            true => write!(both, "{origin:<7}| "),
            false => write!(both, "{origin:<8} "),
        };
        if self.level == Level::Detail {
            return;
        }
        if matches!(self.level, Level::Ready | Level::Flawed) {
            screen::write("\n", Color::Normal);
        }
        let _ = write!(OnScreen(Color::Gray), "{seconds:>4}.{thousandths:03}  ");
        let _ = match self.is_program {
            true => write!(OnScreen(Color::Blue), "{origin:<7}")
                .and_then(|()| write!(OnScreen(Color::Gray), "| ")),
            false => write!(OnScreen(Color::Blue), "{origin:<8} "),
        };
        screen::set_margin();
        screen::write(self.level.label(), self.color());
    }

    /// Writes something without ends of line.
    fn write(self, text: &str) {
        let _ = Both.write_str(text);
        if self.level != Level::Detail {
            screen::write(text, self.color());
        }
    }

    fn end_line(self) {
        if HAS_SERIAL_COLORS.load(Relaxed) {
            uart::write(Color::Normal.code());
        }
        let _ = Both.write_str("\n");
        if self.level != Level::Detail {
            screen::write("\n", Color::Normal);
        }
    }
}

impl fmt::Write for Writer<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let id = id_of(self.origin);
        for line in text.split_inclusive('\n') {
            if OPEN.load(Relaxed) != id {
                close_line();
                self.start_line();
                OPEN.store(id, Relaxed);
            }
            let content = line.strip_suffix('\n');
            self.write(content.unwrap_or(line));
            if content.is_some() {
                self.end_line();
                OPEN.store(0, Relaxed);
            }
        }
        Ok(())
    }
}

/// Ends the line that a program has left halfway, if there is one.
fn close_line() {
    if OPEN.load(Relaxed) != 0 {
        OPEN.store(0, Relaxed);
        let writer = Writer {
            level: Level::Normal,
            origin: "",
            is_program: true,
        };
        writer.end_line();
    }
}

/// A number for each name, which is never 0. If two were the same, only their lines would mix.
fn id_of(name: &str) -> u32 {
    let add = |sum: u32, byte: u8| (sum ^ byte as u32).wrapping_mul(0x0100_0193);
    name.bytes().fold(0x811C_9DC5, add) | 1
}

/// Name of whoever writes a line, which must be only one word.
struct Origin<'a>(&'a str);

impl fmt::Display for Origin<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut size = 0;
        for c in self.0.chars() {
            let is_valid = !c.is_whitespace() && !c.is_control() && c != '|';
            f.write_char(if is_valid { c } else { '_' })?;
            size += 1;
        }
        (size..f.width().unwrap_or(0)).try_for_each(|_| f.write_char(' '))
    }
}

/// The UART and the history, which have the same.
struct Both;

impl fmt::Write for Both {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        uart::write(text); // the UART first: it has fewer things that can fail
        let start = WRITTEN.load(Relaxed);
        for (position, byte) in (start..).zip(text.bytes()) {
            HISTORY[position % HISTORY_SIZE].store(byte, Relaxed);
        }
        WRITTEN.store(start + text.len(), Relaxed);
        Ok(())
    }
}

struct OnScreen(Color);

impl fmt::Write for OnScreen {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        screen::write(text, self.0);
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

/// Changes the seconds since the start, at the beginning of each line, for the time that the clocks
/// around showed, if it is known when they did (`start`, as in `clock::local_start`). Each day starts with a line with its date: `day` is the last
/// one there has been, since 1970.
pub fn with_dates(text: &[u8], start: Option<u64>, day: &mut Option<u64>) -> Vec<u8> {
    const DAY_MS: u64 = 24 * 60 * 60 * 1000;
    let mut dated = Vec::with_capacity(text.len());
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        let Some(time) = start.and_then(|start| Some(start + line_time(line)?)) else {
            dated.extend(line);
            continue;
        };
        if *day != Some(time / DAY_MS) {
            *day = Some(time / DAY_MS);
            dated.extend(format!("{:.10}\n", format!("{}", Date::new(time / 1000))).bytes());
        }
        let (seconds, thousandths) = (time % DAY_MS / 1000, time % 1000);
        let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
        let seconds = seconds % 60;
        let time = format!("{hours:02}:{minutes:02}:{seconds:02}.{thousandths:03}");
        dated.extend(time.bytes());
        dated.extend(&line[TIME_SIZE..]);
    }
    dated
}

/// The lines of a text from `with_dates` that have a day.
pub fn days(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = text.split_inclusive(|&byte| byte == b'\n');
    lines.filter(|line| {
        let mut places = line.iter().zip(b"dddd-dd-dd\n");
        line.len() == 11
            && places.all(|(byte, place)| match place {
                b'd' => byte.is_ascii_digit(),
                _ => byte == place,
            })
    })
}

/// Milliseconds since the start of a line that begins with them, like `       12.345 `.
fn line_time(line: &[u8]) -> Option<u64> {
    let (time, rest) = line.split_at_checked(TIME_SIZE)?;
    let (seconds, thousandths) = str::from_utf8(time).ok()?.split_once('.')?;
    let is_time = thousandths.len() == 3 && rest.starts_with(b" ");
    let (seconds, thousandths) = (
        seconds.trim_start().parse::<u64>(),
        thousandths.parse::<u64>(),
    );
    is_time.then_some(seconds.ok()?.checked_mul(1000)? + thousandths.ok()?)
}

/// How many errors and warnings there are in some lines of the log.
pub fn count_problems(text: &str) -> (usize, usize) {
    let is = |line: &str, level: Level| {
        line.get(TIME_SIZE + 1..)
            .is_some_and(|rest| rest.starts_with(level.mark()))
    };
    let count = |levels: &[Level]| {
        let lines = text.lines();
        lines
            .filter(|line| levels.iter().any(|&level| is(line, level)))
            .count()
    };
    (
        count(&[Level::Error, Level::Fatal]),
        count(&[Level::Warning]),
    )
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
    // Whoever asks may not have the date: each answer has it.
    let text = with_dates(&text, clock::local_start(), &mut None);
    [format!("{next} {lost}\n").as_bytes(), &text].concat()
}

/// What the screen shows, as in `screen::copy`, which starts with the position of the messages. If
/// it is still `position`, nothing has changed and it is empty.
pub fn screen(position: usize) -> Vec<u8> {
    let mut copy = Vec::with_capacity(screen::COPY_SIZE);
    LOCK.with(|| {
        let now = written();
        if now != position {
            screen::copy(now, &mut copy);
        }
    });
    copy
}

/// Errors and warnings since the start.
pub fn problems() -> (u32, u32) {
    (ERRORS.load(Relaxed), WARNINGS.load(Relaxed))
}

pub fn set_serial_colors(is_on: bool) {
    HAS_SERIAL_COLORS.store(is_on, Relaxed);
}

/// Writes a whole message of the kernel, not mixed with any other: neither from an interrupt nor
/// from another core. If it has several lines, they are all alike.
pub fn print(level: Level, origin: &str, message: fmt::Arguments) {
    LOCK.with(|| {
        // The lock is held: they need not be changed in one go, which does not work before the MMU.
        let add_one = |count: &AtomicU32| count.store(count.load(Relaxed) + 1, Relaxed);
        match level {
            Level::Warning => add_one(&WARNINGS),
            Level::Error | Level::Fatal => add_one(&ERRORS),
            Level::Detail | Level::Normal | Level::Ready | Level::Flawed => {}
        }
        close_line();
        let mut writer = Writer {
            level,
            origin,
            is_program: false,
        };
        let _ = writeln!(writer, "{message}");
    });
}

/// Writes something of a program, which may be only a part of a line.
pub fn print_program(name: &str, text: fmt::Arguments) {
    LOCK.with(|| {
        let mut writer = Writer {
            level: Level::Normal,
            origin: name,
            is_program: true,
        };
        let _ = write!(writer, "{text}");
    });
}

// They all have who says it, in a word, and what, as in `format!`.
macro_rules! detail {
    ($origin:expr, $($arg:tt)*) => {
        $crate::console::print($crate::console::Level::Detail, $origin, format_args!($($arg)*))
    };
}
macro_rules! note {
    ($origin:expr, $($arg:tt)*) => {
        $crate::console::print($crate::console::Level::Normal, $origin, format_args!($($arg)*))
    };
}
macro_rules! warning {
    ($origin:expr, $($arg:tt)*) => {
        $crate::console::print($crate::console::Level::Warning, $origin, format_args!($($arg)*))
    };
}
macro_rules! error {
    ($origin:expr, $($arg:tt)*) => {
        $crate::console::print($crate::console::Level::Error, $origin, format_args!($($arg)*))
    };
}
/// For the errors that stop the kernel.
macro_rules! fatal {
    ($($arg:tt)*) => {
        $crate::console::print($crate::console::Level::Fatal, "kernel", format_args!($($arg)*))
    };
}
