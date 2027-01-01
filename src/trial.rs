//! Trying out another kernel, or other settings, without the risk of losing the board.
//!
//! The card has two kernels: the usual one, in `config.txt`, and the one on trial, in
//! `tryboot.txt`. The firmware can be asked to use `tryboot.txt`, but only for the next
//! start: after that one, whatever happens, it uses `config.txt` again.
//!
//! The kernel on trial has a limited time. If it stops, the watchdog restarts the board. If
//! it is confirmed, both files are swapped: it becomes the usual one, and the next one will
//! be written over the old one.
//!
//! The settings on trial wait in a file of their own. The kernel empties it before using them:
//! after that start, whatever happens, it uses `settings.txt` again. They are written there
//! when they are confirmed.

use crate::{
    fat, fatal, lock::Mutex, log, mailbox, restart, sched, settings, timer, update::KERNEL_SIZE,
};
use alloc::{format, string::String, vec::Vec};
use core::{
    fmt,
    sync::atomic::{
        AtomicU32, AtomicU64,
        Ordering::{AcqRel, Acquire, Release},
    },
};

const CONFIG: &str = "config.txt";
const TRIAL_CONFIG: &str = "tryboot.txt";
/// The two kernels. Their names have the same length, so that one can be replaced with the
/// other in the configuration files.
const KERNELS: [&str; 2] = ["system/kernel-a.img", "system/kernel-b.img"];
/// Text of `system/trial.txt`. The firmware gives it to the kernel on trial, which is how
/// it knows that it is.
pub const MARK: &str = "zeroos.trial";

const NEW_SETTINGS: &str = "system/settings-new.txt";

const TRIAL_MS: u64 = 180_000;
/// Time to read the messages before they disappear from the screen.
const READING_MS: u64 = 5_000;
/// Time to leave the Wi-Fi network.
const LEAVING_MS: u64 = 500;

// Values of `STATE`.
/// This is the usual kernel, and there is nothing going on.
const USUAL: u32 = 0;
/// This is the usual kernel, but the board is about to restart, perhaps with another one that
/// is being written.
const INSTALLING: u32 = 1;
const ON_TRIAL: u32 = 2;
const CONFIRMING: u32 = 3;
/// The trial has ended without being confirmed.
const EXPIRED: u32 = 4;
static STATE: AtomicU32 = AtomicU32::new(USUAL);

/// When the trial ends, in milliseconds since the board started.
static END: AtomicU64 = AtomicU64::new(0);

/// Settings that this start is trying out.
static TRIED_SETTINGS: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Why the last kernel could not be installed.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

