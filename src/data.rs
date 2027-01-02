//! What each program can do with the microSD card.
//!
//! It can read everything except what is private, and write only in its own directory, inside
//! `DIRECTORY`, and in `TEMPORARY` and `SHARED`, which are for all of them. As programs can use the network, what
//! is private is whatever could give away the password of the Wi-Fi network or the key of the
//! updates, and what other programs have saved. The settings can also confine a program to its own
//! directory.

use crate::{
    abi, clock, fat,
    lock::Mutex,
    process, programs, settings, timer,
    update::{self, PIECE_SIZE},
};
use alloc::{format, string::String, vec::Vec};

/// Directory of the microSD card with those of the programs.
const DIRECTORY: &str = "data";

/// For what does not have to be kept, or is for another program. It is emptied when the board starts.
pub const TEMPORARY: &str = "tmp";

/// For what is also for people, such as the files that a service gives to the computers of the network. It
/// can have directories inside, and no other limit than the space of the card.
pub const SHARED: &str = "shared";

/// It has the settings on trial and the log.
const SYSTEM: &str = "system";

/// Limits for each program, and for all of them together in `TEMPORARY`, so that one that never
/// stops writing does not leave the log and the updates without space.
const MAX_FILES: usize = 256;
const MAX_SIZE: usize = 64 << 20;

/// What `SHARED` has to leave free on the card, for everything else.
const RESERVED: u64 = 16 << 20;
/// How long the last count of the free space is good for. The others that write are not that many.
const COUNT_MS: u64 = 300_000;

/// Space of the card, when it was last counted.
#[derive(Clone, Copy)]
struct Space {
    size: u64,
    /// For `SHARED`, without what has been written there since then.
    left: u64,
    counted_at: u64,
}

/// Counting it takes a moment, and files come in many pieces.
static SPACE: Mutex<Option<Space>> = Mutex::new(None);

/// Directory of a program. It is not created until something is written.
#[derive(Clone)]
pub struct Folder {
    /// In lowercase, as the card does not distinguish it.
    owner: String,
    /// It cannot read anything else.
    is_confined: bool,
    /// The names in the path of the program, if it is in Lua, or in that of its directory, if it has its own: what
    /// runs it has to read it, wherever it is.
    script: Option<Vec<String>>,
}

impl Folder {
    /// The one of the program in the file `path`. If it is not one of those of the board, it
    /// uses the one of `parent`, the program that starts it: otherwise, a program could save
    /// another one with any name, and use the directory of whoever has that name.
    pub fn new(path: &str, parent: Option<&Folder>, is_confined: bool) -> Self {
        let names: Vec<String> = fat::names(path).collect();
        let owner = match (names.as_slice(), parent) {
            ([directory, file], _) if directory == programs::DIRECTORY => programs::split(file)
                .map_or(file.as_str(), |(name, _)| name)
                .into(),
            ([directory, project, main], _)
                if directory == programs::DIRECTORY && main == update::MAIN =>
            {
                project.clone()
            }
            (_, Some(parent)) => parent.owner.clone(),
            (_, None) => String::new(), // nothing can be saved there
        };
        let is_inside = names.len() > 2 && names[0] == programs::DIRECTORY;
        let size = if is_inside { 2 } else { names.len() };
        Self {
            owner,
            is_confined,
            script: process::is_script(path).then(|| names[..size].into()),
        }
    }

