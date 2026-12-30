//! Fitxers i carpetes de la microSD, només per llegir. Els camins comencen a l'arrel.

use crate::{Error, Handle, abi, call};
use alloc::{string::String, vec::Vec};

pub struct File {
    handle: Handle,
    size: usize,
    /// On començarà la pròxima lectura.
    pub position: usize,
}

/// Fitxer o carpeta dins d'una altra carpeta.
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

    /// Llegeix a partir de `position`, i la fa avançar. Retorna quants bytes ha llegit,
    /// que poden ser menys dels que caben a `buffer`: 0 vol dir que s'ha acabat.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let address = buffer.as_mut_ptr() as usize;
        let arguments = [self.handle.0, self.position, address, buffer.len()];
        let count = call(abi::READ, arguments)?;
        self.position += count;
        Ok(count)
    }

    /// Llegeix tot el que queda.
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

/// Llegeix un fitxer sencer.
pub fn read(path: &str) -> Result<Vec<u8>, Error> {
    File::open(path)?.read_to_end()
}

/// Contingut d'una carpeta. La de l'arrel és `/`.
pub fn list(path: &str) -> Result<Vec<Entry>, Error> {
    let content = File::from_call(abi::OPEN_DIRECTORY, path)?.read_to_end()?;
    let mut rest = content.as_slice();
    let mut entries = Vec::new();
    // Vegeu el format a `abi::OPEN_DIRECTORY`.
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