#[derive(Debug)]
pub enum Error {
    Card(&'static str, fat::Error),
    NoKernel(&'static str),
    Kernel(String, fat::Error),
    Firmware,
    UnknownKernel(String),
    TooLarge(usize),
    NotOnTrial,
    NoMemory,
    Busy,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Card(file, error) => write!(f, "{file}: {error}"),
            Error::NoKernel(file) => write!(f, "{file}: the \"kernel\" line is missing"),
            Error::Kernel(path, error) => write!(f, "{path}: {error}"),
            Error::Firmware => f.write_str("the firmware does not accept the request"),
            Error::UnknownKernel(path) => write!(f, "{path}: not one of the two kernels"),
            Error::TooLarge(size) => write!(
                f,
                "the kernel does not fit in {} KiB",
                crate::kibibytes(*size)
            ),
            Error::NotOnTrial => f.write_str("there is nothing on trial"),
            Error::NoMemory => f.write_str("not enough memory"),
            Error::Busy => f.write_str("not now: another update is not over yet"),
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

/// Changes the kernel in a configuration file. It is a single block of the card: either it
/// is written or it is not.
fn set_kernel(file: &'static str, path: &str) -> Result<(), Error> {
    let card_error = |error| Error::Card(file, error);
    let mut config = fat::read(file).map_err(card_error)?;
    let old = find_kernel(&config).ok_or(Error::NoKernel(file))?;
    if old.len() != path.len() {
        return Err(Error::UnknownKernel(old.into()));
    }
    let start = old.as_ptr() as usize - config.as_ptr() as usize;
    config[start..start + path.len()].copy_from_slice(path.as_bytes());
    fat::replace(file, &config).map_err(card_error)
}

/// The kernel that is not the usual one.
fn spare_kernel() -> Result<&'static str, Error> {
    other_kernel(&kernel_path(false)?)
}

fn other_kernel(path: &str) -> Result<&'static str, Error> {
    match KERNELS.iter().position(|&kernel| kernel == path) {
        Some(position) => Ok(KERNELS[1 - position]),
        None => Err(Error::UnknownKernel(path.into())),
    }
}

/// Writes a kernel and restarts the board with it, in another task. Returns `false` if it is
/// already the usual one. A kernel on trial cannot do it: it would overwrite itself.
pub fn install(image: Vec<u8>) -> Result<bool, Error> {
    if !is_idle() {
        return Err(Error::Busy);
    }
    if is_usual(&image) {
        return Ok(false);
    }
    start_task(move || {
        LAST_ERROR.with(|error| *error = None);
        let error = match write(&image) {
            Ok(()) => start(),
            Err(error) => error,
        };
        error!("update", "{error}");
        LAST_ERROR.with(|last| *last = Some(format!("{error}")));
    })?;
    Ok(true)
}

/// Restarts the board to try out other settings, in another task.
pub fn install_settings(file: &[u8]) -> Result<(), Error> {
    if !is_idle() {
        return Err(Error::Busy);
    }
    let write = |content| {
        let result = fat::write(NEW_SETTINGS, content, None);
        result.map_err(|error| Error::Card(NEW_SETTINGS, error))
    };
    write(file)?;
    note!("update", "new settings");
    restart().inspect_err(|_| {
        // Otherwise, they would be tried out when nobody expects it.
        let _ = write(&[]);
    })
}

/// If there are settings to try out, `settings` will return them. The card must be mounted.
pub fn take_settings() {
    // One thing at a time: if the kernel is on trial too, they are left for the next start.
    if !is_idle() {
        return;
    }
    let file = match fat::read(NEW_SETTINGS) {
        Ok(file) if !file.is_empty() => file,
        _ => return,
    };
    if let Err(error) = fat::write(NEW_SETTINGS, &[], None) {
        return warning!("trial", "{NEW_SETTINGS}: {error}; not using it");
    }
    TRIED_SETTINGS.with(|tried| *tried = Some(file));
    begin();
    restart::start_watchdog();
    assert!(sched::spawn("trial", watch));
}

/// Content of the settings file, or of the one on trial.
pub fn settings() -> Result<Vec<u8>, fat::Error> {
    match TRIED_SETTINGS.with(|tried| tried.clone()) {
        Some(file) => Ok(file),
        None => fat::read(settings::FILE),
    }
}

/// Restarts the board, in another task.
pub fn restart() -> Result<(), Error> {
    start_task(|| {
        note!("update", "restarting");
        restart_board()
    })
}

/// Turns off the board, in another task.
pub fn power_off() -> Result<(), Error> {
    start_task(|| {
        note!(
            "update",
            "turning off; to start again, unplug the board and plug it in"
        );
        prepare_to_leave();
        restart::power_off()
    })
}

/// Changes the settings file without trying it out. What it changes must have no risk.
pub fn write_settings(file: &[u8], time: Option<u64>) -> Result<(), Error> {
    if !is_idle() {
        return Err(Error::Busy);
    }
    let result = fat::write(settings::FILE, file, time);
    result
        .map(|_| ())
        .map_err(|error| Error::Card(settings::FILE, error))
}

/// Restarts the board, leaving time to read the screen and to say goodbye to the network.
fn restart_board() -> ! {
    prepare_to_leave();
    restart::restart()
}

fn prepare_to_leave() {
    sched::sleep_ms(READING_MS);
    restart::announce();
    sched::sleep_ms(LEAVING_MS);
    if let Err(error) = log::save() {
        warning!("log", "{error}");
    }
    fatal::close();
}

/// Starts a task that ends up restarting the board, unless there is an error.
fn start_task(task: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    if !change_state(USUAL, INSTALLING) {
        return Err(Error::Busy);
    }
    let is_started = sched::spawn("update", move || {
        task();
        STATE.store(USUAL, Release);
    });
    if !is_started {
        STATE.store(USUAL, Release);
        return Err(Error::NoMemory);
    }
    Ok(())
}

/// Tells whether this is the usual kernel and there is nothing going on.
pub fn is_idle() -> bool {
    STATE.load(Acquire) == USUAL
}

/// Tells whether a kernel is the same as the usual one, whose file is filled up with zeros.
fn is_usual(image: &[u8]) -> bool {
    let file = kernel_path(false)
        .and_then(|path| fat::read(&path).map_err(|error| Error::Kernel(path, error)));
    file.is_ok_and(|file| {
        let rest = file.strip_prefix(image);
        rest.is_some_and(|rest| rest.iter().all(|&byte| byte == 0))
    })
}

/// Writes a kernel in the place of the one that is not used, ready for `start`. The usual one
/// is not touched.
fn write(image: &[u8]) -> Result<(), Error> {
    let start = timer::uptime_ms();
    let path = spare_kernel()?;
    detail!(
        "update",
        "writing {} KiB in {path}",
        crate::kibibytes(image.len())
    );
    let card_error = |error| Error::Kernel(path.into(), error);
    let old_size = fat::open(path).map_err(card_error)?.size;
    let size = old_size.max(KERNEL_SIZE);
    if image.len() > size {
        return Err(Error::TooLarge(size));
    }
    let mut content = Vec::new();
    content
        .try_reserve_exact(size)
        .map_err(|_| Error::NoMemory)?;
    content.extend_from_slice(image);
    content.resize(size, 0);
    if old_size < size {
        // The card was made when kernels had less room.
        match fat::write(path, &content, None) {
            Ok(_) => note!(
                "update",
                "{path} has {} KiB now, instead of {}",
                crate::kibibytes(size),
                crate::kibibytes(old_size)
            ),
            // It can wait for another time.
            Err(fat::Error::Full) if image.len() <= old_size => content.truncate(old_size),
            Err(error) => return Err(card_error(error)),
        }
    }
    // It also checks what is written.
    fat::replace(path, &content).map_err(card_error)?;
    set_kernel(TRIAL_CONFIG, path)?;
    let elapsed = timer::uptime_ms() - start;
    detail!("update", "written and checked in {elapsed} ms");
    Ok(())
}

/// Makes the kernel or the settings on trial the usual ones. `time` is the date for the file of
/// the settings, as in `fat::write`.
pub fn confirm(time: Option<u64>) -> Result<(), Error> {
    if !change_state(ON_TRIAL, CONFIRMING) {
        return Err(Error::NotOnTrial);
    }
    let result = match TRIED_SETTINGS.with(|tried| tried.clone()) {
        Some(file) => fat::write(settings::FILE, &file, time)
            .map(|_| ())
            .map_err(|error| Error::Card(settings::FILE, error)),
        None => confirm_kernel(),
    };
    let state = if result.is_ok() { USUAL } else { ON_TRIAL };
    STATE.store(state, Release);
    result
}

fn confirm_kernel() -> Result<(), Error> {
    kernel_path(true).and_then(|path| {
        let old = other_kernel(&path)?;
        set_kernel(CONFIG, &path)?;
        // From here on it is the usual one. If this fails, `install` will do it.
        if let Err(error) = set_kernel(TRIAL_CONFIG, old) {
            warning!("trial", "{error}");
        }
        Ok(())
    })
}

/// Restarts the board with the kernel on trial. It only returns if that is not possible.
fn start() -> Error {
    // Without these files, the board would not start until it was unplugged.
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
    note!("trial", "restarting with {path}");
    restart_board()
}

/// Lines that tell how the update is going.
pub fn status() -> String {
    let state = match STATE.load(Acquire) {
        USUAL => "usual",
        INSTALLING => "installing",
        _ => "trial",
    };
    let error = last_error().map(|error| format!("error={error}\n"));
    format!("state={state}\n{}", error.unwrap_or_default())
}

/// What is being tried out, or was before confirming it.
pub fn subject() -> &'static str {
    match TRIED_SETTINGS.with(|tried| tried.is_some()) {
        true => "settings",
        false => "kernel",
    }
}

