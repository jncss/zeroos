//! FAT32 file system.
//!
//! `replace` keeps the size of the file and never touches the structure of the file system.
//! The other ways to write can create files and change their size.

mod edit;
mod write;

pub use edit::{Access, Edited, edit};

use crate::{
    calendar::Date,
    lock::Mutex,
    sched,
    sd::{self, BLOCK},
};
use alloc::{
    format,
    string::String,
    sync::{Arc, Weak},
    vec::Vec,
};
use core::{
    fmt,
    sync::atomic::{
        AtomicBool, AtomicUsize,
        Ordering::{Acquire, Relaxed, Release},
    },
};

/// Maximum size of a directory according to the specification: 65536 entries.
const MAX_DIRECTORY_SIZE: usize = 65536 * ENTRY_SIZE;
const ENTRY_SIZE: usize = 32;
/// Directories inside others that are removed at once.
const MAX_DEPTH: usize = 16;
/// Dates start here.
const FIRST_YEAR: u64 = 1980;

const ATTRIBUTE_VOLUME_LABEL: u8 = 0x08;
const ATTRIBUTE_DIRECTORY: u8 = 0x10;
const ATTRIBUTE_LONG_NAME: u8 = 0x0F;

static VOLUME: Mutex<Option<Volume>> = Mutex::new(None);
/// How many tasks are waiting for it.
static WAITING: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Card(sd::Error),
    NotMounted,
    NotFat32,
    Corrupt,
    NotFound,
    NotAFile,
    NotADirectory,
    NoMemory,
    DifferentSize,
    NotWritten,
    NotWritable,
    BadName,
    Full,
    NotEmpty,
    Exists,
    BeyondEnd,
}

impl From<sd::Error> for Error {
    fn from(error: sd::Error) -> Self {
        Error::Card(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::Card(error) => return error.fmt(f),
            Error::NotMounted => "the card is not mounted",
            Error::NotFat32 => "there is no FAT32 partition",
            Error::Corrupt => "the file system is damaged",
            Error::NotFound => "not found",
            Error::NotAFile => "it is not a file",
            Error::NotADirectory => "it is not a directory",
            Error::NoMemory => "not enough memory",
            Error::DifferentSize => "the new content does not have the same size",
            Error::NotWritten => "the card does not keep what is written",
            Error::NotWritable => "this file system cannot be written",
            Error::BadName => "the name is not valid",
            Error::Full => "there is no space left",
            Error::NotEmpty => "the directory is not empty",
            Error::Exists => "there is already something with that name",
            Error::BeyondEnd => "it is after the end of the file",
        })
    }
}

pub struct Entry {
    pub name: String,
    pub is_directory: bool,
    pub size: usize,
    /// When it was modified, in local time, if it is known.
    pub date: Option<Date>,
    first_cluster: u32,
    /// Where it is in its directory, in bytes.
    position: usize,
}

impl Entry {
    /// Whether it is the same directory with another name, which is only possible if the power was cut while it was
    /// being renamed.
    pub fn is_same(&self, other: &Entry) -> bool {
        self.is_directory && other.is_directory && self.first_cluster == other.first_cluster
    }
}

struct Volume {
    card: sd::Card,
    /// First block of the allocation table.
    table_start: u32,
    /// How many copies of the table there are, one after another, and their size in blocks.
    tables: u32,
    table_size: u32,
    /// Whether all the copies must be the same.
    is_mirrored: bool,
    /// Block with the number of free clusters, if there is one.
    summary: Option<u32>,
    /// Block where cluster 2, the first one, starts.
    data_start: u32,
    blocks_per_cluster: u32,
    /// First cluster number that no longer exists.
    cluster_limit: u32,
    root: u32,
    /// Last block read from the table, and which one it is.
    table_block: [u8; BLOCK],
    table_block_number: Option<u32>,
    /// First cluster of each open file, and its `is_gone`.
    open_files: Vec<(u32, Weak<AtomicBool>)>,
    /// Those open to change them.
    edited: Vec<edit::Opened>,
    /// Where the last long file used is: those that are read or written in pieces are opened for
    /// each of them, and following the whole chain every time would take longer and longer.
    long_file: Vec<Run>,
    /// All the clusters before this one are in use.
    first_free: u32,
}

/// Open file: where its content is.
pub struct File {
    pub size: usize,
    runs: Vec<Run>,
    /// It has been replaced or removed: what is there now may belong to any other file.
    is_gone: Arc<AtomicBool>,
}

