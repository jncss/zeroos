//! What each program can do with the microSD card.
//!
//! It can read everything except what is private, and write only in its own directory, inside
//! `DIRECTORY`, and in `TEMPORARY`, which all of them share. As programs can use the network, what
//! is private is whatever could give away the password of the Wi-Fi network or the key of the
//! updates, and what other programs have saved. The settings can also confine a program to its own
//! directory.

use crate::{abi, clock, fat, programs, settings, update::PIECE_SIZE};
use alloc::{format, string::String, vec::Vec};

/// Directory of the microSD card with those of the programs.
const DIRECTORY: &str = "data";

/// For what does not have to be kept, or is for another program. It is emptied when the board starts.
pub const TEMPORARY: &str = "tmp";

/// It has the settings on trial and the log.
const SYSTEM: &str = "system";

/// Limits for each program, and for all of them together in `TEMPORARY`, so that one that never
/// stops writing does not leave the log and the updates without space.
const MAX_FILES: usize = 256;
const MAX_SIZE: usize = 64 << 20;

/// Directory of a program. It is not created until something is written.
#[derive(Clone)]
pub struct Folder {
    /// In lowercase, as the card does not distinguish it.
    owner: String,
    /// It cannot read anything else.
    is_confined: bool,
}

impl Folder {
    /// The one of the program in the file `path`. If it is not one of those of the board, it
    /// uses the one of `parent`, the program that starts it: otherwise, a program could save
    /// another one with any name, and use the directory of whoever has that name.
    pub fn new(path: &str, parent: Option<&Folder>, is_confined: bool) -> Self {
        let names: Vec<String> = fat::names(path).collect();
        let owner = match (names.as_slice(), parent) {
            ([directory, file], _) if directory == programs::DIRECTORY => {
                file.strip_suffix(".elf").unwrap_or(file).into()
            }
            (_, Some(parent)) => parent.owner.clone(),
            (_, None) => String::new(), // nothing can be saved there
        };
        Self { owner, is_confined }
    }

    /// The one of a program, by its name.
    fn of(program: &str) -> Self {
        Self {
            owner: fat::names(program).collect(),
            is_confined: false,
        }
    }

    /// Path from the root of the card. The ones that do not start with `/` are inside the
    /// directory.
    fn absolute(&self, path: &str) -> String {
        match path.starts_with('/') {
            true => path.into(),
            false => format!("{DIRECTORY}/{}/{path}", self.owner),
        }
    }

    /// If `path` is in the directory, how many names it has from there on.
    fn depth(&self, path: &str) -> Option<usize> {
        let mut names = fat::names(path);
        let is_inside = !self.owner.is_empty()
            && names.next().is_some_and(|name| name == DIRECTORY)
            && names.next().is_some_and(|name| name == self.owner);
        is_inside.then(|| names.count())
    }

    /// Path of something that the program wants to read, from the root of the card.
    pub fn to_read(&self, path: &str) -> Result<String, abi::Error> {
        let path = self.absolute(path);
        let is_private = || {
            fat::names(&path).enumerate().any(|(depth, name)| {
                (depth == 0 && (name == SYSTEM || name == DIRECTORY))
                    // Computers keep there what has been deleted, for example.
                    || name.starts_with('.')
                    // Also the copies that some editors make, such as `settings.txt~`.
                    || name.starts_with(settings::FILE)
                    || name.starts_with(settings::OLD_FILE)
            })
        };
        match self.depth(&path).is_none() && (self.is_confined || is_private()) {
            true => Err(abi::Error::Forbidden),
            false => Ok(path),
        }
    }

    fn to_write(&self, path: &str) -> Result<String, abi::Error> {
        // What it could not read later is not for it to write either.
        let path = self.to_read(path)?;
        // Not in directories inside them, which are not counted in the limits.
        let is_shared = is_temporary(&path) && fat::names(&path).count() == 2;
        if self.depth(&path) != Some(1) && !is_shared {
            return Err(abi::Error::Forbidden);
        }
        // Only the characters that have no problems anywhere.
        let name = path.rsplit('/').next().unwrap_or_default();
        let is_valid = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        match name.bytes().all(is_valid) {
            true => Ok(path),
            false => Err(fat::Error::BadName.into()),
        }
    }

    pub fn list(&self, path: &str) -> Result<Vec<fat::Entry>, abi::Error> {
        let path = self.to_read(path)?;
        match fat::list(&path) {
            // Nothing has been saved yet.
            Err(fat::Error::NotFound) if self.depth(&path) == Some(0) => Ok(Vec::new()),
            result => Ok(result?),
        }
    }

    /// Creates a file, or replaces it with another one of any size.
    pub fn write(&self, path: &str, content: &[u8]) -> Result<(), abi::Error> {
        let path = self.to_write(path)?;
        self.make_room(&path, content.len(), false)?;
        fat::write(&path, content, clock::local_time())?;
        Ok(())
    }

