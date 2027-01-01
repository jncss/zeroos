//! Files and directories of the microSD card. Paths that start with `/` do so at the root. The
//! others are in the directory of the program: for `/programs/hello.elf`, `state.txt` is
//! `/data/hello/state.txt`. A program can only write there and in `/tmp`, which is for all of them,
//! and is emptied each time that the board starts.

use crate::{Error, Handle, abi, call};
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
}

impl File {
    pub fn open(path: &str) -> Result<Self, Error> {
        Self::from_call(abi::OPEN_FILE, path)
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

    fn from_call(number: usize, path: &str) -> Result<Self, Error> {
        let handle = Handle(call(number, [path.as_ptr() as usize, path.len(), 0, 0])?);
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
    call(abi::REMOVE_FILE, [path.as_ptr() as usize, path.len(), 0, 0]).map(|_| ())
}

/// Content of a directory. The root is `/`, and the directory of the program is an empty text.
pub fn list(path: &str) -> Result<Vec<Entry>, Error> {
    let content = File::from_call(abi::OPEN_DIRECTORY, path)?.read_to_end()?;
    let mut rest = content.as_slice();
    let mut entries = Vec::new();
    // See the format in `abi::OPEN_DIRECTORY`.
    while let Some((header, after)) = rest.split_first_chunk::<11>() {
        let [size @ .., is_directory, low, high] = *header;
        let (name, after) = after.split_at(u16::from_le_bytes([low, high]) as usize);
        entries.push(Entry {
            name: String::from_utf8_lossy(name).into_owned(),
            is_directory: is_directory != 0,
            size: u64::from_le_bytes(size) as usize,
        });
        rest = after;
    }
    Ok(entries)
}