    /// The one of a program, by its name.
    fn of(program: &str) -> Self {
        Self {
            owner: fat::names(program).collect(),
            is_confined: false,
            script: None,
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
        if let Some(script) = &self.script
            && fat::names(&path)
                .take(script.len())
                .eq(script.iter().cloned())
        {
            return Ok(path);
        }
        // People have put there what they want to be seen.
        let is_private = !is_in(SHARED, &path) && {
            fat::names(&path).enumerate().any(|(depth, name)| {
                (depth == 0 && (name == SYSTEM || name == DIRECTORY))
                    // Computers keep there what has been deleted, for example.
                    || name.starts_with('.')
                    // Also the copies that some editors make, such as `settings.txt~`.
                    || name.starts_with(settings::FILE)
                    || name.starts_with(settings::OLD_FILE)
            })
        };
        match self.depth(&path).is_none() && (self.is_confined || is_private) {
            true => Err(abi::Error::Forbidden),
            false => Ok(path),
        }
    }

    fn to_write(&self, path: &str) -> Result<String, abi::Error> {
        // What it could not read later is not for it to write either.
        let path = self.to_read(path)?;
        let depth = fat::names(&path).count();
        if is_in(SHARED, &path) && depth > 1 {
            // Directories may be told with a "/" at the end.
            return Ok(path.trim_end_matches('/').into());
        }
        // Not in directories inside them, which are not counted in the limits.
        if self.depth(&path) != Some(1) && !(is_in(TEMPORARY, &path) && depth == 2) {
            return Err(abi::Error::Forbidden);
        }
        // Only the characters that have no problems anywhere.
        let name = path.rsplit('/').next().unwrap_or_default();
        let is_valid = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        match name.bytes().all(is_valid) && !name.starts_with('.') {
            true => Ok(path),
            false => Err(fat::Error::BadName.into()),
        }
    }

    /// The same, for what can only be in `SHARED`.
    fn to_share(&self, path: &str) -> Result<String, abi::Error> {
        let path = self.to_write(path)?;
        match is_in(SHARED, &path) {
            true => Ok(path),
            false => Err(abi::Error::Forbidden),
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

    pub fn info(&self, path: &str) -> Result<fat::Entry, abi::Error> {
        Ok(fat::info(&self.to_read(path)?)?)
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
        self.make_room(&path, content.len(), true)?;
        match fat::append(&path, content, time) {
            Err(fat::Error::NotFound) => fat::write(&path, content, time).map(|_| ())?,
            result => result?,
        }
        Ok(())
    }

    /// Opens a file to change it in place, or creates it.
    pub fn edit(&self, path: &str) -> Result<Edited, abi::Error> {
        let path = self.to_write(path)?;
        self.make_room(&path, 0, true)?;
        let file = fat::edit(&path, clock::local_time())?;
        Ok(Edited { file, path })
    }

    pub fn remove(&self, path: &str) -> Result<(), abi::Error> {
        Ok(fat::remove(&self.to_write(path)?)?)
    }

    /// Changes the name of a file or takes it to another directory, and replaces the one there was. Only
    /// `SHARED` can have directories.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), abi::Error> {
        let (from, to) = (self.to_write(from)?, self.to_write(to)?);
        if !is_in(SHARED, &from) || !is_in(SHARED, &to) {
            let file = fat::info(&from)?;
            if file.is_directory {
                return Err(abi::Error::NotAFile);
            }
            self.make_room(&to, file.size, false)?;
        }
        Ok(fat::rename(&from, &to, true)?)
    }

    /// Returns `false` if it already existed.
    pub fn create_directory(&self, path: &str) -> Result<bool, abi::Error> {
        let path = self.to_share(path)?;
        take_space(0)?;
        Ok(fat::create_directory(&path)?)
    }

    pub fn remove_directory(&self, path: &str) -> Result<(), abi::Error> {
        Ok(fat::remove_directory(&self.to_share(path)?)?)
    }

    /// Creates the directory if needed, and checks that `size` more bytes for a file fit in it. Two
    /// copies of the program at once may go a bit over the limit.
    fn make_room(&self, path: &str, size: usize, is_kept: bool) -> Result<(), abi::Error> {
        if is_in(SHARED, path) {
            take_space(size as u64)?;
            fat::create_directory(SHARED)?;
            return Ok(());
        }
        let directory = match is_in(TEMPORARY, path) {
            true => TEMPORARY.into(),
            false => {
                fat::create_directory(DIRECTORY)?;
                format!("{DIRECTORY}/{}", self.owner)
            }
        };
        fat::create_directory(&directory)?;
        let entries = fat::list(&directory)?;
        let name = fat::names(path).last();
        let (mut count, mut total) = (1, size);
        for entry in entries {
            let is_same = fat::names(&entry.name).next() == name;
            count += usize::from(!is_same);
            if !is_same || is_kept {
                total = total.saturating_add(entry.size);
            }
        }
        match count > MAX_FILES || total > MAX_SIZE {
            true => Err(abi::Error::Full),
            false => Ok(()),
        }
    }
}

/// File open to change it in place.
pub struct Edited {
    pub file: fat::Edited,
    /// The one that it had when it was opened: it is for the limits.
    path: String,
}

impl Edited {
    /// Writes over what there is from `position` on, and makes the file longer if needed.
    pub fn write(
        &self,
        folder: &Folder,
        position: usize,
        content: &[u8],
    ) -> Result<(), abi::Error> {
        let end = position.checked_add(content.len());
        self.make_room(folder, end.ok_or(abi::Error::Invalid)?)?;
        Ok(self.file.write(position, content, clock::local_time())?)
    }

    pub fn set_size(&self, folder: &Folder, size: usize) -> Result<(), abi::Error> {
        if self.make_room(folder, size)? > abi::MAX_SAVE {
            return Err(abi::Error::Invalid);
        }
        Ok(self.file.set_size(size, clock::local_time())?)
    }

    /// Checks that the file can have `size` bytes, and returns how many more they are.
    fn make_room(&self, folder: &Folder, size: usize) -> Result<usize, abi::Error> {
        let more = size.saturating_sub(self.file.size()?);
        if more > 0 {
            folder.make_room(&self.path, more, true)?;
        }
        Ok(more)
    }
}

/// Whether a path is a directory of the root, or something inside it.
fn is_in(directory: &str, path: &str) -> bool {
    fat::names(path)
        .next()
        .is_some_and(|name| name == directory)
}

/// Notes that `size` bytes more are going to be written in `SHARED`, if they fit. What is removed is not
/// noted: when it seems that there is no space left, it is counted again.
fn take_space(size: u64) -> Result<Space, abi::Error> {
    SPACE.with(|space| {
        let now = timer::uptime_ms();
        let is_good = |space: &Space| space.left > size && now - space.counted_at < COUNT_MS;
        let mut current = match space.filter(is_good) {
            Some(space) => space,
            None => {
                let (card, free) = fat::usage()?;
                Space {
                    size: card,
                    left: free.saturating_sub(RESERVED),
                    counted_at: now,
                }
            }
        };
        let left = current.left.checked_sub(size);
        current.left = left.unwrap_or(current.left);
        *space = Some(current);
        match left {
            Some(left) if left > 0 || size == 0 => Ok(current),
            _ => Err(abi::Error::Full),
        }
    })
}

/// Bytes that can still be written in `SHARED`.
pub fn free_space() -> Result<u64, abi::Error> {
    Ok(take_space(0)?.left)
}

pub fn card_size() -> Result<u64, abi::Error> {
    Ok(take_space(0)?.size)
}

/// Creates the directories that they share, if needed, and leaves the temporary one as new. It has to be
/// before any of them starts.
pub fn prepare() {
    if let Err(error) = fat::create_directory(SHARED) {
        warning!("start", "/{SHARED}: {error}");
    }
    empty_temporary();
}

fn empty_temporary() {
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
