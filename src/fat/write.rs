//! Creating files and directories, making files longer, replacing them with others of any size,
//! and removing them.
//!
//! The power may be cut at any time. That is why the new content is written first, in free
//! clusters, and only then does the directory point to it, by writing a single block. Until
//! that moment, the old file is still there; afterwards, its clusters are freed. At worst,
//! some clusters are left that nobody uses.
//!
//! When a file is made longer, its new size is what is written last.

use super::{
    ATTRIBUTE_DIRECTORY, ATTRIBUTE_LONG_NAME, ENTRY_SIZE, Entry, Error, FIRST_YEAR,
    MAX_DIRECTORY_SIZE, Release, Run, Volume, edit::Place, join, lowercase, names, parse_entries,
    u32_at,
};
use crate::{
    calendar::{DAY, Date, days_until},
    sd::BLOCK,
};
use alloc::{format, string::String, vec, vec::Vec};

const ATTRIBUTE_ARCHIVE: u8 = 0x20;
const DELETED: u8 = 0xE5;

/// Bits of a table entry that hold the number of a cluster. The others must be kept.
const CLUSTER_BITS: u32 = 0x0FFF_FFFF;
const LAST_CLUSTER: u32 = 0x0FFF_FFFF;
const FREE_CLUSTER: u32 = 0;
/// Clusters of each block of the table.
const TABLE_ENTRIES: u32 = BLOCK as u32 / 4;

/// Number of free clusters, in the block that sums up the file system: unknown.
const UNKNOWN_COUNT: [u8; 4] = [0xFF; 4];

/// Characters of a long name in each entry, and where they are.
const LONG_NAME_PIECE: usize = 13;
const LONG_NAME_OFFSETS: [usize; LONG_NAME_PIECE] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

impl Volume {
    /// Returns `false` if the file already had that content.
    pub(super) fn write_file(
        &mut self,
        path: &str,
        content: &[u8],
        time: Option<u64>,
    ) -> Result<bool, Error> {
        let (mut directory, name, old) = self.find_to_change(path)?;
        // Everything that can fail because of the old file does so before writing anything.
        let old_runs = match &old {
            Some(old) if old.is_directory => return Err(Error::NotAFile),
            Some(old) if self.has_content(old, content)? => return Ok(false),
            Some(old) if old.first_cluster != 0 => {
                self.runs(old.first_cluster, self.cluster_limit as usize)?
            }
            _ => Vec::new(),
        };
        let position = match &old {
            Some(old) => old.position,
            None => directory.insert(self, name)?,
        };

        self.forget_free_count()?;
        let runs = self.write_content(content)?;
        let entry = &mut directory.data[position..][..ENTRY_SIZE];
        set_content(
            entry,
            runs.first().map_or(0, |run| run.first),
            content.len(),
        );
        set_time(entry, time);
        directory.write(self)?;
        self.forget(directory.place(position));
        self.free(&old_runs)?;
        Ok(true)
    }

