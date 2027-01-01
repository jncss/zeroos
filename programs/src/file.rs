//! Files and directories of the microSD card. Paths that start with `/` do so at the root. The
//! others are in the directory of the program: for `/programs/hello.elf`, `state.txt` is
//! `/data/hello/state.txt`. A program can only write there and in two directories that
//! are for all of them: `/shared`, which people can also use, and `/tmp`, which is emptied each time that
//! the board starts.

use crate::{Error, Handle, abi, call, time::Time};
use alloc::{string::String, vec::Vec};
use core::ops::Deref;

pub struct File {
    handle: Handle,
    size: usize,
    /// Where the next read will start.
    pub position: usize,
}

/// File or directory inside another directory.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub is_directory: bool,
    pub size: usize,
    /// When it was changed for the last time, if it is known.
    pub date: Option<Time>,
}

/// What a file or directory is.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub is_directory: bool,
    pub size: usize,
    /// As in `Entry`.
    pub date: Option<Time>,
}

impl File {
    pub fn open(path: &str) -> Result<Self, Error> {
        Self::from_call(abi::OPEN_FILE, path, 0)
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// Reads from `position` and moves it forward. Returns how many bytes it has read,
    /// which may be fewer than those that fit in `buffer`: 0 means the end.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let address = buffer.as_mut_ptr() as usize;
        let arguments = [self.handle.0, self.position, address, buffer.len()];
        let count = call(abi::READ, arguments)?;
        self.position += count;
        Ok(count)
    }

    /// Reads everything that is left.
    pub fn read_to_end(&mut self) -> Result<Vec<u8>, Error> {
        let size = self.size.saturating_sub(self.position);
        let mut data = Vec::new();
        data.try_reserve_exact(size).map_err(|_| Error::NoMemory)?;
        data.resize(size, 0);
        let mut done = 0;
        while done < size {
            match self.read(&mut data[done..])? {
                0 => break,
                count => done += count,
            }
        }
        data.truncate(done);
        Ok(data)
    }

    fn from_call(number: usize, path: &str, option: usize) -> Result<Self, Error> {
        let arguments = [path.as_ptr() as usize, path.len(), option, 0];
        let handle = Handle(call(number, arguments)?);
        let size = call(abi::SIZE, [handle.0, 0, 0, 0])?;
        Ok(Self {
            handle,
            size,
            position: 0,
        })
    }
}

/// Reads a whole file.
pub fn read(path: &str) -> Result<Vec<u8>, Error> {
    File::open(path)?.read_to_end()
}

/// Saves a file, or replaces the one there was, with up to 1 MiB. If the power is cut, there will be
/// either the old one or the new one, whole.
pub fn write(path: &str, content: impl AsRef<[u8]>) -> Result<(), Error> {
    save(abi::WRITE_FILE, path, content.as_ref())
}

/// Adds something to the end of a file, or creates it. If the power is cut, all of it will be there
/// or nothing.
pub fn append(path: &str, content: impl AsRef<[u8]>) -> Result<(), Error> {
    save(abi::APPEND_FILE, path, content.as_ref())
}

/// File that is changed in place, a piece at a time, and that several programs can have open at once: each one
/// sees what the others do. It has to be where the program can write. If somebody replaces it with another
/// one or removes it, it gives `Error::NotFound` from then on.
pub struct Editable(Handle);

/// A file that the program has taken, until this is dropped. It is used like the file.
pub struct Locked<'a>(&'a Editable);

impl Editable {
    /// Opens a file, or creates it if it does not exist.
    pub fn open(path: &str) -> Result<Self, Error> {
        Ok(Self(Handle(call_with(abi::EDIT_FILE, path)?)))
    }

    /// The one that it has now: others may have changed it.
    pub fn size(&self) -> Result<usize, Error> {
        call(abi::SIZE, [self.0.0, 0, 0, 0])
    }

    /// Reads from a position on. Returns how many bytes it has read, which are fewer than those that fit in
    /// `buffer` only if the file ends before.
    pub fn read_at(&self, position: usize, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut done = 0;
        while done < buffer.len() {
            let rest = &mut buffer[done..];
            let address = rest.as_mut_ptr() as usize;
            let arguments = [self.0.0, position + done, address, rest.len()];
            match call(abi::READ, arguments)? {
                0 => break,
                count => done += count,
            }
        }
        Ok(done)
    }

    /// Writes over what there is from a position on, and makes the file longer if it does not fit. The position
    /// cannot be after the end. When it returns, it is on the card. If the power is cut before, what was
    /// there may be left changed only in part, in blocks of 512 bytes. More than 1 MiB goes in several parts:
    /// if it fails, some of them may be there.
    pub fn write_at(&self, position: usize, content: impl AsRef<[u8]>) -> Result<(), Error> {
        let pieces = content.as_ref().chunks(abi::MAX_SAVE);
        for (index, piece) in pieces.enumerate() {
            let position = position + index * abi::MAX_SAVE;
            let arguments = [self.0.0, position, piece.as_ptr() as usize, piece.len()];
            call(abi::WRITE_AT, arguments)?;
        }
        Ok(())
    }

