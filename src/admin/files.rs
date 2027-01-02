//! The files of the microSD card, for whoever manages the board.
//!
//! Everything can be read. What the board needs to start cannot be changed from here: a mistake
//! would leave it unable to start, and it could only be solved by taking out the card. The kernel
//! also writes in `system` without using the file system (see `fatal`).
//!
//! Nothing can be put in `programs` as a file: programs come in and go out in other ways, which
//! check them and keep the settings up to date (see `programs`). What is inside a program in Lua with
//! its own directory can be changed like anywhere else, but what runs, `MAIN`, has to stay there.

use super::json::{self, Object};
use crate::{
    clock, data,
    fat::{self, Error},
    origins::Origins,
    programs::{self, Kind},
};
use alloc::{format, string::String, vec::Vec};

const SYSTEM: &str = "system";
/// In the root of the card. `settings.txt` and `crontab.txt` have their own way to be changed, which
/// checks them.
const NEEDED: [&str; 7] = [
    "bootcode.bin",
    "start.elf",
    "fixup.dat",
    "config.txt",
    "tryboot.txt",
    "settings.txt",
    "crontab.txt",
];
const NEEDED_DIRECTORIES: [&str; 4] = [programs::DIRECTORY, "data", data::TEMPORARY, data::SHARED];
/// How much of a file is copied at once.
const COPY_SIZE: usize = 1 << 20;

fn is_protected(path: &str) -> bool {
    let mut names = fat::names(path);
    match (names.next(), names.next()) {
        (None, _) => true,
        (Some(name), _) if name == SYSTEM => true,
        // What is not a program should not be there, and can be taken out. Neither are those files
        // that some computers leave, which start with a dot.
        (Some(name), Some(_)) if name == programs::DIRECTORY => {
            programs::owner_of(path).is_some() && (names.next().is_none() || is_main(path))
        }
        (Some(name), None) => {
            NEEDED.contains(&name.as_str()) || NEEDED_DIRECTORIES.contains(&name.as_str())
        }
        _ => false,
    }
}

/// Whether it is what runs of a program with its own directory.
fn is_main(path: &str) -> bool {
    fat::names(path).count() == 3 && programs::name_of(path).is_some()
}

/// Whether it is inside one of those directories.
fn is_inside_project(path: &str) -> bool {
    fat::names(path).count() > 2
        && programs::owner_of(path).is_some_and(|(_, kind)| kind == Kind::Project)
}

pub fn check(path: &str) -> Result<(), String> {
    match is_protected(path) {
        true => Err(format!("{path}: protected, as the board needs it")),
        false => Ok(()),
    }
}

/// The same, for something new.
pub fn check_target(path: &str) -> Result<(), String> {
    match fat::names(path).next() {
        _ if is_inside_project(path) => Ok(()),
        Some(name) if name == programs::DIRECTORY => Err(format!(
            "{path}: only programs can be there, and not as files"
        )),
        _ => check(path),
    }
}

/// Writes something new, or over what there was.
fn put<R>(path: &str, what: &str, f: impl FnOnce() -> Result<R, Error>) -> Result<R, String> {
    check_target(path)?;
    tell(path, what, f)
}

/// Does something with a file, and notes in the log how it went.
fn change<R>(path: &str, what: &str, f: impl FnOnce() -> Result<R, Error>) -> Result<R, String> {
    check(path)?;
    tell(path, what, f)
}

fn tell<R>(path: &str, what: &str, f: impl FnOnce() -> Result<R, Error>) -> Result<R, String> {
    let result = f().map_err(|error| format!("{path}: {error}"));
    match &result {
        Ok(_) => note!("admin", "{path} {what}"),
        Err(error) => warning!("admin", "{error}"),
    }
    result
}

