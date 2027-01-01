//! Files and directories of the microSD card. Paths that start with `/` do so at the root. The
//! others are in the directory of the program: for `/programs/hello.elf`, `state.txt` is
//! `/data/hello/state.txt`. A program can only write there and in two directories that
//! are for all of them: `/shared`, which people can also use, and `/tmp`, which is emptied each time that
//! the board starts.

use crate::{Error, Handle, abi, call, time::Time};
use alloc::{string::String, vec::Vec};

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
