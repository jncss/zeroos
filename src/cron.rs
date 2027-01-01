//! What the board does at certain times: the jobs of `crontab.txt`, on the microSD card, whose
//! lines are like those of Linux:
//!
//! ```text
//! # minute hour day month weekday  command
//! 0 8 * * 1-5  start lights on
//! ```
//!
//! They only run while the time is known, and those of when the board was off are not done later.

mod expression;

use crate::{abi, clock, fat, lock::Mutex, programs, sched, timer, trial, wake};
use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use core::{fmt, range::Range};
pub use expression::Expression;

pub const FILE: &str = "crontab.txt";
const MAX_SIZE: usize = 16 << 10;
const MAX_JOBS: usize = 100;

const MINUTE_MS: u64 = 60_000;
/// If the clock moves by more than this, it was wrong: the minutes in between never happened.
const MAX_LATE: u64 = 5;
/// A wrong job could restart the board again and again. This leaves time to change it.
const MIN_UPTIME_MS: u64 = 5 * MINUTE_MS;

static TABLE: Mutex<Table> = Mutex::new(Table {
    text: String::new(),
    jobs: Vec::new(),
});

struct Table {
    /// The whole file.
    text: String,
    jobs: Vec<Job>,
}

#[derive(Clone)]
pub struct Job {
    /// Number of its line in the file, from 1 on.
    pub number: usize,
    /// Its line, without the `#` of those that are switched off.
    pub line: String,
    pub is_on: bool,
    pub content: Result<(Expression, Command), String>,
    pub last: Option<Run>,
}

/// The last time that a job was done, since the board started.
#[derive(Clone)]
pub struct Run {
    /// In seconds since 1970.
    pub time: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub enum Command {
    Start(String, String),
    Stop(String),
    Restart(String, String),
    /// Turns on the computer with this name.
    Wake(String),
    Reboot,
}

impl Command {
    fn parse(text: &str) -> Result<Self, String> {
        let next = |text: &str| match text.split_once(char::is_whitespace) {
            Some((word, rest)) => (word.to_owned(), rest.trim().to_owned()),
            None => (text.to_owned(), String::new()),
        };
        let (action, rest) = next(text.trim());
        let (program, arguments) = next(&rest);
        let needs = |what: &str| Err(format!("{action}: {what}"));
        match action.as_str() {
            "start" | "stop" | "restart" if program.is_empty() => needs("which program?"),
            "wake" if rest.is_empty() => needs("which computer?"),
            "wake" => Ok(Self::Wake(rest)),
            _ if arguments.len() > abi::MAX_TEXT => {
                needs("what comes after the program is too long")
            }
            "start" => Ok(Self::Start(program, arguments)),
            "restart" => Ok(Self::Restart(program, arguments)),
            "stop" if !arguments.is_empty() => needs("there is something after the program"),
            "stop" => Ok(Self::Stop(program)),
            "reboot" if !rest.is_empty() => needs("there is something after it"),
            "reboot" => Ok(Self::Reboot),
            _ => needs("it must be start, stop, restart, wake or reboot"),
        }
    }

    /// Its three parts: action, program, and arguments or computer.
    pub fn parts(&self) -> (&'static str, &str, &str) {
        match self {
            Self::Start(program, arguments) => ("start", program, arguments),
            Self::Stop(program) => ("stop", program, ""),
            Self::Restart(program, arguments) => ("restart", program, arguments),
            Self::Wake(computer) => ("wake", "", computer),
            Self::Reboot => ("reboot", "", ""),
        }
    }