    /// Adds something to the end of a file, or creates it.
    pub fn append(&self, path: &str, content: &[u8]) -> Result<(), abi::Error> {
        let path = self.to_write(path)?;
        let time = clock::local_time();
        match self.make_room(&path, content.len(), true)? {
            true => fat::append(&path, content, time)?,
            false => {
                fat::write(&path, content, time)?;
            }
        }
        Ok(())
    }

    pub fn remove(&self, path: &str) -> Result<(), abi::Error> {
        Ok(fat::remove(&self.to_write(path)?)?)
    }

    /// Creates the directory if needed, and checks that `size` more bytes for a file fit in it.
    /// Returns whether the file already exists. Two copies of the program at once may go a bit
    /// over the limit.
    fn make_room(&self, path: &str, size: usize, is_kept: bool) -> Result<bool, abi::Error> {
        let directory = match is_temporary(path) {
            true => TEMPORARY.into(),
            false => {
                fat::create_directory(DIRECTORY)?;
                format!("{DIRECTORY}/{}", self.owner)
            }
        };
        fat::create_directory(&directory)?;
        let entries = fat::list(&directory)?;
        let name = fat::names(path).last();
        let (mut count, mut total, mut exists) = (1, size, false);
        for entry in entries {
            let is_same = fat::names(&entry.name).next() == name;
            exists |= is_same;
            count += usize::from(!is_same);
            if !is_same || is_kept {
                total = total.saturating_add(entry.size);
            }
        }
        match count > MAX_FILES || total > MAX_SIZE {
            true => Err(abi::Error::Full),
            false => Ok(exists),
        }
    }
}

fn is_temporary(path: &str) -> bool {
    fat::names(path)
        .next()
        .is_some_and(|name| name == TEMPORARY)
}

/// Leaves the directory that they share as new. It has to be before any of them starts.
pub fn empty_temporary() {
    let entries = match fat::list(TEMPORARY) {
        Err(fat::Error::NotFound) => fat::create_directory(TEMPORARY).map(|_| Vec::new()),
        result => result,
    };
    let entries = match entries {
        Ok(entries) => entries,
        Err(error) => return warning!("start", "/{TEMPORARY}: {error}"),
    };
    let mut count = 0;
    for entry in &entries {
        let path = format!("/{TEMPORARY}/{}", entry.name);
        match fat::remove_all(&path) {
            Ok(()) => count += 1,
            Err(error) => warning!("start", "{path}: {error}"),
        }
    }
    if count > 0 {
        detail!("start", "/{TEMPORARY} emptied: it had {count} files");
    }
}

/// Whether a program with this name has saved something.
pub fn exists(program: &str) -> bool {
    fat::list(&format!("{DIRECTORY}/{program}")).is_ok()
}

/// Gives what a program has saved, if there is anything, to another name.
pub fn rename(program: &str, new_name: &str) -> Result<(), fat::Error> {
    let [from, to] = [program, new_name].map(|name| format!("{DIRECTORY}/{name}"));
    match fat::rename(&from, &to, false) {
        Err(fat::Error::NotFound) => Ok(()),
        result => result,
    }
}

/// Files of all the programs, for the computer. There is one line for each one, with these fields
/// separated by tabs: program, name, size and date, which is empty if it is not known.
pub fn list() -> Result<String, fat::Error> {
    let directories = match fat::list(DIRECTORY) {
        Err(fat::Error::NotFound) => Vec::new(),
        result => result?,
    };
    let mut lines = String::new();
    for directory in directories.iter().filter(|entry| entry.is_directory) {
        let program = &directory.name;
        for file in fat::list(&format!("{DIRECTORY}/{program}"))? {
            if !file.is_directory {
                let date = file.date.map(|date| format!("{date}")).unwrap_or_default();
                lines += &format!("{program}\t{}\t{}\t{date}\n", file.name, file.size);
            }
        }
    }
    Ok(lines)
}

/// Reads up to `PIECE_SIZE` bytes of a file, from a position on.
pub fn read(program: &str, name: &str, position: usize) -> Result<Vec<u8>, abi::Error> {
    let path = Folder::of(program).to_read(name)?;
    Ok(fat::open(&path)?.read(position, PIECE_SIZE)?)
}

/// Writes a file in the directory of a program, which must be on the card.
pub fn write(program: &str, name: &str, content: &[u8]) -> Result<(), String> {
    if !programs::exists(program)? {
        return Err("there is no such program on the card".into());
    }
    let result = Folder::of(program).write(name, content);
    result.map_err(|error| format!("{error}"))
}

pub fn remove(program: &str, name: &str) -> Result<(), abi::Error> {
    Folder::of(program).remove(name)
}
