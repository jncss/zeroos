//! Trying out another kernel without the risk of the board not starting again.
//!
//! The card has two kernels: the usual one, in `config.txt`, and the one on trial, in
//! `tryboot.txt`. The firmware can be asked to use `tryboot.txt`, but only for the next
//! start: after that one, whatever happens, it uses `config.txt` again.
//!
//! The kernel on trial has a limited time. If it stops, the watchdog restarts the board.

use crate::{fat, mailbox, println, restart, sched, timer};
use alloc::string::String;
use core::fmt;

const CONFIG: &str = "config.txt";
const TRIAL_CONFIG: &str = "tryboot.txt";
/// Text of `system/trial.txt`. The firmware gives it to the kernel on trial, which is how
/// it knows that it is.
const MARK: &str = "zeroos.trial";

const TRIAL_MS: u64 = 180_000;
/// Time to read the messages before they disappear from the screen.
const READING_MS: u64 = 5_000;

#[derive(Debug)]
pub enum Error {
    Card(&'static str, fat::Error),
    NoKernel(&'static str),
    Kernel(String, fat::Error),
    Firmware,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Card(file, error) => write!(f, "{file}: {error}"),
            Error::NoKernel(file) => write!(f, "{file}: the \"kernel\" line is missing"),
            Error::Kernel(path, error) => write!(f, "{path}: {error}"),
            Error::Firmware => f.write_str("the firmware does not accept the request"),
        }
    }
}

/// Tells whether this kernel is on trial, from the command line given by the firmware.
pub fn is_mark(command_line: &str) -> bool {
    command_line.split_whitespace().any(|word| word == MARK)
}

/// Path of the file of the usual kernel or of the one on trial.
pub fn kernel_path(is_trial: bool) -> Result<String, Error> {
    let file = if is_trial { TRIAL_CONFIG } else { CONFIG };
    let config = fat::read(file).map_err(|error| Error::Card(file, error))?;
    match find_kernel(&config) {
        Some(path) => Ok(path.into()),
        None => Err(Error::NoKernel(file)),
    }
}

/// Value of `kernel` in a configuration file of the firmware. If it is repeated, the last
/// one counts.
fn find_kernel(config: &[u8]) -> Option<&str> {
    let lines = str::from_utf8(config).ok()?.lines();
    let mut values = lines.filter_map(|line| line.trim().strip_prefix("kernel="));
    values.next_back().filter(|path| !path.is_empty())
}

/// Restarts the board with the kernel on trial. It only returns if that is not possible.
pub fn start() -> Error {
    // Without these files the board would not start until it was unplugged.
    let path = match kernel_path(true) {
        Ok(path) => path,
        Err(error) => return error,
    };
    if let Err(error) = fat::read(&path) {
        return Error::Kernel(path, error);
    }
    if !mailbox::request_trial() {
        return Error::Firmware;
    }
    println!("trial: restarting with {path}");
    sched::sleep_ms(READING_MS);
    restart::restart()
}

/// Task of the kernel on trial: attends to the watchdog and, when the time is over, goes
/// back to the usual kernel.
pub fn watch() {
    println!(
        "trial: this kernel is on trial; in {} s the board goes back to the usual one",
        TRIAL_MS / 1000
    );
    let end = timer::uptime_ms() + TRIAL_MS;
    while timer::uptime_ms() < end {
        restart::feed_watchdog();
        sched::sleep_ms(1000);
    }
    println!("trial: time is over; restarting with the usual kernel");
    sched::sleep_ms(READING_MS);
    restart::restart()
}