    pub(super) fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        let (mut directory, _, old) = self.find_to_change(path)?;
        let old = old.ok_or(Error::NotFound)?;
        if old.is_directory {
            return Err(Error::NotAFile);
        }
        let runs = match old.first_cluster {
            0 => Vec::new(),
            first => self.runs(first, self.cluster_limit as usize)?,
        };
        self.forget_free_count()?;
        directory.remove(self, old.position)?;
        self.forget(directory.place(old.position));
        self.free(&runs)
    }

    pub(super) fn remove_directory(&mut self, path: &str) -> Result<(), Error> {
        let (mut directory, _, old) = self.find_to_change(path)?;
        let old = old.ok_or(Error::NotFound)?;
        if !old.is_directory {
            return Err(Error::NotADirectory);
        }
        if !self.entries(old.first_cluster)?.is_empty() {
            return Err(Error::NotEmpty);
        }
        let runs = self.runs(old.first_cluster, self.cluster_limit as usize)?;
        self.forget_free_count()?;
        directory.remove(self, old.position)?;
        self.free(&runs)
    }

    /// See `fat::remove_name`.
    pub(super) fn remove_name(&mut self, path: &str) -> Result<(), Error> {
        let (mut directory, _, old) = self.find_to_change(path)?;
        directory.remove(self, old.ok_or(Error::NotFound)?.position)
    }

    /// First the new name is written, and then the old one is removed: at no time is it without
    /// a name.
    pub(super) fn rename(&mut self, from: &str, to: &str, can_replace: bool) -> Result<(), Error> {
        // A directory cannot be moved inside itself.
        let (from_names, to_names) = (names(from), names(to));
        if from_names.zip(to_names).all(|(from, to)| from == to)
            && names(to).count() > names(from).count()
        {
            return Err(Error::BadName);
        }
        let (mut source, _, old) = self.find_to_change(from)?;
        let old = old.ok_or(Error::NotFound)?;
        let (mut target, name, existing) = self.find_to_change(to)?;
        let is_same_directory = source.first_cluster() == target.first_cluster();
        // Only the capital letters change.
        let is_itself = is_same_directory
            && existing
                .as_ref()
                .is_some_and(|existing| existing.position == old.position);
        let existing = existing.filter(|_| !is_itself);
        let mut replaced = Vec::new();
        if let Some(existing) = &existing {
            if !can_replace || existing.is_directory || old.is_directory {
                return Err(Error::Exists);
            }
            if existing.first_cluster != 0 {
                replaced = self.runs(existing.first_cluster, self.cluster_limit as usize)?;
            }
        } else if !is_name(name) {
            return Err(Error::BadName);
        }

        // Everything but the name: attributes, dates, where it is and size.
        let mut raw = [0; ENTRY_SIZE];
        raw.copy_from_slice(&source.data[old.position..][..ENTRY_SIZE]);
        let position = match &existing {
            Some(existing) => existing.position,
            None => target.insert(self, name)?,
        };
        let entry = &mut target.data[position..][..ENTRY_SIZE];
        entry[11] = raw[11];
        entry[13..].copy_from_slice(&raw[13..]);
        target.write(self)?;
        self.forget(target.place(position));
        self.note_move(source.place(old.position), target.place(position));
        if old.is_directory && !is_same_directory {
            self.set_parent(old.first_cluster, target.first_cluster())?;
        }
        if is_same_directory {
            source = target;
        }
        source.old.clone_from(&source.data);
        source.remove(self, old.position)?;
        if !replaced.is_empty() {
            self.forget_free_count()?;
            self.free(&replaced)?;
        }
        Ok(())
    }

    /// Changes the directory that contains another one, as noted in its second entry.
    fn set_parent(&mut self, directory: u32, parent: u32) -> Result<(), Error> {
        let runs = self.runs(directory, 1)?;
        let mut data = self.read_runs(&runs, 0, 1)?;
        let entry = &mut data[ENTRY_SIZE..][..ENTRY_SIZE];
        if !entry.starts_with(b".. ") {
            return Err(Error::Corrupt);
        }
        let parent = if parent == self.root { 0 } else { parent };
        set_content(entry, parent, 0);
        self.write_runs(&runs, 0, &data)
    }

    /// See `fat::usage`.
    pub(super) fn usage(&mut self) -> Result<(u64, u64), Error> {
        const BLOCKS: u32 = 64;
        const ENTRIES: u32 = BLOCKS * BLOCK as u32 / 4;
        let mut free = 0;
        let mut table = vec![0; BLOCKS as usize * BLOCK];
        for start in (0..self.cluster_limit).step_by(ENTRIES as usize) {
            let entries = ENTRIES.min(self.cluster_limit - start) as usize;
            let part = &mut table[..(entries * 4).next_multiple_of(BLOCK)];
            self.card
                .read(self.table_start + start / (BLOCK as u32 / 4), part)?;
            let part = part.as_chunks::<4>().0.iter().take(entries);
            let is_free = |entry: &&[u8; 4]| u32::from_le_bytes(**entry) & CLUSTER_BITS == 0;
            free += part.filter(is_free).count() as u64;
        }
        let size = self.cluster_size() as u64;
        Ok((u64::from(self.cluster_limit - 2) * size, free * size))
    }

    /// Those that read the file that starts at a cluster cannot go on: a part of it, at least, is going to
    /// be for others.
    pub(super) fn close_readers(&self, first: u32) {
        let files = self.open_files.iter();
        for (_, is_gone) in files.filter(|(start, _)| *start == first) {
            if let Some(is_gone) = is_gone.upgrade() {
                is_gone.store(true, Release);
            }
        }
    }

    /// Frees clusters that no directory must lead to any more: all those of a file, or the last ones.
    pub(super) fn free(&mut self, runs: &[Run]) -> Result<(), Error> {
        if let Some(run) = runs.first() {
            self.close_readers(run.first);
        }
        let is_freed = |run: &Run| {
            let end = run.first + run.count;
            runs.iter()
                .any(|freed| freed.first < end && run.first < freed.first + freed.count)
        };
        if self.long_file.iter().any(is_freed) {
            self.long_file = Vec::new();
        }
        let first = runs.iter().map(|run| run.first).min();
        self.first_free = self.first_free.min(first.unwrap_or(u32::MAX));
        self.set_clusters(runs.iter().flat_map(Run::clusters), |_| FREE_CLUSTER)
    }

    /// Adds `content` to the end of a file.
    pub(super) fn append_file(
        &mut self,
        path: &str,
        content: &[u8],
        time: Option<u64>,
    ) -> Result<(), Error> {
        let (mut directory, _, old) = self.find_to_change(path)?;
        let old = old.ok_or(Error::NotFound)?;
        if content.is_empty() {
            return Ok(());
        }
        let file = self.open_entry(&old)?;
        let (position, size) = (old.position, old.size);
        let runs = self.lengthen(&mut directory, position, size, &file.runs, content, time)?;
        self.note_size(directory.place(position), size + content.len(), runs);
        Ok(())
    }

    /// Adds `content` to the end of the file whose entry is at `position`. Returns where all of it is.
    pub(super) fn lengthen(
        &mut self,
        directory: &mut Directory,
        position: usize,
        old_size: usize,
        runs: &[Run],
        content: &[u8],
        time: Option<u64>,
    ) -> Result<Vec<Run>, Error> {
        let size = old_size + content.len();
        if u32::try_from(size).is_err() {
            return Err(Error::Full);
        }
        // If the power was cut, there may be clusters after the end: they are not used.
        let room = self.blocks(runs) * BLOCK - old_size;
        let (here, beyond) = content.split_at(content.len().min(room));

        if !here.is_empty() {
            let first = old_size / BLOCK;
            let start = old_size % BLOCK;
            let count = (start + here.len()).div_ceil(BLOCK);
            let mut data = self.read_runs(runs, first, count)?;
            data[start..start + here.len()].copy_from_slice(here);
            self.write_runs(runs, first, &data)?;
        }
        let mut new = Vec::new();
        if !beyond.is_empty() {
            self.forget_free_count()?;
            let last = runs.last().map(|run| run.first + run.count - 1);
            new = self.write_after(last, beyond)?;
        }
        let all = join(runs, &new)?;
        let first_cluster = all.first().ok_or(Error::Corrupt)?.first;
        directory.set_content(position, first_cluster, size, time);
        directory.write(self)?;
        if !new.is_empty() {
            self.remember(&all);
        }
        Ok(all)
    }

    /// Returns `false` if there already was a directory with that name.
    pub(super) fn create_directory(&mut self, path: &str) -> Result<bool, Error> {
        let (mut directory, name, old) = self.find_to_change(path)?;
        match old {
            Some(old) if old.is_directory => return Ok(false),
            Some(_) => return Err(Error::NotADirectory),
            None => {}
        }
        let position = directory.insert(self, name)?;

        self.forget_free_count()?;
        let runs = self.find_free(1)?;
        let cluster = runs.first().ok_or(Error::Full)?.first;
        // The first two entries lead to the directory itself and to the one it is in. The
        // root is always 0 there.
        let parent = directory.runs.first().ok_or(Error::Corrupt)?.first;
        let parent = if parent == self.root { 0 } else { parent };
        let mut data = vec![0; self.cluster_size()];
        let entries = data.as_chunks_mut::<ENTRY_SIZE>().0;
        for (entry, (name, cluster)) in entries.iter_mut().zip([(".", cluster), ("..", parent)]) {
            entry[..11].copy_from_slice(&pack(name, ""));
            entry[11] = ATTRIBUTE_DIRECTORY;
            set_content(entry, cluster, 0);
            set_time(entry, None);
        }
        self.write_runs(&runs, 0, &data)?;
        self.link(&runs)?;

        let entry = &mut directory.data[position..][..ENTRY_SIZE];
        entry[11] = ATTRIBUTE_DIRECTORY;
        set_content(entry, cluster, 0);
        set_time(entry, None);
        directory.write(self)?;
        Ok(true)
    }

    /// Finds what is going to be created or changed: the directory it is in, its name and, if
    /// it already exists, its entry.
    pub(super) fn find_to_change<'a>(
        &mut self,
        path: &'a str,
    ) -> Result<(Directory, &'a str, Option<Entry>), Error> {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if !self.is_mirrored {
            return Err(Error::NotWritable);
        }
        let parent = self.find(parent)?;
        if !parent.is_directory {
            return Err(Error::NotADirectory);
        }
        let directory = Directory::read(self, parent.first_cluster)?;
        let old = parse_entries(&directory.data)?
            .into_iter()
            .find(|entry| lowercase(&entry.name) == lowercase(name));
        // One created by another system may have any name.
        if old.is_none() && !is_name(name) {
            return Err(Error::BadName);
        }
        Ok((directory, name, old))
    }

    fn has_content(&mut self, entry: &Entry, content: &[u8]) -> Result<bool, Error> {
        if entry.size != content.len() {
            return Ok(false);
        }
        let file = self.open_entry(entry)?;
        Ok(self.read_file(&file, 0, file.size)? == content)
    }

    /// Writes the content in free clusters and links them together.
    fn write_content(&mut self, content: &[u8]) -> Result<Vec<Run>, Error> {
        self.write_after(None, content)
    }

    /// The same, and leads the cluster `last`, where a file ended, to them.
    fn write_after(&mut self, last: Option<u32>, content: &[u8]) -> Result<Vec<Run>, Error> {
        let runs = self.find_free(content.len().div_ceil(self.cluster_size()))?;
        let mut padded = Vec::new();
        padded
            .try_reserve_exact(content.len().next_multiple_of(BLOCK))
            .map_err(|_| Error::NoMemory)?;
        padded.extend_from_slice(content);
        padded.resize(content.len().next_multiple_of(BLOCK), 0);

        self.write_runs(&runs, 0, &padded)?;
        let block = |cluster: u32| cluster / TABLE_ENTRIES;
        let mut ends = runs
            .iter()
            .flat_map(|run| [run.first, run.first + run.count - 1]);
        match last.zip(runs.first()) {
            // It is all in one block of the table, which is written at once.
            Some((last, _)) if ends.all(|cluster| block(cluster) == block(last)) => {
                let last = Run {
                    first: last,
                    count: 1,
                };
                self.link(&join(&[last], &runs)?)?;
            }
            Some((last, next)) => {
                // Until they are linked, nothing leads to them.
                self.link(&runs)?;
                self.set_clusters([last].into_iter(), |_| next.first)?;
            }
            None => self.link(&runs)?,
        }
        Ok(runs)
    }

    /// Writes whole blocks, skipping the first `skip`.
    pub(super) fn write_runs(
        &mut self,
        runs: &[Run],
        skip: usize,
        data: &[u8],
    ) -> Result<(), Error> {
        let mut rest = data;
        for (first, count) in self.extents(runs, skip, data.len() / BLOCK) {
            let (part, after) = rest.split_at(count * BLOCK);
            self.write_checked(first, part)?;
            rest = after;
        }
        Ok(())
    }

    /// Finds `count` free clusters, all of them as close to the beginning as possible.
    fn find_free(&mut self, count: usize) -> Result<Vec<Run>, Error> {
        const BLOCKS: u32 = 64;
        const ENTRIES: u32 = BLOCKS * BLOCK as u32 / 4;
        let mut runs: Vec<Run> = Vec::new();
        let mut missing = count;
        let mut table = vec![0; BLOCKS as usize * BLOCK];
        let start = self.first_free / ENTRIES * ENTRIES;
        for start in (start..self.cluster_limit).step_by(ENTRIES as usize) {
            if missing == 0 {
                break;
            }
            let entries = ENTRIES.min(self.cluster_limit - start);
            let part = &mut table[..(entries as usize * 4).next_multiple_of(BLOCK)];
            let first = self.table_start + start / (BLOCK as u32 / 4);
            self.card.read(first, part)?;
            for cluster in start.max(self.first_free)..start + entries {
                let entry = u32_at(part, (cluster - start) as usize * 4);
                if missing == 0 {
                    break;
                }
                if entry & CLUSTER_BITS != FREE_CLUSTER {
                    continue;
                }
                missing -= 1;
                match runs.last_mut() {
                    Some(run) if run.first + run.count == cluster => run.count += 1,
                    _ => {
                        runs.try_reserve(1).map_err(|_| Error::NoMemory)?;
                        runs.push(Run {
                            first: cluster,
                            count: 1,
                        });
                    }
                }
            }
        }
        // They may not be used in the end, but there is none before them.
        if let Some(run) = runs.first() {
            self.first_free = run.first;
        }
        if missing == 0 {
            Ok(runs)
        } else {
            Err(Error::Full)
        }
    }

    /// Makes a cluster the last one of its file.
    pub(super) fn end_at(&mut self, cluster: u32) -> Result<(), Error> {
        self.set_clusters([cluster].into_iter(), |_| LAST_CLUSTER)
    }

    /// Makes each cluster point to the next one.
    fn link(&mut self, runs: &[Run]) -> Result<(), Error> {
        let mut next = runs.iter().flat_map(Run::clusters).skip(1);
        self.set_clusters(runs.iter().flat_map(Run::clusters), |_| {
            next.next().unwrap_or(LAST_CLUSTER)
        })
    }

    /// Changes the table entries of some clusters, in all the copies of the table.
    fn set_clusters(
        &mut self,
        clusters: impl Iterator<Item = u32>,
        mut value: impl FnMut(u32) -> u32,
    ) -> Result<(), Error> {
        let mut clusters = clusters.peekable();
        // The same block is needed for many clusters in a row.
        while let Some(&first) = clusters.peek() {
            let number = first / TABLE_ENTRIES;
            let mut block = [0; BLOCK];
            self.card.read(self.table_start + number, &mut block)?;
            while let Some(cluster) = clusters.next_if(|cluster| cluster / TABLE_ENTRIES == number)
            {
                let entry = &mut block[(cluster % TABLE_ENTRIES) as usize * 4..][..4];
                let kept = u32_at(entry, 0) & !CLUSTER_BITS;
                entry.copy_from_slice(&(kept | value(cluster)).to_le_bytes());
            }
            self.table_block_number = None;
            for copy in 0..self.tables {
                let start = self.table_start + copy * self.table_size;
                self.write_checked(start + number, &block)?;
            }
        }
        Ok(())
    }

    /// Notes that the number of free clusters is not known. Computers count them again.
    pub(super) fn forget_free_count(&mut self) -> Result<(), Error> {
        let Some(number) = self.summary else {
            return Ok(());
        };
        let mut block = [0; BLOCK];
        self.card.read(number, &mut block)?;
        let is_summary = block.starts_with(b"RRaA") && &block[484..488] == b"rrAa";
        if is_summary && block[488..492] != UNKNOWN_COUNT {
            block[488..492].copy_from_slice(&UNKNOWN_COUNT);
            self.write_checked(number, &block)?;
        }
        Ok(())
    }

    fn write_checked(&mut self, first: u32, data: &[u8]) -> Result<(), Error> {
        self.card.write(first, data)?;
        let mut written = Vec::new();
        written
            .try_reserve_exact(data.len())
            .map_err(|_| Error::NoMemory)?;
        written.resize(data.len(), 0);
        self.card.read(first, &mut written)?;
        (written == data).then_some(()).ok_or(Error::NotWritten)
    }
}