pub fn list(path: &str) -> Result<String, String> {
    let entries = fat::list(path).map_err(|error| format!("{path}: {error}"))?;
    let origins = Origins::read();
    Ok(json::list(entries.iter().map(|entry| {
        let full = format!("{path}/{}", entry.name);
        // Not what is inside a project.
        let program = programs::owner_of(&full).filter(|_| fat::names(&full).count() == 2);
        let origin = program.and_then(|(name, kind)| origins.find(name, kind));
        Object::new()
            .text("name", &entry.name)
            .number("directory", entry.is_directory)
            .number("size", entry.size)
            .text(
                "date",
                &entry.date.map(|date| format!("{date}")).unwrap_or_default(),
            )
            .number("protected", is_protected(&full))
            .text("origin", &origin.unwrap_or_default())
            // Whether it can be, or is, a program.
            .number(
                "project",
                entry.is_directory && programs::projects::is_project(&full),
            )
            .end()
    })))
}

/// Reads up to `size` bytes, from a position on.
pub fn read(path: &str, position: usize, size: usize) -> Result<Vec<u8>, String> {
    let content = fat::open(path).and_then(|file| file.read(position, size));
    content.map_err(|error| format!("{path}: {error}"))
}

pub fn write(path: &str, content: &[u8]) -> Result<(), String> {
    put(path, "written", || {
        fat::write(path, content, clock::local_time()).map(|_| ())
    })
}

/// Adds the next piece of a file, which must have `size` bytes by now: this way, repeating a
/// request does no harm.
pub fn append(path: &str, size: usize, content: &[u8]) -> Result<(), String> {
    check_target(path)?;
    let failed = |error| format!("{path}: {error}");
    if fat::open(path).map_err(failed)?.size != size {
        return Err(format!("{path}: somebody else is changing it"));
    }
    fat::append(path, content, clock::local_time()).map_err(failed)
}

/// Copies the next piece of a file to another one, which must have `position` bytes by now: a long
/// file would keep the page waiting. Returns the next position, and whether it was the last piece.
pub fn copy(
    from: &str,
    to: &str,
    position: usize,
    can_replace: bool,
) -> Result<(usize, bool), String> {
    check_target(to)?;
    if fat::names(from).eq(fat::names(to)) {
        return Err(format!("{to}: it is the same file"));
    }
    let failed = |error| format!("{from}: {error}");
    let file = fat::open(from).map_err(failed)?;
    let piece = file.read(position, COPY_SIZE).map_err(failed)?;
    if position > 0 {
        append(to, position, &piece)?;
    } else if !can_replace && fat::open(to).is_ok() {
        return Err(format!("{to}: {}", Error::Exists));
    } else {
        put(to, &format!("copied from {from}"), || {
            fat::write(to, &piece, clock::local_time())
        })?;
    }
    let next = position + piece.len();
    Ok((next, next >= file.size))
}

pub fn rename(from: &str, to: &str, can_replace: bool) -> Result<(), String> {
    check_target(to)?;
    change(from, &format!("is now {to}"), || {
        fat::rename(from, to, can_replace)
    })
}

/// Puts a file with the programs.
pub fn move_to_programs(from: &str, name: &str, can_replace: bool) -> Result<(), String> {
    check(from)?;
    programs::move_in(from, name, can_replace)
}

/// Takes a program to a directory.
pub fn move_from_programs(name: &str, directory: &str, can_replace: bool) -> Result<(), String> {
    check_target(&format!("{directory}/{}", programs::file_of(name)?))?;
    programs::move_out(name, directory, can_replace)
}

pub fn create_directory(path: &str) -> Result<(), String> {
    // A new card does not have them all, and creating them does no harm.
    if !NEEDED_DIRECTORIES
        .iter()
        .any(|&name| fat::names(path).eq([name]))
    {
        check_target(path)?;
    }
    let is_new = tell(path, "created", || fat::create_directory(path))?;
    let exists = || format!("{path}: {}", Error::Exists);
    is_new.then_some(()).ok_or_else(exists)
}

/// Removes a file, or a directory with everything it has.
pub fn remove(path: &str) -> Result<(), String> {
    change(path, "removed", || fat::remove_all(path))
}