    /// Makes the file shorter, or longer with zeros. If it has to grow by more than 1 MiB and not all of it
    /// fits, it is left longer than it was.
    pub fn set_size(&self, size: usize) -> Result<(), Error> {
        loop {
            let next = size.min(self.size()? + abi::MAX_SAVE);
            call(abi::SET_SIZE, [self.0.0, next, 0, 0])?;
            if next == size {
                return Ok(());
            }
        }
    }

    /// Waits until no other program is writing, so that none does until the result is dropped. Only those
    /// that also ask for it respect it. The error is `Timeout` if it takes longer than `timeout_ms`.
    pub fn lock_to_read(&mut self, timeout_ms: u32) -> Result<Locked<'_>, Error> {
        self.take(abi::LOCK_READ, timeout_ms)?;
        Ok(Locked(self))
    }

    /// The same, to be the only one that has it: it waits for those that read too.
    pub fn lock_to_write(&mut self, timeout_ms: u32) -> Result<Locked<'_>, Error> {
        self.take(abi::LOCK_WRITE, timeout_ms)?;
        Ok(Locked(self))
    }

    /// `access` is `abi::LOCK_READ` or `abi::LOCK_WRITE`.
    pub(crate) fn take(&self, access: usize, timeout_ms: u32) -> Result<(), Error> {
        let arguments = [self.0.0, access, timeout_ms as usize, 0];
        call(abi::LOCK_FILE, arguments).map(|_| ())
    }

    pub(crate) fn leave(&self) {
        let _ = call(abi::LOCK_FILE, [self.0.0, abi::LOCK_NONE, 0, 0]);
    }
}

impl Deref for Locked<'_> {
    type Target = Editable;

    fn deref(&self) -> &Editable {
        self.0
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        self.0.leave();
    }
}

fn save(number: usize, path: &str, content: &[u8]) -> Result<(), Error> {
    let (path, size) = (path.as_ptr() as usize, path.len());
    let arguments = [path, size, content.as_ptr() as usize, content.len()];
    call(number, arguments).map(|_| ())
}

pub fn remove(path: &str) -> Result<(), Error> {
    call_with(abi::REMOVE_FILE, path).map(|_| ())
}

/// Gives another name to a file, or takes it to another directory where the program can write. If there is
/// already a file with the new name, it is replaced. Directories can only be renamed inside `/shared`.
pub fn rename(from: &str, to: &str) -> Result<(), Error> {
    let arguments = [
        from.as_ptr() as usize,
        from.len(),
        to.as_ptr() as usize,
        to.len(),
    ];
    call(abi::RENAME, arguments).map(|_| ())
}

/// Creates a directory, which can only be inside `/shared`. Returns `false` if it already existed.
pub fn create_directory(path: &str) -> Result<bool, Error> {
    Ok(call_with(abi::CREATE_DIRECTORY, path)? == 1)
}

/// Removes a directory of `/shared`, which must be empty.
pub fn remove_directory(path: &str) -> Result<(), Error> {
    call_with(abi::REMOVE_DIRECTORY, path).map(|_| ())
}

fn call_with(number: usize, path: &str) -> Result<usize, Error> {
    call(number, [path.as_ptr() as usize, path.len(), 0, 0])
}

pub fn info(path: &str) -> Result<Info, Error> {
    let mut all = [0_u64; 3];
    let address = all.as_mut_ptr() as usize;
    call(
        abi::FILE_INFO,
        [path.as_ptr() as usize, path.len(), address, 0],
    )?;
    let [size, date, is_directory] = all;
    Ok(Info {
        is_directory: is_directory != 0,
        size: size as usize,
        date: to_time(date),
    })
}

/// Bytes that can still be saved in `/shared`.
pub fn free_space() -> Result<u64, Error> {
    Ok(call(abi::CARD_SPACE, [0; 4])? as u64)
}

/// Bytes that fit in the whole card.
pub fn card_size() -> Result<u64, Error> {
    Ok(call(abi::CARD_SPACE, [1, 0, 0, 0])? as u64)
}

fn to_time(seconds: u64) -> Option<Time> {
    let unix_ms = seconds * 1000;
    (seconds > 0).then_some(Time { unix_ms })
}

/// Content of a directory. The root is `/`, and the directory of the program is an empty text.
pub fn list(path: &str) -> Result<Vec<Entry>, Error> {
    let content = File::from_call(abi::OPEN_DIRECTORY, path, 1)?.read_to_end()?;
    let mut rest = content.as_slice();
    let mut entries = Vec::new();
    // See the format in `abi::OPEN_DIRECTORY`.
    while let Some((header, after)) = rest.split_first_chunk::<19>() {
        let (size, other) = header.split_first_chunk::<8>().ok_or(Error::Invalid)?;
        let (other, date) = other.split_last_chunk::<8>().ok_or(Error::Invalid)?;
        let &[is_directory, low, high] = other else {
            return Err(Error::Invalid);
        };
        let (name, after) = after.split_at(u16::from_le_bytes([low, high]) as usize);
        entries.push(Entry {
            name: String::from_utf8_lossy(name).into_owned(),
            is_directory: is_directory != 0,
            size: u64::from_le_bytes(*size) as usize,
            date: to_time(u64::from_le_bytes(*date)),
        });
        rest = after;
    }
    Ok(entries)
}