impl Run {
    fn clusters(&self) -> impl Iterator<Item = u32> + use<> {
        self.first..self.first + self.count
    }
}

/// Content of a directory, to change it.
pub(super) struct Directory {
    runs: Vec<Run>,
    /// As it is on the card.
    old: Vec<u8>,
    data: Vec<u8>,
}

impl Directory {
    pub(super) fn read(volume: &mut Volume, first_cluster: u32) -> Result<Self, Error> {
        let max = MAX_DIRECTORY_SIZE.div_ceil(volume.cluster_size());
        let runs = volume.runs(first_cluster, max)?;
        let data = volume.read_runs(&runs, 0, volume.blocks(&runs))?;
        Ok(Self {
            runs,
            old: data.clone(),
            data,
        })
    }

    fn first_cluster(&self) -> u32 {
        self.runs.first().map_or(0, |run| run.first)
    }

    pub(super) fn place(&self, position: usize) -> Place {
        let directory = self.first_cluster();
        Place {
            directory,
            position,
        }
    }

    pub(super) fn entries(&self) -> Result<Vec<Entry>, Error> {
        parse_entries(&self.data)
    }

    /// Changes where the content of a file is and its size and, if it is known, its date.
    pub(super) fn set_content(
        &mut self,
        position: usize,
        first_cluster: u32,
        size: usize,
        time: Option<u64>,
    ) {
        let entry = &mut self.data[position..][..ENTRY_SIZE];
        set_content(entry, first_cluster, size);
        if time.is_some() {
            set_time(entry, time);
        }
    }

