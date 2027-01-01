//! The files as the library of the programs gives them, for what the kernel shares with it: the engine of the
//! databases (`programs/src/db`). Unlike the programs, it can change any of them.

use crate::{abi, clock, fat, sched, timer};

/// File that is changed in place, as that of `programs/src/file.rs`.
pub struct Editable(fat::Edited);

impl Editable {
    /// Opens a file, or creates it if it does not exist.
    pub fn open(path: &str) -> Result<Self, abi::Error> {
        Ok(Self(fat::edit(path, clock::local_time())?))
    }

    pub fn size(&self) -> Result<usize, abi::Error> {
        Ok(self.0.size()?)
    }

    /// Returns how many bytes it has read, which are fewer than those of `buffer` only if the file ends before.
    pub fn read_at(&self, position: usize, buffer: &mut [u8]) -> Result<usize, abi::Error> {
        let content = self.0.read(position, buffer.len())?;
        buffer[..content.len()].copy_from_slice(&content);
        Ok(content.len())
    }

    pub fn write_at(&self, position: usize, content: impl AsRef<[u8]>) -> Result<(), abi::Error> {
        Ok(self
            .0
            .write(position, content.as_ref(), clock::local_time())?)
    }

    pub fn set_size(&self, size: usize) -> Result<(), abi::Error> {
        Ok(self.0.set_size(size, clock::local_time())?)
    }

    /// `access` is `abi::LOCK_READ` or `abi::LOCK_WRITE`.
    pub fn take(&self, access: usize, timeout_ms: u32) -> Result<(), abi::Error> {
        let access = match access {
            abi::LOCK_READ => fat::Access::Read,
            _ => fat::Access::Write,
        };
        let deadline = timer::uptime_ms() + u64::from(timeout_ms);
        while !self.0.take(access)?.ok_or(abi::Error::Invalid)? {
            if timer::uptime_ms() >= deadline {
                self.0.release();
                return Err(abi::Error::Timeout);
            }
            sched::sleep_ms(1);
        }
        Ok(())
    }

    pub fn leave(&self) {
        self.0.release();
    }
}
