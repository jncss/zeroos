//! The files of the microSD card, for whoever manages the board.
//!
//! Everything can be read. What the board needs to start cannot be changed from here: a mistake
//! would leave it unable to start, and it could only be solved by taking out the card. The kernel
//! also writes in `system` without using the file system (see `fatal`).

use super::json::{self, Object};
use crate::{
    clock,
    fat::{self, Error},
    println,
};
use alloc::{format, string::String, vec::Vec};

const SYSTEM: &str = "system";
/// In the root of the card. `settings.txt` and `crontab.txt` have their own way to be changed, which
/// checks them.
const NEEDED: [&str; 9] = [
    "bootcode.bin",
    "start.elf",
    "fixup.dat",
    "config.txt",
    "tryboot.txt",
    "settings.txt",
    "crontab.txt",
    "programs",
    "data",
];
/// Directories inside others that are removed at once.
const MAX_DEPTH: usize = 16;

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

pub fn write(path: &str, content: &[u8]) -> Result<(), String> {
    change(path, "written", || {
        fat::write(path, content, clock::local_time()).map(|_| ())
    })
}

/// Adds the next piece of a file, which must have `size` bytes by now: this way, repeating a
/// request does no harm.
pub fn append(path: &str, size: usize, content: &[u8]) -> Result<(), String> {
    check(path)?;
    let failed = |error| format!("{path}: {error}");
    if fat::open(path).map_err(failed)?.size != size {
        return Err(format!("{path}: somebody else is changing it"));
    }
    fat::append(path, content, clock::local_time()).map_err(failed)
}

pub fn rename(from: &str, to: &str, can_replace: bool) -> Result<(), String> {
    check(to)?;
    change(from, &format!("is now {to}"), || {
        fat::rename(from, to, can_replace)
    })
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