/// Tells whether this kernel, or the settings it is using, have not been confirmed yet.
pub fn is_on_trial() -> bool {
    !matches!(STATE.load(Acquire), USUAL | INSTALLING)
}

/// Why the last kernel could not be installed.
pub fn last_error() -> Option<String> {
    LAST_ERROR.with(|error| error.clone())
}

/// Seconds left to confirm what is on trial.
pub fn seconds_left() -> u64 {
    END.load(Acquire).saturating_sub(timer::uptime_ms()) / 1000
}

/// Whether the board is about to restart or to be turned off.
pub fn is_installing() -> bool {
    STATE.load(Acquire) == INSTALLING
}

/// Notes that there is something on trial. `watch` must run from then on.
pub fn begin() {
    END.store(timer::uptime_ms() + TRIAL_MS, Release);
    STATE.store(ON_TRIAL, Release);
}

fn change_state(from: u32, to: u32) -> bool {
    STATE.compare_exchange(from, to, AcqRel, Acquire).is_ok()
}

/// Task for while something is on trial: when the time is over, goes back to the usual kernel and settings, unless they have been confirmed.
pub fn watch() {
    let subject = subject();
    note!(
        "trial",
        "new {subject}; unless confirmed, in {} s the board goes back to the usual {subject}",
        TRIAL_MS / 1000
    );
    loop {
        if !is_on_trial() {
            // From now on, only if the restarts can be counted.
            if !fatal::is_ready() {
                restart::stop_watchdog();
            }
            return note!("trial", "new {subject} confirmed");
        }
        // It does not leave it halfway through confirming.
        if timer::uptime_ms() >= END.load(Acquire) && change_state(ON_TRIAL, EXPIRED) {
            break;
        }
        sched::sleep_ms(1000);
    }
    warning!("trial", "time is over; restarting with the usual {subject}");
    restart_board()
}