    /// Adds an entry for a file that did not exist, without content yet. Returns its
    /// position.
    fn insert(&mut self, volume: &mut Volume, name: &str) -> Result<usize, Error> {
        let entries = new_entries(name, &self.data)?;
        let start = match self.find_space(entries.len()) {
            Some(start) => start,
            None => {
                self.grow(volume)?;
                self.find_space(entries.len()).ok_or(Error::Full)?
            }
        };
        let end = start + entries.len() * ENTRY_SIZE;
        // What comes after the last entry may be anything, and now it would be seen.
        if end > self::end(&self.data) && end < self.data.len() {
            self.data[end] = 0;
        }
        self.data[start..end].copy_from_slice(entries.as_flattened());
        Ok(end - ENTRY_SIZE)
    }

    /// Finds a place for `count` entries in a row.
    fn find_space(&self, count: usize) -> Option<usize> {
        let end = end(&self.data) / ENTRY_SIZE;
        let entries = self.data.as_chunks::<ENTRY_SIZE>().0;
        let is_free = |index: usize| index >= end || entries[index][0] == DELETED;
        let mut starts = 0..(entries.len() + 1).saturating_sub(count);
        let start = starts.find(|&start| (start..start + count).all(is_free))?;
        Some(start * ENTRY_SIZE)
    }

