//! Files that are changed in place, a piece at a time. Several can have the same one open: all of them see
//! what the others do, and can take turns.
//!
//! What is written over something else has no copy of it: if the power is cut, some blocks may be the
//! new ones and others the old ones. Making a file longer or shorter does happen at once.

use super::{Entry, Error, Run, Volume, count_clusters, with_volume, write::Directory};
use crate::{lock::Mutex, sd::BLOCK};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Where the entry of a file is: the first cluster of its directory, and the position there. Unlike the
/// first cluster of the file, empty ones also have it.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Place {
    pub directory: u32,
    pub position: usize,
}

/// What all those that have a file open share.
pub(super) struct Opened {
    /// Without any of them, it is forgotten.
    turns: Weak<Turns>,
    place: Place,
    size: usize,
    runs: Vec<Run>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    Read,
    Write,
}

/// Those that have taken the file or wait for it, in the order in which they came.
struct Turns(Mutex<Vec<(usize, Access)>>);

/// File open to change it. What it has taken is free again when it is dropped.
pub struct Edited {
    turns: Arc<Turns>,
    /// To tell it apart from the others.
    id: usize,
}

/// Opens a file, or creates it. If it is replaced or removed later, it gives `NotFound`.
pub fn edit(path: &str, time: Option<u64>) -> Result<Edited, Error> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let turns = with_volume(|volume| volume.edit_file(path, time))?;
    let id = NEXT.fetch_add(1, Relaxed);
    Ok(Edited { turns, id })
}

impl Edited {
    pub fn size(&self) -> Result<usize, Error> {
        self.with(|_, opened| Ok(opened.size))
    }

    /// As `File::read`.
    pub fn read(&self, offset: usize, size: usize) -> Result<Vec<u8>, Error> {
        self.with(|volume, opened| volume.read_part(&opened.runs, opened.size, offset, size))
    }

    /// Writes over what there is from `offset` on, and makes the file longer if it does not fit. It cannot
    /// start after the end. The date only changes with the size.
    pub fn write(&self, offset: usize, content: &[u8], time: Option<u64>) -> Result<(), Error> {
        self.with(|volume, opened| {
            let room = opened.size.checked_sub(offset).ok_or(Error::BeyondEnd)?;
            let (here, beyond) = content.split_at(content.len().min(room));
            // First what can fail without having changed anything.
            if !beyond.is_empty() {
                volume.lengthen_opened(opened, beyond, time)?;
            }
            volume.overwrite(&opened.runs, offset, here)
        })
    }

    /// What is added is full of zeros.
    pub fn set_size(&self, size: usize, time: Option<u64>) -> Result<(), Error> {
        self.with(|volume, opened| match size.checked_sub(opened.size) {
            None => volume.shorten_opened(opened, size, time),
            Some(0) => Ok(()),
            Some(more) => {
                let mut zeros = Vec::new();
                zeros.try_reserve_exact(more).map_err(|_| Error::NoMemory)?;
                zeros.resize(more, 0);
                volume.lengthen_opened(opened, &zeros, time)
            }
        })
    }

    /// Asks for the file, and tells whether it has it: many can read at once, but whoever writes is alone.
    /// Otherwise it keeps its place among those that wait, until `release`. `None` if it had already asked for
    /// it in another way.
    pub fn take(&self, access: Access) -> Result<Option<bool>, Error> {
        self.turns.0.with(|queue| {
            let index = match queue.iter().position(|(id, _)| *id == self.id) {
                Some(index) if queue[index].1 != access => return Ok(None),
                Some(index) => index,
                None => {
                    queue.try_reserve(1).map_err(|_| Error::NoMemory)?;
                    queue.push((self.id, access));
                    queue.len() - 1
                }
            };
            let mut before = queue[..index].iter();
            Ok(Some(match access {
                Access::Read => before.all(|(_, access)| *access == Access::Read),
                Access::Write => index == 0,
            }))
        })
    }

    /// Leaves the file to the others, or stops waiting for it.
    pub fn release(&self) {
        self.turns
            .0
            .with(|queue| queue.retain(|(id, _)| *id != self.id));
    }

    fn with<R>(
        &self,
        f: impl FnOnce(&mut Volume, &mut Opened) -> Result<R, Error>,
    ) -> Result<R, Error> {
        with_volume(|volume| {
            let mut files = volume.edited.iter();
            let index = files.position(|file| file.turns.as_ptr() == Arc::as_ptr(&self.turns));
            // It is taken out meanwhile, and there will still be room to put it back.
            let mut opened = volume.edited.swap_remove(index.ok_or(Error::NotFound)?);
            let result = f(volume, &mut opened);
            volume.edited.push(opened);
            result
        })
    }
}

impl Drop for Edited {
    fn drop(&mut self) {
        self.release();
    }
}

