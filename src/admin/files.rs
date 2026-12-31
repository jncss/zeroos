//! The files of the microSD card, for whoever manages the board.
//!
//! Everything can be read. What the board needs to start cannot be changed from here: a mistake
//! would leave it unable to start, and it could only be solved by taking out the card. The kernel
//! also writes in `system` without using the file system (see `fatal`).

use super::{
    Arrival,
    json::{self, Object},
};
use crate::{
    clock,
    fat::{self, Error},
    lock::Mutex,
    println, timer,
    update::PIECE_SIZE,
};
use alloc::{format, string::String, vec::Vec};

const SYSTEM: &str = "system";
/// In the root of the card. `settings.txt` has its own way to be changed, which checks it.
const NEEDED: [&str; 8] = [
    "bootcode.bin",
    "start.elf",
    "fixup.dat",
    "config.txt",
    "tryboot.txt",
    "settings.txt",
    "programs",
    "data",
];
/// Directories inside others that are removed at once.
const MAX_DEPTH: usize = 16;

/// Large files that are arriving in pieces, to note in the log how long they take.
static UPLOADS: Mutex<Vec<Upload>> = Mutex::new(Vec::new());
/// Those that are left halfway are forgotten when others come.
const MAX_UPLOADS: usize = 8;

struct Upload {
    path: String,
    /// When the first piece began to arrive.
    started_ms: u64,
    /// Total of the pieces.
    arrival: Arrival,
    /// Time spent on the card.
    writing_ms: u64,
    size: usize,
}

impl Upload {
    fn add(&mut self, arrival: Arrival, writing_ms: u64, size: usize) {
        self.arrival.receiving_ms += arrival.receiving_ms;
        self.arrival.checking_ms += arrival.checking_ms;
        self.arrival.reads += arrival.reads;
        self.arrival.discarded += arrival.discarded;
        self.writing_ms += writing_ms;
        self.size += size;
    }

    fn show(&self) {
        let seconds = |ms: u64| format!("{}.{} s", ms / 1000, ms / 100 % 10);
        let all = (timer::uptime_ms() - self.started_ms).max(1);
        let Arrival {
            receiving_ms,
            checking_ms,
            reads,
            discarded,
        } = self.arrival;
        // The browser prepares the next piece, connects and begins to send it.
        let between = all.saturating_sub(receiving_ms + checking_ms + self.writing_ms);
        println!(
            "admin: {} bytes in {}, {} KiB/s: receiving {}, checking {}, card {}, between pieces {}",
            self.size,
            seconds(all),
            self.size as u64 * 1000 / 1024 / all,
            seconds(receiving_ms),
            seconds(checking_ms),
            seconds(self.writing_ms),
            seconds(between),
        );
        println!("admin: {reads} reads, {discarded} segments discarded after a lost one");
    }
}

fn is_protected(path: &str) -> bool {
    let mut names = fat::names(path);
    match (names.next(), names.next()) {
        (None, _) => true,
        (Some(name), _) if name == SYSTEM => true,
        (Some(name), None) => NEEDED.contains(&name.as_str()),
        _ => false,
    }
}

fn check(path: &str) -> Result<(), String> {
    match is_protected(path) {
        true => Err(format!("{path}: protected, as the board needs it")),
        false => Ok(()),
    }
}

/// Does something with a file, and notes in the log how it went.
fn change<R>(path: &str, what: &str, f: impl FnOnce() -> Result<R, Error>) -> Result<R, String> {
    check(path)?;
    let result = f().map_err(|error| format!("{path}: {error}"));
    match &result {
        Ok(_) => println!("admin: {path} {what}"),
        Err(error) => println!("admin: {error}"),
    }
    result
}

pub fn list(path: &str) -> Result<String, String> {
    let entries = fat::list(path).map_err(|error| format!("{path}: {error}"))?;
    Ok(json::list(entries.iter().map(|entry| {
        let full = format!("{path}/{}", entry.name);
        Object::new()
            .text("name", &entry.name)
            .number("directory", entry.is_directory)
            .number("size", entry.size)
            .text(
                "date",
                &entry.date.map(|date| format!("{date}")).unwrap_or_default(),
            )
            .number("protected", is_protected(&full))
            .end()
    })))
}

/// Reads up to `size` bytes, from a position on.
pub fn read(path: &str, position: usize, size: usize) -> Result<Vec<u8>, String> {
    let content = fat::open(path).and_then(|file| file.read(position, size));
    content.map_err(|error| format!("{path}: {error}"))
}

pub fn write(path: &str, content: &[u8], arrival: Arrival) -> Result<(), String> {
    let started_ms = timer::uptime_ms();
    change(path, "written", || {
        fat::write(path, content, clock::local_time()).map(|_| ())
    })?;
    // A whole piece: more may come.
    let upload = (content.len() == PIECE_SIZE).then(|| Upload {
        path: path.into(),
        started_ms: started_ms.saturating_sub(arrival.receiving_ms + arrival.checking_ms),
        arrival,
        writing_ms: timer::uptime_ms() - started_ms,
        size: content.len(),
    });
    UPLOADS.with(|uploads| {
        uploads.retain(|other| other.path != path);
        if uploads.len() == MAX_UPLOADS {
            uploads.remove(0);
        }
        uploads.extend(upload);
    });
    Ok(())
}

/// Adds the next piece of a file, which must have `size` bytes by now: this way, repeating a
/// request does no harm.
pub fn append(path: &str, size: usize, content: &[u8], arrival: Arrival) -> Result<(), String> {
    check(path)?;
    let failed = |error| format!("{path}: {error}");
    let started_ms = timer::uptime_ms();
    if fat::open(path).map_err(failed)?.size != size {
        return Err(format!("{path}: somebody else is changing it"));
    }
    fat::append(path, content, clock::local_time()).map_err(failed)?;
    UPLOADS.with(|uploads| {
        if let Some(upload) = uploads.iter_mut().find(|upload| upload.path == path) {
            upload.add(arrival, timer::uptime_ms() - started_ms, content.len());
        }
    });
    Ok(())
}

pub fn rename(from: &str, to: &str, can_replace: bool) -> Result<(), String> {
    check(to)?;
    let upload = UPLOADS.with(|uploads| {
        let position = uploads.iter().position(|upload| upload.path == from)?;
        Some(uploads.remove(position))
    });
    change(from, &format!("is now {to}"), || {
        fat::rename(from, to, can_replace)
    })?;
    if let Some(upload) = upload {
        upload.show();
    }
    Ok(())
}

pub fn create_directory(path: &str) -> Result<(), String> {
    let is_new = change(path, "created", || fat::create_directory(path))?;
    let exists = || format!("{path}: {}", Error::Exists);
    is_new.then_some(()).ok_or_else(exists)
}

/// Removes a file, or a directory with everything it has.
pub fn remove(path: &str) -> Result<(), String> {
    change(path, "removed", || match fat::list(path) {
        Err(Error::NotADirectory) => fat::remove(path),
        Err(error) => Err(error),
        Ok(entries) => remove_directory(path, &entries, MAX_DEPTH),
    })
}

fn remove_directory(path: &str, entries: &[fat::Entry], depth: usize) -> Result<(), Error> {
    if depth == 0 {
        return Err(Error::NotEmpty);
    }
    for entry in entries {
        let path = format!("{path}/{}", entry.name);
        match entry.is_directory {
            true => remove_directory(&path, &fat::list(&path)?, depth - 1)?,
            false => fat::remove(&path)?,
        }
    }
    fat::remove_directory(path)
}