/// Consecutive clusters: they are read all at once.
#[derive(Clone, Copy)]
struct Run {
    first: u32,
    count: u32,
}

/// Opens the first FAT32 partition of the card.
pub fn mount(card: sd::Card) -> Result<(), Error> {
    let volume = Volume::open(card)?;
    VOLUME.with(|mounted| *mounted = Some(volume));
    Ok(())
}

/// Names that make up a path, all in lowercase. Two paths with the same ones are the same.
pub fn names(path: &str) -> impl Iterator<Item = String> {
    let names = path.split('/').filter(|name| !name.is_empty());
    names.map(lowercase)
}

/// Content of a directory. Paths are separated by `/`, always start at the root and are not
/// case-sensitive.
pub fn list(path: &str) -> Result<Vec<Entry>, Error> {
    with_volume(|volume| {
        let directory = volume.find(path)?;
        if !directory.is_directory {
            return Err(Error::NotADirectory);
        }
        volume.entries(directory.first_cluster)
    })
}

/// What a file or directory is.
pub fn info(path: &str) -> Result<Entry, Error> {
    with_volume(|volume| volume.find(path))
}

/// Reads a whole file.
pub fn read(path: &str) -> Result<Vec<u8>, Error> {
    with_volume(|volume| {
        let file = volume.open_file(path)?;
        volume.read_file(&file, 0, file.size)
    })
}

/// Replaces the content of a file with another one of the same size, and checks it. Only the
/// blocks that change are written, in order.
pub fn replace(path: &str, content: &[u8]) -> Result<(), Error> {
    with_volume(|volume| {
        let file = volume.open_file(path)?;
        volume.replace_file(&file, content)
    })
}

/// Creates a file, or replaces it with another one of any size. If the power is cut, there
/// will be either the old file or the new one, whole. `time` is the date it will have, in
/// seconds since 1970 and local time. Returns `false` if it already had that content.
///
/// If somebody has the old file open, they cannot read it any more.
pub fn write(path: &str, content: &[u8], time: Option<u64>) -> Result<bool, Error> {
    with_volume(|volume| volume.write_file(path, content, time))
}

/// Adds `content` to the end of a file. If the power is cut, the file will be as it was or have
/// it whole. `time` is as in `write`; if it is not known, the date does not change.
pub fn append(path: &str, content: &[u8], time: Option<u64>) -> Result<(), Error> {
    with_volume(|volume| volume.append_file(path, content, time))
}

/// Removes a file. If the power is cut, it may still be there.
pub fn remove(path: &str) -> Result<(), Error> {
    with_volume(|volume| volume.remove_file(path))
}

/// Removes a directory, which must be empty.
pub fn remove_directory(path: &str) -> Result<(), Error> {
    with_volume(|volume| volume.remove_directory(path))
}

/// Removes a file, or a directory with everything it has.
pub fn remove_all(path: &str) -> Result<(), Error> {
    remove_tree(path, MAX_DEPTH)
}

fn remove_tree(path: &str, depth: usize) -> Result<(), Error> {
    let entries = match list(path) {
        Err(Error::NotADirectory) => return remove(path),
        result => result?,
    };
    let depth = depth.checked_sub(1).ok_or(Error::NotEmpty)?;
    for entry in entries {
        remove_tree(&format!("{path}/{}", entry.name), depth)?;
    }
    remove_directory(path)
}

/// Changes the name of a file or a directory, or moves it. If `to` is a file that already exists,
/// it is replaced only if `can_replace`. If the power is cut, it may be left with both names.
pub fn rename(from: &str, to: &str, can_replace: bool) -> Result<(), Error> {
    with_volume(|volume| volume.rename(from, to, can_replace))
}

/// Removes one of the two names of a directory: see `Entry::is_same`. What it has stays with the other one.
pub fn remove_name(path: &str) -> Result<(), Error> {
    with_volume(|volume| volume.remove_name(path))
}

/// Bytes of the file system, and how many are free. It takes a moment: it has to be counted.
pub fn usage() -> Result<(u64, u64), Error> {
    with_volume(Volume::usage)
}

/// Creates a directory. Returns `false` if it already existed.
pub fn create_directory(path: &str) -> Result<bool, Error> {
    with_volume(|volume| volume.create_directory(path))
}

