//! Log: the messages of the screen, saved on the microSD card.
//!
//! There are several files of limited size. Each time the board starts, or the current one is
//! full, the next one is used, and in the end the oldest one is written over. The first line
//! of each file has its number, which never goes back.

use crate::{
    clock, console, fat,
    fatal::{self, Record},
    lock::Mutex,
    restart, sched, timer, trial,
};
use alloc::{format, string::String, vec, vec::Vec};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

const DIRECTORY: &str = "system/logs";
const FILES: usize = 16;
const MAX_SIZE: usize = 64 * 1024;
/// It is written in pieces, not to hold up the messages meanwhile.
const PIECE: usize = 4096;
const HEADER: &str = "log ";

/// How often what is new is saved, and how often it is checked whether the board is about to
/// restart.
const SAVE_MS: u64 = 1000;
const CHECK_MS: u64 = 100;

/// There is none until `run` starts it, or if it cannot be written.
static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Number of the file, in the high half, and up to which message it is saved, for `fatal`.
static SAVED: AtomicU64 = AtomicU64::new(0);

struct Log {
    number: u32,
    file: usize,
    size: usize,
    /// First line of the file, and the message that comes after it.
    header: String,
    start: usize,
    /// Up to which message it is saved.
    position: usize,
    /// Whether the messages from before the date was known have it too.
    is_dated: bool,
    /// The last day that the file names, as in `console::with_dates`.
    day: Option<u64>,
}

/// Task: saves the messages, including those from before it started. The card must be mounted,
/// and `clock` is its own.
pub fn run(clock: Option<u32>) {
    let recovered = recover();
    match &recovered {
        Ok(Some((number, errors))) => {
            warning!(
                "log",
                "the previous start ended with an error: see the end of number {number}"
            );
            if *errors > 1 {
                warning!(
                    "log",
                    "{errors} errors in a row, of {} at most",
                    fatal::MAX_ERRORS
                );
            }
        }
        Ok(None) => {}
        Err(error) => error!("log", "last error of the kernel: {error}"),
    }
    let result = LOG.with(|log| {
        *log = Some(Log::start()?);
        Ok(log.as_ref().map(|log| (log.file, log.number)))
    });
    match result {
        Ok(Some((file, number))) => detail!("log", "number {number}, in {}", path(file)),
        Ok(None) => {}
        Err::<_, fat::Error>(error) => return error!("log", "{error}"),
    }
    let errors = recovered.map(|last| last.map_or(0, |(_, errors)| errors));
    if let Ok(errors) = errors
        && errors >= fatal::MAX_ERRORS
        && restart::was_restarted()
        && !trial::is_on_trial()
    {
        // The watchdog does not count them.
        fatal::show_limit(errors);
        if let Err(error) = save() {
            error!("log", "{error}");
        }
        crate::stop();
    }
    // If the last error could not be read, it is left for the next start.
    if let Ok(errors) = errors
        && let Err(error) = fatal::prepare(clock, errors)
    {
        error!(
            "log",
            "{error}; the errors that stop the kernel will not be saved"
        );
    }
    let mut next = 0;
    // The last ones are saved by whoever restarts the board.
    while !restart::is_coming() {
        if timer::uptime_ms() >= next {
            clock::update_offset();
            if let Err(error) = save() {
                // It is not tried again: this message would also have to be saved.
                LOG.with(|log| *log = None);
                return error!("log", "{error}; not saving any more messages");
            }
            if let Err(error) = fatal::note_stable() {
                warning!("log", "{error}");
            }
            next = timer::uptime_ms() + SAVE_MS;
        }
        sched::sleep_ms(CHECK_MS);
    }
}

/// Saves the messages that are not saved yet.
pub fn save() -> Result<(), fat::Error> {
    LOG.with(|log| log.as_mut().map_or(Ok(()), Log::save))
}

/// Number of the current file, or 0 if there is none, and up to which message it is saved.
pub fn saved() -> (u32, usize) {
    let saved = SAVED.load(Relaxed);
    ((saved >> 32) as u32, saved as u32 as usize)
}

/// Adds to the log the error that ended the previous start, if there was one. Returns the
/// number of the file where it is, and how many errors there have been in a row.
fn recover() -> Result<Option<(u32, u32)>, fat::Error> {
    let Some(record) = fatal::last()? else {
        return Ok(None);
    };
    let Record {
        log,
        lost,
        errors,
        text,
    } = record;
    let mut content = Vec::new();
    if lost > 0 {
        content.extend(format!("({lost} bytes lost)\n").bytes());
    }
    content.extend(text);

    match files()?.last() {
        Some(&(number, file, size))
            if log.is_none_or(|log| log == number) && size + content.len() <= MAX_SIZE =>
        {
            // It may be of the same day as the last message there.
            let saved = fat::read(&path(file))?;
            let day = console::days(&saved).last();
            let content = match console::days(&content).next() {
                Some(first) if day == Some(first) => {
                    content.strip_prefix(first).unwrap_or(&content)
                }
                _ => &content,
            };
            fat::append(&path(file), content, None)?;
            Ok(Some((number, errors)))
        }
        // It had not started, or it was full.
        _ => {
            let mut own = Log::start()?;
            own.append(&content)?;
            Ok(Some((own.number, errors)))
        }
    }
}

/// Number and size of each file, from oldest to newest.
pub fn list() -> Result<Vec<(u32, usize)>, fat::Error> {
    let files = files()?;
    Ok(files
        .iter()
        .map(|&(number, _, size)| (number, size))
        .collect())
}