    fn run(&self) -> Result<(), String> {
        match self {
            Self::Start(program, arguments) => programs::start(program, arguments),
            Self::Stop(program) => programs::stop(program),
            Self::Restart(program, arguments) => programs::restart(program, arguments),
            Self::Wake(computer) => {
                wake::turn_on(wake::find(computer)?).map_err(|error| format!("{error}"))
            }
            Self::Reboot if timer::uptime_ms() < MIN_UPTIME_MS => {
                Err("not until the board has been on for 5 minutes".into())
            }
            Self::Reboot => trial::restart().map_err(|error| format!("{error}")),
        }
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (action, program, arguments) = self.parts();
        f.write_str(action)?;
        for word in [program, arguments] {
            if !word.is_empty() {
                write!(f, " {word}")?;
            }
        }
        Ok(())
    }
}

/// Task: does each job when it is due. The card must be mounted.
pub fn run() {
    load();
    /// How long a change of the clock can go unnoticed.
    const CHECK_MS: u64 = 1_000;
    let mut last = None;
    loop {
        let now_ms = clock::now_ms();
        let wait = now_ms.map_or(CHECK_MS, |now| MINUTE_MS - now % MINUTE_MS);
        sched::sleep_ms(wait.min(CHECK_MS));
        let Some(now) = clock::now_ms().map(|now| now / MINUTE_MS) else {
            continue;
        };
        // The minute in which the time is known, or in which the board starts, has already begun:
        // otherwise, a job that restarts the board would be done twice.
        let before = last.unwrap_or(now);
        if now.abs_diff(before) > MAX_LATE {
            last = Some(now);
            continue;
        }
        // If the clock goes back a little, it waits: nothing is done twice.
        last = Some(before.max(now));
        for (line, command) in due(before + 1, now) {
            // How it went is in the log.
            let _ = attend(&line, &command);
        }
    }
}

/// The jobs to do from one minute to another.
fn due(first: u64, last: u64) -> Vec<(String, Command)> {
    TABLE.with(|table| {
        let jobs = table.jobs.iter().filter(|job| job.is_on);
        let jobs = jobs.filter_map(|job| {
            let (expression, command) = job.content.as_ref().ok()?;
            let is_due = (first..=last).any(|minute| expression.is_due(minute, offset));
            is_due.then(|| (job.line.clone(), command.clone()))
        });
        jobs.collect()
    })
}

/// Does a job, and notes how it went.
fn attend(line: &str, command: &Command) -> Result<(), String> {
    let time = clock::at(timer::uptime_ms());
    let result = command.run();
    match &result {
        Ok(()) => note!("cron", "{command}"),
        Err(error) => error!("cron", "{command}: {error}"),
    }
    let error = result.as_ref().err().cloned();
    TABLE.with(|table| {
        for job in table.jobs.iter_mut().filter(|job| job.line == line) {
            job.last = Some(Run {
                time,
                error: error.clone(),
            });
        }
    });
    result
}

/// How many minutes the clocks around are ahead at a moment, also in minutes.
fn offset(minute: u64) -> i64 {
    let time = minute * 60;
    (clock::to_local(time) as i64 - time as i64) / 60
}

/// The next times, in seconds since 1970, if the time is known.
pub fn next(expression: &Expression, count: usize) -> Vec<u64> {
    let mut minute = clock::now_ms().map(|now| now / MINUTE_MS);
    let mut times = Vec::new();
    while times.len() < count {
        minute = minute.and_then(|minute| expression.next(minute, offset));
        match minute {
            Some(minute) => times.push(minute * 60),
            None => break,
        }
    }
    times
}

/// The file as it is, and its jobs.
pub fn table() -> (String, Vec<Job>) {
    TABLE.with(|table| (table.text.clone(), table.jobs.clone()))
}

/// Does one of the jobs now, whether it is switched on or not.
pub fn run_now(line: &[u8]) -> Result<(), String> {
    let line = str::from_utf8(line).map_err(|_| "it is not UTF-8 text")?;
    let (_, jobs) = table();
    let job = jobs.into_iter().find(|job| job.line == line);
    let (_, command) = job.ok_or("this job has changed")?.content?;
    attend(line, &command)
}

/// To be called when a program has another name: the jobs start and stop it with the new one. Returns
/// `false` if there are none.
pub fn rename_program(name: &str, new_name: &str) -> Result<bool, String> {
    let (text, jobs) = table();
    let is_own = |number| {
        let job = jobs.iter().find(|job| job.number == number);
        let content = job.and_then(|job| job.content.as_ref().ok());
        content.is_some_and(|(_, command)| programs::is_same(command.parts().1, name))
    };
    let mut new_text = String::new();
    for (number, line) in (1..).zip(text.split_inclusive('\n')) {
        let place = is_own(number).then(|| place_of_program(line)).flatten();
        match place {
            Some(place) => {
                new_text += &line[..place.start];
                new_text += new_name;
                new_text += &line[place.end..];
            }
            None => new_text += line,
        }
    }
    let has_changed = new_text != text;
    if has_changed {
        save(new_text.as_bytes())?;
    }
    Ok(has_changed)
}

/// Where the name of the program is in the line of a job.
fn place_of_program(line: &str) -> Option<Range<usize>> {
    let mut words = line.split_whitespace();
    words.find(|word| ["start", "stop", "restart"].contains(word))?;
    line.substr_range(words.next()?)
}

fn load() {
    let text = match fat::read(FILE) {
        Ok(file) => String::from_utf8_lossy(&file).into_owned(),
        Err(fat::Error::NotFound) => return,
        Err(error) => return error!("cron", "{FILE}: {error}"),
    };
    let jobs = parse(&text);
    for job in &jobs {
        if let Err(error) = &job.content {
            error!("cron", "{FILE}, line {}: {error}", job.number);
        }
    }
    let count = jobs
        .iter()
        .filter(|job| job.is_on && job.content.is_ok())
        .count();
    note!(
        "cron",
        "{count} {}",
        if count == 1 { "job" } else { "jobs" }
    );
    TABLE.with(|table| *table = Table { text, jobs });
}

/// Changes the file, if all its lines are right. It is used at once.
pub fn save(file: &[u8]) -> Result<(), String> {
    let text = str::from_utf8(file).map_err(|_| "it is not UTF-8 text")?;
    if text.len() > MAX_SIZE {
        return Err(format!("it is larger than {} KiB", MAX_SIZE >> 10));
    }
    let mut jobs = parse(text);
    if jobs.len() > MAX_JOBS {
        return Err(format!("there are more than {MAX_JOBS} jobs"));
    }
    for job in &jobs {
        if let Err(error) = &job.content {
            return Err(format!("line {}: {error}", job.number));
        }
    }
    fat::write(FILE, file, clock::local_time()).map_err(|error| format!("{FILE}: {error}"))?;
    note!("cron", "{FILE} saved");
    TABLE.with(|table| {
        for job in &mut jobs {
            let old = table.jobs.iter().find(|old| old.line == job.line);
            job.last = old.and_then(|old| old.last.clone());
        }
        *table = Table {
            text: text.into(),
            jobs,
        };
    });
    Ok(())
}

/// The jobs of a file. The comments that would be a job without the `#` are switched off.
fn parse(text: &str) -> Vec<Job> {
    let lines = text.trim_start_matches('\u{feff}').lines();
    let jobs = (1..).zip(lines).filter_map(|(number, line)| {
        let line = line.trim();
        let comment = line.strip_prefix('#').map(str::trim_start);
        let content = parse_line(comment.unwrap_or(line));
        if line.is_empty() || comment.is_some() && content.is_err() {
            return None;
        }
        Some(Job {
            number,
            line: comment.unwrap_or(line).into(),
            is_on: comment.is_none(),
            content,
            last: None,
        })
    });
    jobs.collect()
}

fn parse_line(line: &str) -> Result<(Expression, Command), String> {
    let missing = "there must be when (minute, hour, day, month and weekday) and what to do";
    let (expression, command) = expression::split(line).ok_or(missing)?;
    Ok((Expression::parse(expression)?, Command::parse(command)?))
}

/// The expression of a line, as it is written.
pub fn expression_of(line: &str) -> &str {
    expression::split(line).map_or("", |(expression, _)| expression)
}