/// Opens a file to read it in chunks.
pub fn open(path: &str) -> Result<File, Error> {
    with_volume(|volume| {
        let file = volume.open_file(path)?;
        if let Some(run) = file.runs.first() {
            let files = &mut volume.open_files;
            files.retain(|(_, is_gone)| is_gone.strong_count() > 0);
            files.try_reserve(1).map_err(|_| Error::NoMemory)?;
            files.push((run.first, Arc::downgrade(&file.is_gone)));
        }
        Ok(file)
    })
}

/// Blocks of the card where a file is, in order. It is only true until somebody replaces it.
pub fn blocks(path: &str) -> Result<Vec<u32>, Error> {
    with_volume(|volume| {
        let file = volume.open_file(path)?;
        let extents = volume.extents(&file.runs, 0, file.size.div_ceil(BLOCK));
        Ok(extents
            .flat_map(|(first, count)| first..first + count as u32)
            .collect())
    })
}

impl File {
    /// Reads `size` bytes from position `offset`, or fewer if the file ends
    /// before that.
    pub fn read(&self, offset: usize, size: usize) -> Result<Vec<u8>, Error> {
        with_volume(|volume| match self.is_gone.load(Acquire) {
            true => Err(Error::NotFound),
            false => volume.read_file(self, offset, size),
        })
    }
}

fn with_volume<R>(f: impl FnOnce(&mut Volume) -> Result<R, Error>) -> Result<R, Error> {
    /// More than a tick, which is what those who are waiting take to notice that it is free.
    const TURN_MS: u64 = 15;
    // Otherwise, a program that uses the card endlessly would hardly leave it to anybody else.
    if WAITING.load(Relaxed) > 0 {
        sched::sleep_ms(TURN_MS);
    }
    WAITING.fetch_add(1, Relaxed);
    VOLUME.with(|mounted| {
        WAITING.fetch_sub(1, Relaxed);
        f(mounted.as_mut().ok_or(Error::NotMounted)?)
    })
}