    /// Adds enough empty clusters for any name.
    fn grow(&mut self, volume: &mut Volume) -> Result<(), Error> {
        const MAX_ENTRIES: usize = 21;
        let size = (MAX_ENTRIES * ENTRY_SIZE).next_multiple_of(volume.cluster_size());
        if self.data.len() + size > MAX_DIRECTORY_SIZE {
            return Err(Error::Full);
        }
        volume.forget_free_count()?;
        let new = volume.write_content(&vec![0; size])?;
        // From here on they are part of the directory. They are empty: nothing changes.
        let last = self.runs.last().map(|run| run.first + run.count - 1);
        let (last, next) = last.zip(new.first()).ok_or(Error::Corrupt)?;
        volume.set_clusters([last].into_iter(), |_| next.first)?;
        self.runs.extend(new);
        self.old.resize(self.old.len() + size, 0);
        self.data.resize(self.data.len() + size, 0);
        Ok(())
    }

    /// Writes the blocks that have changed. A new name may take up more than one: the order is
    /// such that it is not seen until it is complete.
    pub(super) fn write(&mut self, volume: &mut Volume) -> Result<(), Error> {
        let old = self.old.as_chunks::<BLOCK>().0;
        // What comes after the block with the last entry is not seen until that one changes.
        // In the blocks before it, the entry of the file goes after the pieces of its name.
        let last = end(&self.old) / BLOCK;
        let hidden = last + 1..old.len();
        self.write_blocks(volume, hidden.chain(0..old.len().min(last + 1)))
    }

