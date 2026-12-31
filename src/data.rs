//! What each program can do with the microSD card.
//!
//! It can read everything except what is private, and write only in its own directory, inside
//! `DIRECTORY`. As programs can use the network, what is private is whatever could give away the
//! password of the Wi-Fi network or the key of the updates, and what other programs have saved.

use crate::{abi, clock, fat, programs, settings};
use alloc::{format, string::String, vec::Vec};

/// Directory of the microSD card with those of the programs.
const DIRECTORY: &str = "data";

/// It has the settings on trial and the log.
const SYSTEM: &str = "system";

/// Limits for each program, so that one that never stops writing does not leave the log and the
/// updates without space.
const MAX_FILES: usize = 256;
const MAX_SIZE: usize = 64 << 20;

/// Directory of a program. It is not created until something is written.
#[derive(Clone)]
pub struct Folder {
    /// In lowercase, as the card does not distinguish it.
    owner: String,
}

impl Folder {
    /// The one of the program in the file `path`. If it is not one of those of the board, it
    /// uses the one of `parent`, the program that starts it: otherwise, a program could save
    /// another one with any name, and use the directory of whoever has that name.
    pub fn new(path: &str, parent: Option<&Folder>) -> Self {
        let names: Vec<String> = fat::names(path).collect();
        match (names.as_slice(), parent) {
            ([directory, file], _) if directory == programs::DIRECTORY => Self {
                owner: file.strip_suffix(".elf").unwrap_or(file).into(),
            },
            (_, Some(parent)) => parent.clone(),
            (_, None) => Self {
                owner: String::new(), // nothing can be saved there
            },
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
        let is_private = self.depth(&path).is_none()
            && fat::names(&path).enumerate().any(|(depth, name)| {
                (depth == 0 && (name == SYSTEM || name == DIRECTORY))
                    // Computers keep there what has been deleted, for example.
                    || name.starts_with('.')
                    // Also the copies that some editors make, such as `settings.txt~`.
                    || name.starts_with(settings::FILE)
                    || name.starts_with(settings::OLD_FILE)
            });
        match is_private {
            true => Err(abi::Error::Forbidden),
            false => Ok(path),
        }
    }

    fn to_write(&self, path: &str) -> Result<String, abi::Error> {
        let path = self.absolute(path);
        match self.depth(&path) {
            // Not in directories inside it, which are not counted in the limits.
            Some(1) => Ok(path),
            _ => Err(abi::Error::Forbidden),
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
        let directory = format!("{DIRECTORY}/{}", self.owner);
        fat::create_directory(DIRECTORY)?;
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