impl Volume {
    fn open(mut card: sd::Card) -> Result<Self, Error> {
        let mut block = [0; BLOCK];
        card.read(0, &mut block)?;
        if block[510..] != [0x55, 0xAA] {
            return Err(Error::NotFat32);
        }
        // It may be an MBR partition table or, if there is none, already the FAT32 one.
        let mut start = 0;
        if &block[82..90] != b"FAT32   " {
            start = block[446..510]
                .as_chunks::<16>()
                .0
                .iter()
                .find(|partition| matches!(partition[4], 0x0B | 0x0C))
                .map(|partition| u32_at(partition, 8))
                .ok_or(Error::NotFat32)?;
            card.read(start, &mut block)?;
        }

        let bytes_per_block = u16_at(&block, 11) as usize;
        let blocks_per_cluster = block[13] as u32;
        let reserved = u16_at(&block, 14) as u32;
        let tables = block[16] as u32;
        let blocks_fat16 = u16_at(&block, 19) as u32;
        let table_size_fat16 = u16_at(&block, 22);
        let blocks = u32_at(&block, 32);
        let table_size = u32_at(&block, 36);
        let flags = u16_at(&block, 40);
        let root = u32_at(&block, 44) & 0x0FFF_FFFF;
        let summary = u16_at(&block, 48) as u32;
        if block[510..] != [0x55, 0xAA]
            || bytes_per_block != BLOCK
            || !blocks_per_cluster.is_power_of_two()
            || table_size_fat16 != 0
        {
            return Err(Error::NotFat32);
        }

        let blocks = if blocks == 0 { blocks_fat16 } else { blocks };
        let before_data = tables
            .checked_mul(table_size)
            .and_then(|size| size.checked_add(reserved))
            .ok_or(Error::Corrupt)?;
        let clusters = blocks.checked_sub(before_data).ok_or(Error::Corrupt)? / blocks_per_cluster;
        // The table must have an entry for each cluster, and everything must fit in
        // 32-bit block numbers.
        if start.checked_add(blocks).is_none()
            || (clusters as u64 + 2).div_ceil(BLOCK as u64 / 4) > table_size as u64
        {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            card,
            table_start: start + reserved,
            tables,
            table_size,
            is_mirrored: flags & 0x80 == 0,
            summary: (1..reserved).contains(&summary).then(|| start + summary),
            data_start: start + before_data,
            blocks_per_cluster,
            cluster_limit: clusters + 2,
            root,
            table_block: [0; BLOCK],
            table_block_number: None,
            open_files: Vec::new(),
            edited: Vec::new(),
            long_file: Vec::new(),
            first_free: 2, // clusters 0 and 1 do not exist
        })
    }

    fn find(&mut self, path: &str) -> Result<Entry, Error> {
        let mut current = Entry {
            name: String::new(),
            is_directory: true,
            size: 0,
            date: None,
            first_cluster: self.root,
            position: 0,
        };
        for name in names(path) {
            if !current.is_directory {
                return Err(Error::NotADirectory);
            }
            current = self
                .entries(current.first_cluster)?
                .into_iter()
                .find(|entry| lowercase(&entry.name) == name)
                .ok_or(Error::NotFound)?;
        }
        Ok(current)
    }

    fn entries(&mut self, first_cluster: u32) -> Result<Vec<Entry>, Error> {
        let cluster_size = self.cluster_size();
        let runs = self.runs(first_cluster, MAX_DIRECTORY_SIZE.div_ceil(cluster_size))?;
        let data = self.read_runs(&runs, 0, self.blocks(&runs))?;
        parse_entries(&data)
    }

    fn open_file(&mut self, path: &str) -> Result<File, Error> {
        let entry = self.find(path)?;
        self.open_entry(&entry)
    }

    fn open_entry(&mut self, entry: &Entry) -> Result<File, Error> {
        if entry.is_directory {
            return Err(Error::NotAFile);
        }
        let clusters = entry.size.div_ceil(self.cluster_size());
        if clusters > (self.cluster_limit - 2) as usize {
            return Err(Error::Corrupt); // it claims to be larger than the partition
        }
        // Empty files have no clusters.
        let is_long_file = self.long_file.first().map(|run| run.first) == Some(entry.first_cluster)
            && count_clusters(&self.long_file) == clusters;
        let runs = match is_long_file {
            true => join(&self.long_file, &[])?,
            false => self.runs(entry.first_cluster, clusters)?,
        };
        if self.blocks(&runs) * BLOCK < entry.size {
            return Err(Error::Corrupt);
        }
        if !is_long_file {
            self.remember(&runs);
        }
        Ok(File {
            size: entry.size,
            runs,
            is_gone: Arc::new(AtomicBool::new(false)),
        })
    }

    fn read_file(&mut self, file: &File, offset: usize, size: usize) -> Result<Vec<u8>, Error> {
        self.read_part(&file.runs, file.size, offset, size)
    }

    /// Reads from a file that has `total` bytes.
    fn read_part(
        &mut self,
        runs: &[Run],
        total: usize,
        offset: usize,
        size: usize,
    ) -> Result<Vec<u8>, Error> {
        let start = offset.min(total);
        let end = start.saturating_add(size).min(total);
        if start == end {
            return Ok(Vec::new());
        }
        // Only whole blocks can be read from the card.
        let first_block = start / BLOCK;
        let mut data = self.read_runs(runs, first_block, end.div_ceil(BLOCK) - first_block)?;
        data.truncate(end - first_block * BLOCK);
        data.drain(..start - first_block * BLOCK);
        Ok(data)
    }

    fn replace_file(&mut self, file: &File, content: &[u8]) -> Result<(), Error> {
        if content.len() != file.size {
            return Err(Error::DifferentSize);
        }
        let count = file.size.div_ceil(BLOCK);
        let old = self.read_runs(&file.runs, 0, count)?;
        // What comes after the end of the file, up to a whole block, is left as it was.
        let mut new = Vec::new();
        new.try_reserve_exact(old.len())
            .map_err(|_| Error::NoMemory)?;
        new.extend_from_slice(content);
        new.extend_from_slice(&old[content.len()..]);

        let changes = |number: usize| {
            let start = number * BLOCK;
            old[start..start + BLOCK] != new[start..start + BLOCK]
        };
        let mut start = 0;
        while start < count {
            let length = (start..count).take_while(|&number| changes(number)).count();
            if length == 0 {
                start += 1;
                continue;
            }
            let mut rest = &new[start * BLOCK..][..length * BLOCK];
            for (first, count) in self.extents(&file.runs, start, length) {
                let (part, after) = rest.split_at(count * BLOCK);
                self.card.write(first, part)?;
                rest = after;
            }
            start += length;
        }
        let is_written = self.read_runs(&file.runs, 0, count)? == new;
        is_written.then_some(()).ok_or(Error::NotWritten)
    }

    /// Notes where a file is, if finding it again would take a while.
    fn remember(&mut self, runs: &[Run]) {
        /// Those of a block of the table.
        const SHORT: usize = BLOCK / 4;
        if count_clusters(runs) > SHORT {
            // Without memory, the chain will have to be followed again.
            self.long_file = join(runs, &[]).unwrap_or_default();
        }
    }

    /// Follows a cluster chain until it ends or there are `max` of them.
    fn runs(&mut self, first: u32, max: usize) -> Result<Vec<Run>, Error> {
        let mut runs: Vec<Run> = Vec::new();
        let mut next = Some(first);
        // Cluster visited at the last power of two: if the chain goes in a circle, it
        // comes back to it sooner or later.
        let mut landmark = 0;
        for step in 1..=max {
            let Some(cluster) = next else { break };
            if !(2..self.cluster_limit).contains(&cluster) || cluster == landmark {
                return Err(Error::Corrupt);
            }
            if step.is_power_of_two() {
                landmark = cluster;
            }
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
            next = self.next_cluster(cluster)?;
        }
        Ok(runs)
    }

    fn next_cluster(&mut self, cluster: u32) -> Result<Option<u32>, Error> {
        const ENTRIES_PER_BLOCK: u32 = BLOCK as u32 / 4;
        let number = self.table_start + cluster / ENTRIES_PER_BLOCK;
        if self.table_block_number != Some(number) {
            self.table_block_number = None; // if the read fails, it is worthless
            self.card.read(number, &mut self.table_block)?;
            self.table_block_number = Some(number);
        }
        let offset = (cluster % ENTRIES_PER_BLOCK) as usize * 4;
        let next = u32_at(&self.table_block, offset) & 0x0FFF_FFFF;
        Ok((next < 0x0FFF_FFF8).then_some(next))
    }

    /// Reads `count` blocks, skipping the first `skip`. They must all be there.
    fn read_runs(&mut self, runs: &[Run], skip: usize, count: usize) -> Result<Vec<u8>, Error> {
        let mut data = Vec::new();
        data.try_reserve_exact(count * BLOCK)
            .map_err(|_| Error::NoMemory)?;
        data.resize(count * BLOCK, 0);

        let mut rest = data.as_mut_slice();
        for (first, count) in self.extents(runs, skip, count) {
            let (part, after) = rest.split_at_mut(count * BLOCK);
            self.card.read(first, part)?;
            rest = after;
        }
        Ok(data)
    }

    /// Where `count` blocks are on the card, skipping the first `skip`: number of the first
    /// one and how many there are in a row.
    fn extents<'a>(
        &self,
        runs: &'a [Run],
        mut skip: usize,
        mut count: usize,
    ) -> impl Iterator<Item = (u32, usize)> + use<'a> {
        let (data_start, blocks_per_cluster) = (self.data_start, self.blocks_per_cluster);
        runs.iter().filter_map(move |run| {
            let blocks = (run.count * blocks_per_cluster) as usize;
            let skipped = skip.min(blocks);
            let taken = count.min(blocks - skipped);
            skip -= skipped;
            count -= taken;
            let first = data_start + (run.first - 2) * blocks_per_cluster + skipped as u32;
            (taken != 0).then_some((first, taken))
        })
    }

    /// Blocks taken up by a number of clusters.
    fn blocks(&self, runs: &[Run]) -> usize {
        count_clusters(runs) * self.blocks_per_cluster as usize
    }

    fn cluster_size(&self) -> usize {
        self.blocks_per_cluster as usize * BLOCK
    }
}