/// What is known about a file.
pub struct Info {
    pub number: u32,
    pub size: usize,
    /// Of its first message, such as `2026-12-31 23:43`, if it is known.
    pub date: String,
    pub errors: usize,
    pub warnings: usize,
}

/// The same files as `list`, after reading them.
pub fn describe() -> Result<Vec<Info>, fat::Error> {
    let describe = |&(number, file, size): &(u32, usize, usize)| {
        let content = fat::read(&path(file))?;
        let text = String::from_utf8_lossy(&content);
        let (errors, warnings) = console::count_problems(&text);
        // After the first line, which has the number, there is the day.
        let mut lines = text.lines().skip(1);
        let (day, first) = (lines.next(), lines.next());
        let date = day
            .filter(|day| day.len() == 10)
            .zip(first.and_then(|line| line.get(..5)));
        Ok(Info {
            number,
            size,
            date: date.map_or(String::new(), |(day, time)| format!("{day} {time}")),
            errors,
            warnings,
        })
    };
    files()?.iter().map(describe).collect()
}

/// Content of the file with a number, if it still exists.
pub fn read(number: u32) -> Result<Option<String>, fat::Error> {
    let files = files()?;
    let Some((_, file, _)) = files.iter().find(|file| file.0 == number) else {
        return Ok(None);
    };
    let content = fat::read(&path(*file))?;
    Ok(Some(String::from_utf8_lossy(&content).into_owned()))
}

fn path(file: usize) -> String {
    format!("{DIRECTORY}/log-{file:02}.txt")
}

/// Number of each file that exists, which one it is and its size, from oldest to newest.
fn files() -> Result<Vec<(u32, usize, usize)>, fat::Error> {
    let mut files = Vec::new();
    for file in 0..FILES {
        let opened = match fat::open(&path(file)) {
            Err(fat::Error::NotFound) => continue,
            opened => opened?,
        };
        let start = opened.read(0, 32)?;
        // Without a number, it is as if it did not exist.
        if let Some(number) = parse_number(&start) {
            files.push((number, file, opened.size));
        }
    }
    files.sort_unstable();
    Ok(files)
}

fn parse_number(start: &[u8]) -> Option<u32> {
    let rest = start.strip_prefix(HEADER.as_bytes())?;
    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    str::from_utf8(&rest[..digits]).ok()?.parse().ok()
}

impl Log {
    fn start() -> Result<Self, fat::Error> {
        fat::create_directory(DIRECTORY)?;
        let (number, file) = match files()?.last() {
            Some(&(number, file, _)) => (number.wrapping_add(1), (file + 1) % FILES),
            None => (1, 0),
        };
        let mut log = Self {
            number,
            file,
            size: 0,
            header: String::new(),
            start: 0,
            position: 0,
            is_dated: false,
            day: None,
        };
        log.create("")?;
        Ok(log)
    }

    /// Starts the file, writing over the one that was in its place.
    fn create(&mut self, note: &str) -> Result<(), fat::Error> {
        self.header = format!("{HEADER}{}{note}\n", self.number);
        fat::write(&path(self.file), self.header.as_bytes(), None)?;
        self.size = self.header.len();
        self.start = self.position;
        self.day = None;
        self.note_saved();
        Ok(())
    }

    /// Writes the file again when the date is known, to add it to what was already saved. If the
    /// power is cut, either the old one or the new one is left.
    fn add_dates(&mut self) -> Result<(), fat::Error> {
        self.is_dated = true;
        let mut saved = vec![0; self.position - self.start];
        let (lost, count) = console::history(self.start, &mut saved);
        let mut day = None;
        let text = console::with_dates(&saved, clock::local_start(), &mut day);
        let text = [self.header.as_bytes(), &text].concat();
        // It has taken so long that part of it is no longer there, or it would not fit.
        if lost > 0 || count < saved.len() || text.len() > MAX_SIZE {
            return Ok(());
        }
        fat::write(&path(self.file), &text, None)?;
        (self.size, self.day) = (text.len(), day);
        Ok(())
    }

    fn note_saved(&self) {
        let saved = (self.number as u64) << 32 | self.position as u32 as u64;
        SAVED.store(saved, Relaxed);
    }

    fn save(&mut self) -> Result<(), fat::Error> {
        if !self.is_dated && clock::local_start().is_some() {
            self.add_dates()?;
        }
        let mut piece = vec![0; PIECE];
        // What arrives while it is being saved is left for the next time.
        let end = console::written();
        while self.position < end {
            let (lost, count) = console::history(self.position, &mut piece);
            if lost > 0 {
                self.append(format!("({lost} bytes lost)\n").as_bytes())?;
            }
            // Whole lines, if possible.
            let line_end = piece[..count].iter().rposition(|&byte| byte == b'\n');
            let count = line_end.map_or(count, |end| end + 1);
            self.append(&piece[..count])?;
            self.position += lost + count;
            self.note_saved();
        }
        Ok(())
    }

    /// Adds some messages, as they are in the console.
    fn append(&mut self, messages: &[u8]) -> Result<(), fat::Error> {
        let mut day = self.day;
        let mut text = console::with_dates(messages, clock::local_start(), &mut day);
        if self.size + text.len() > MAX_SIZE {
            let note = format!(", continues {}", self.number);
            self.number = self.number.wrapping_add(1);
            self.file = (self.file + 1) % FILES;
            self.create(&note)?;
            // Each file has its dates.
            day = None;
            text = console::with_dates(messages, clock::local_start(), &mut day);
        }
        fat::append(&path(self.file), &text, None)?;
        self.size += text.len();
        self.day = day;
        Ok(())
    }
}