    /// Removes the file whose entry is at `position`, with the pieces of its name.
    fn remove(&mut self, volume: &mut Volume, position: usize) -> Result<(), Error> {
        let entries = self.data.as_chunks_mut::<ENTRY_SIZE>().0;
        let index = position / ENTRY_SIZE;
        let checksum = super::checksum(&entries[index]);
        entries[index][0] = DELETED;
        for entry in entries[..index].iter_mut().rev() {
            let is_piece = entry[0] != DELETED && entry[11] == ATTRIBUTE_LONG_NAME;
            if !is_piece || entry[13] != checksum {
                break;
            }
            entry[0] = DELETED;
        }
        // The entry goes before the pieces: without them, the file would have another name.
        self.write_blocks(volume, (0..self.data.len() / BLOCK).rev())
    }

    /// Writes the blocks that have changed, in the given order.
    fn write_blocks(
        &self,
        volume: &mut Volume,
        order: impl Iterator<Item = usize>,
    ) -> Result<(), Error> {
        let old = self.old.as_chunks::<BLOCK>().0;
        for (index, block) in order.map(|index| (index, &self.data[index * BLOCK..][..BLOCK])) {
            if *block == old[index] {
                continue;
            }
            let extent = volume.extents(&self.runs, index, 1).next();
            let (number, _) = extent.ok_or(Error::Corrupt)?;
            volume.write_checked(number, block)?;
        }
        Ok(())
    }
}