fn count_clusters(runs: &[Run]) -> usize {
    runs.iter().map(|run| run.count as usize).sum()
}

/// Some clusters and the ones that come next.
fn join(runs: &[Run], next: &[Run]) -> Result<Vec<Run>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(runs.len() + next.len())
        .map_err(|_| Error::NoMemory)?;
    all.extend_from_slice(runs);
    for run in next {
        match all.last_mut() {
            Some(last) if last.first + last.count == run.first => last.count += run.count,
            _ => all.push(*run),
        }
    }
    Ok(all)
}

fn parse_entries(data: &[u8]) -> Result<Vec<Entry>, Error> {
    let mut entries = Vec::new();
    let mut long_name = LongName::new();
    for (index, raw) in data.as_chunks::<ENTRY_SIZE>().0.iter().enumerate() {
        match (raw[0], raw[11]) {
            (0, _) => break,                          // no more entries
            (0xE5, _) => long_name = LongName::new(), // deleted
            (_, ATTRIBUTE_LONG_NAME) => long_name.add(raw),
            (_, attributes) => {
                let name = long_name.finish(raw).unwrap_or_else(|| short_name(raw));
                long_name = LongName::new();
                if attributes & ATTRIBUTE_VOLUME_LABEL != 0 || name == "." || name == ".." {
                    continue;
                }
                entries.try_reserve(1).map_err(|_| Error::NoMemory)?;
                entries.push(Entry {
                    name,
                    is_directory: attributes & ATTRIBUTE_DIRECTORY != 0,
                    size: u32_at(raw, 28) as usize,
                    date: date(raw),
                    first_cluster: (u16_at(raw, 20) as u32) << 16 | u16_at(raw, 26) as u32,
                    position: index * ENTRY_SIZE,
                });
            }
        }
    }
    Ok(entries)
}