impl Volume {
    fn edit_file(&mut self, path: &str, time: Option<u64>) -> Result<Arc<Turns>, Error> {
        let (directory, entry) = match self.find_to_change(path)? {
            (directory, _, Some(entry)) => (directory, entry),
            _ => {
                self.write_file(path, &[], time)?;
                let (directory, _, entry) = self.find_to_change(path)?;
                (directory, entry.ok_or(Error::Corrupt)?)
            }
        };
        let place = directory.place(entry.position);
        self.edited.retain(|file| file.turns.strong_count() > 0);
        let mut files = self.edited.iter();
        if let Some(file) = files.find(|file| file.place == place)
            && let Some(turns) = file.turns.upgrade()
        {
            return Ok(turns);
        }
        let file = self.open_entry(&entry)?;
        self.edited.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let turns = Arc::new(Turns(Mutex::new(Vec::new())));
        self.edited.push(Opened {
            turns: Arc::downgrade(&turns),
            place,
            size: file.size,
            runs: file.runs,
        });
        Ok(turns)
    }

    /// Notes that what is open at `place` is no longer a file, or is another one.
    pub(super) fn forget(&mut self, place: Place) {
        self.edited.retain(|file| file.place != place);
    }

    /// Notes that a file has another name, or is in another directory.
    pub(super) fn note_move(&mut self, from: Place, to: Place) {
        for file in self.edited.iter_mut().filter(|file| file.place == from) {
            file.place = to;
        }
    }

    /// Notes that something has been added to the end of a file by its path.
    pub(super) fn note_size(&mut self, place: Place, size: usize, runs: Vec<Run>) {
        if let Some(file) = self.edited.iter_mut().find(|file| file.place == place) {
            (file.size, file.runs) = (size, runs);
        }
    }

    /// Writes over a part of a file, which must be that long.
    fn overwrite(&mut self, runs: &[Run], offset: usize, content: &[u8]) -> Result<(), Error> {
        if content.is_empty() {
            return Ok(());
        }
        let (first, start) = (offset / BLOCK, offset % BLOCK);
        if start == 0 && content.len().is_multiple_of(BLOCK) {
            return self.write_runs(runs, first, content);
        }
        let count = (start + content.len()).div_ceil(BLOCK);
        let mut data = self.read_runs(runs, first, count)?;
        data[start..][..content.len()].copy_from_slice(content);
        self.write_runs(runs, first, &data)
    }

    /// The directory of an open file. Its entry has to be the one that it had.
    fn directory_of(&mut self, opened: &Opened) -> Result<Directory, Error> {
        let directory = Directory::read(self, opened.place.directory)?;
        let first = opened.runs.first().map_or(0, |run| run.first);
        let is_right = |entry: &Entry| {
            entry.position == opened.place.position
                && entry.first_cluster == first
                && entry.size == opened.size
        };
        match directory.entries()?.iter().any(is_right) {
            true => Ok(directory),
            false => Err(Error::Corrupt),
        }
    }

    fn lengthen_opened(
        &mut self,
        opened: &mut Opened,
        content: &[u8],
        time: Option<u64>,
    ) -> Result<(), Error> {
        let mut directory = self.directory_of(opened)?;
        let position = opened.place.position;
        let (size, runs) = (opened.size, &opened.runs);
        opened.runs = self.lengthen(&mut directory, position, size, runs, content, time)?;
        opened.size += content.len();
        Ok(())
    }

    fn shorten_opened(
        &mut self,
        opened: &mut Opened,
        size: usize,
        time: Option<u64>,
    ) -> Result<(), Error> {
        let mut left = size.div_ceil(self.cluster_size()) as u32;
        let (mut kept, mut freed) = (Vec::new(), Vec::new());
        for runs in [&mut kept, &mut freed] {
            let count = opened.runs.len();
            runs.try_reserve_exact(count).map_err(|_| Error::NoMemory)?;
        }
        for run in &opened.runs {
            let count = run.count.min(left);
            left -= count;
            let (first, rest) = (run.first + count, run.count - count);
            kept.extend((count > 0).then_some(Run { count, ..*run }));
            freed.extend((rest > 0).then_some(Run { first, count: rest }));
        }

        let mut directory = self.directory_of(opened)?;
        if count_clusters(&freed) > 0 {
            self.forget_free_count()?;
        }
        let first = opened.runs.first().map_or(0, |run| run.first);
        let first_kept = kept.first().map_or(0, |run| run.first);
        directory.set_content(opened.place.position, first_kept, size, time);
        directory.write(self)?;
        let last = kept.last().map(|run| run.first + run.count - 1);
        (opened.size, opened.runs) = (size, kept);

        // From here on, if something fails, there are only clusters that nobody uses.
        if freed.is_empty() {
            return Ok(());
        }
        self.close_readers(first);
        if let Some(last) = last {
            self.end_at(last)?;
        }
        self.free(&freed)
    }
}