/// Position after the last entry of a directory.
fn end(directory: &[u8]) -> usize {
    let entries = directory.as_chunks::<ENTRY_SIZE>().0;
    let count = entries.iter().take_while(|entry| entry[0] != 0).count();
    count * ENTRY_SIZE
}

/// Whether the file system allows it for something new. In particular, a name cannot lead to
/// another directory.
fn is_name(name: &str) -> bool {
    let is_valid = |letter: char| !letter.is_control() && !"\"*/:<>?\\|".contains(letter);
    (1..=255).contains(&name.encode_utf16().count())
        && name.chars().all(is_valid)
        && !name.starts_with(' ')
        // Neither "." nor "..".
        && !name.ends_with(['.', ' '])
}

/// Characters that a short name can have without problems in any system.
fn is_simple(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-_".contains(&byte)
}

/// Entries for a new name: the pieces of the long name, if needed, and the file itself.
fn new_entries(name: &str, directory: &[u8]) -> Result<Vec<[u8; ENTRY_SIZE]>, Error> {
    let raws = directory.as_chunks::<ENTRY_SIZE>().0;
    let is_used = |short: &[u8; 11]| {
        let mut entries = raws.iter().take_while(|raw| raw[0] != 0);
        entries.any(|raw| raw[11] != ATTRIBUTE_LONG_NAME && raw[..11] == *short)
    };
    let mut entry = [0; ENTRY_SIZE];
    entry[11] = ATTRIBUTE_ARCHIVE;

    if let Some((short, case)) = short_name(name)
        && !is_used(&short)
    {
        entry[..11].copy_from_slice(&short);
        entry[12] = case;
        return Ok(vec![entry]);
    }

    let short = (1..100_000)
        .map(|number| numbered_name(name, number))
        .find(|short| !is_used(short))
        .ok_or(Error::Full)?;
    entry[..11].copy_from_slice(&short);
    let checksum = super::checksum(&entry);

    // They go from last to first, and the last one has a mark.
    let mut units: Vec<u16> = name.encode_utf16().collect();
    if !units.len().is_multiple_of(LONG_NAME_PIECE) {
        units.push(0);
        units.resize(units.len().next_multiple_of(LONG_NAME_PIECE), 0xFFFF);
    }
    let pieces = units.as_chunks::<LONG_NAME_PIECE>().0;
    let mut entries = Vec::new();
    for (index, piece) in pieces.iter().enumerate().rev() {
        let mut raw = [0; ENTRY_SIZE];
        let mark = if index + 1 == pieces.len() { 0x40 } else { 0 };
        raw[0] = (index as u8 + 1) | mark;
        raw[11] = ATTRIBUTE_LONG_NAME;
        raw[13] = checksum;
        for (unit, offset) in piece.iter().zip(LONG_NAME_OFFSETS) {
            raw[offset..offset + 2].copy_from_slice(&unit.to_le_bytes());
        }
        entries.push(raw);
    }
    entries.push(entry);
    Ok(entries)
}