/// `None` if it is the first possible date, which is what those who do not know it write.
fn date(raw: &[u8]) -> Option<Date> {
    let (time, date) = (u16_at(raw, 22) as u64, u16_at(raw, 24) as u64);
    let date = Date {
        year: FIRST_YEAR + (date >> 9),
        month: date >> 5 & 0xF,
        day: date & 0x1F,
        hour: time >> 11,
        minute: time >> 5 & 0x3F,
        second: (time & 0x1F) * 2,
    };
    ((date.year, date.month, date.day) > (FIRST_YEAR, 1, 1)).then_some(date)
}

/// Long name, split into pieces of 13 UTF-16 characters placed before the file entry, from
/// last to first.
struct LongName {
    units: [u16; 20 * 13],
    /// Number of the last piece read. 0: no valid one.
    piece: u8,
    checksum: u8,
}

impl LongName {
    fn new() -> Self {
        Self {
            units: [0; 20 * 13],
            piece: 0,
            checksum: 0,
        }
    }

    fn add(&mut self, raw: &[u8]) {
        let piece = raw[0] & 0x1F;
        if raw[0] & 0x40 != 0 && (1..=20).contains(&piece) {
            *self = Self::new();
            self.checksum = raw[13];
        } else if piece == 0 || piece + 1 != self.piece || raw[13] != self.checksum {
            self.piece = 0;
            return;
        }
        self.piece = piece;
        let offsets = (1..11).chain(14..26).chain(28..32).step_by(2);
        let units = &mut self.units[(piece as usize - 1) * 13..];
        for (unit, offset) in units.iter_mut().zip(offsets) {
            *unit = u16_at(raw, offset);
        }
    }

    /// The name, if it is complete and matches the entry `raw`.
    fn finish(&self, raw: &[u8]) -> Option<String> {
        if self.piece != 1 || self.checksum != checksum(raw) {
            return None;
        }
        let length = self.units.iter().position(|&unit| unit == 0);
        Some(String::from_utf16_lossy(
            &self.units[..length.unwrap_or(self.units.len())],
        ))
    }
}

/// Number that links the pieces of a long name with the entry of its file.
fn checksum(raw: &[u8]) -> u8 {
    let name = raw[..11].iter();
    name.fold(0, |sum: u8, &byte| sum.rotate_right(1).wrapping_add(byte))
}

/// Short name, of 8 characters plus a 3-character extension.
fn short_name(raw: &[u8]) -> String {
    let part = |bytes: &[u8], lowercase: bool| -> String {
        bytes
            .trim_ascii_end()
            .iter()
            .map(|&byte| match byte {
                // Accents depend on a code page, and there is no way to know which one.
                0x80.. => '?',
                _ if lowercase => byte.to_ascii_lowercase() as char,
                _ => byte as char,
            })
            .collect()
    };
    let mut name = part(&raw[..8], raw[12] & 0x08 != 0);
    let extension = part(&raw[8..11], raw[12] & 0x10 != 0);
    if !extension.is_empty() {
        name.push('.');
        name.push_str(&extension);
    }
    name
}

fn lowercase(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u16_at(bytes, offset) as u32 | (u16_at(bytes, offset + 2) as u32) << 16
}