/// Short name, and the bits that tell which part is in lowercase, if the name does not need
/// anything else.
fn short_name(name: &str) -> Option<([u8; 11], u8)> {
    let (base, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    if base.is_empty() {
        return None; // such as `.hidden`
    }
    let mut case = 0;
    for (part, max, lowercase) in [(base, 8, 0x08), (extension, 3, 0x10)] {
        let has = |test: fn(&u8) -> bool| part.as_bytes().iter().any(test);
        let is_mixed = has(u8::is_ascii_lowercase) && has(u8::is_ascii_uppercase);
        if part.len() > max || !part.bytes().all(is_simple) || is_mixed {
            return None;
        }
        if has(u8::is_ascii_lowercase) {
            case |= lowercase;
        }
    }
    Some((pack(base, extension), case))
}

/// Short name for a long one, such as `LONGNA~1.ELF`.
fn numbered_name(name: &str, number: u32) -> [u8; 11] {
    let (base, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let number = format!("~{number}");
    let simple = |part: &str| -> String {
        let letters = part.chars().filter(|letter| !". ".contains(*letter));
        let simple = letters.map(|letter| match u8::try_from(letter) {
            Ok(byte) if is_simple(byte) => letter,
            _ => '_',
        });
        simple.collect()
    };
    let (base, extension) = (simple(base), simple(extension));
    let base = &base[..base.len().min(8 - number.len())];
    pack(
        &format!("{base}{number}"),
        &extension[..extension.len().min(3)],
    )
}

fn pack(base: &str, extension: &str) -> [u8; 11] {
    let mut short = [b' '; 11];
    short[..base.len()].copy_from_slice(base.as_bytes());
    short[8..8 + extension.len()].copy_from_slice(extension.as_bytes());
    short.make_ascii_uppercase();
    short
}

fn set_content(entry: &mut [u8], first_cluster: u32, size: usize) {
    let [a, b, c, d] = first_cluster.to_le_bytes();
    entry[26..28].copy_from_slice(&[a, b]);
    entry[20..22].copy_from_slice(&[c, d]);
    entry[28..32].copy_from_slice(&(size as u32).to_le_bytes());
}

/// Sets when it was modified, in seconds since 1970 and local time.
fn set_time(entry: &mut [u8], time: Option<u64>) {
    let time = time.unwrap_or_default();
    let time = Date::new(time.max(days_until(FIRST_YEAR, 1) * DAY));
    let date = (time.year - FIRST_YEAR) << 9 | time.month << 5 | time.day;
    let time = time.hour << 11 | time.minute << 5 | (time.second / 2);
    entry[22..24].copy_from_slice(&(time as u16).to_le_bytes());
    entry[24..26].copy_from_slice(&(date as u16).to_le_bytes());
}
