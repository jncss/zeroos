//! Sets of pages, and how the free ones are written in the file.

use super::{
    Error,
    pages::{FREE_LIST, META_PAGES, PageId, TRAILER},
};
use alloc::vec::Vec;

/// Header of a page of the list: checksum, kind, next page and how many groups there are.
const HEADER: usize = 24;
/// Header of a group: the transaction that freed its pages, and how many bytes it takes up.
const GROUP_HEADER: usize = 12;
/// The most that a run of pages can take up.
const MAX_RUN: usize = 20;

/// Consecutive pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub start: PageId,
    pub count: u64,
}

impl Run {
    fn end(&self) -> PageId {
        self.start + self.count
    }
}

/// Pages in order, as runs that do not touch. Those that are freed together are usually consecutive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageSet(Vec<Run>);

impl PageSet {
    /// `None` if some page is there twice.
    pub fn new(mut runs: Vec<Run>) -> Option<Self> {
        runs.sort_unstable_by_key(|run| run.start);
        let mut all: Vec<Run> = Vec::new();
        for run in runs {
            match all.last_mut() {
                Some(last) if last.end() > run.start => return None,
                Some(last) if last.end() == run.start => last.count += run.count,
                _ => all.push(run),
            }
        }
        Some(Self(all))
    }

    pub fn of(pages: impl Iterator<Item = PageId>) -> Option<Self> {
        Self::new(pages.map(|start| Run { start, count: 1 }).collect())
    }

    pub fn with(&self, other: &Self) -> Option<Self> {
        Self::new([&self.0[..], &other.0].concat())
    }

    pub fn count(&self) -> u64 {
        self.0.iter().map(|run| run.count).sum()
    }

    /// Takes the last page.
    pub fn pop(&mut self) -> Option<PageId> {
        let last = self.0.last_mut()?;
        last.count -= 1;
        let page = last.end();
        if last.count == 0 {
            self.0.pop();
        }
        Some(page)
    }

    pub fn runs(&self) -> &[Run] {
        &self.0
    }
}

/// Distributes a set among as many pages as it needs, and returns the group of each one. All of it can
/// be used from the next transaction on, which is what the transaction 0 of the group means.
pub fn pack(set: &PageSet, page_size: usize) -> Vec<Vec<u8>> {
    let room = page_size - HEADER - GROUP_HEADER - TRAILER;
    let mut groups: Vec<Vec<u8>> = Vec::new();
    let mut previous = 0;
    for run in &set.0 {
        if groups
            .last()
            .is_none_or(|group| group.len() + MAX_RUN > room)
        {
            groups.push(Vec::new());
            previous = 0;
        }
        if let Some(group) = groups.last_mut() {
            add_number(group, run.start - previous);
            add_number(group, run.count);
        }
        previous = run.end();
    }
    groups
}

/// Fills a page, of zeros, with one of the groups of `pack`.
pub fn write(page: &mut [u8], group: Option<&Vec<u8>>, next: PageId) {
    page[4] = FREE_LIST;
    page[8..16].copy_from_slice(&next.to_le_bytes());
    if let Some(group) = group {
        page[16] = 1;
        let size = (group.len() as u32).to_le_bytes();
        page[HEADER + 8..][..4].copy_from_slice(&size);
        page[HEADER + GROUP_HEADER..][..group.len()].copy_from_slice(group);
    }
}

/// Reads a page of the list, without its trailer, and returns the next one. `pages` is how many the file has.
pub fn read(page: &[u8], pages: u64, runs: &mut Vec<Run>) -> Result<PageId, Error> {
    read_runs(page, pages, runs).ok_or(Error::Corrupt("wrong list of free pages"))
}

fn read_runs(page: &[u8], pages: u64, runs: &mut Vec<Run>) -> Option<PageId> {
    if page[4] != FREE_LIST {
        return None;
    }
    let next = u64::from_le_bytes(*page[8..].first_chunk()?);
    let groups = u32::from_le_bytes(*page[16..].first_chunk()?);
    let mut rest = &page[HEADER..];
    for _ in 0..groups {
        // Nobody is reading any more, whoever freed them.
        let size = u32::from_le_bytes(*rest.get(8..)?.first_chunk()?);
        let (mut group, after) = rest[GROUP_HEADER..].split_at_checked(size as usize)?;
        rest = after;
        let mut previous: u64 = 0;
        while !group.is_empty() {
            let start = previous.checked_add(take_number(&mut group)?)?;
            let count = take_number(&mut group)?;
            previous = start.checked_add(count)?;
            if start < META_PAGES || count == 0 || previous > pages {
                return None;
            }
            runs.push(Run { start, count });
        }
    }
    Some(next)
}

/// Numbers take up 7 bits of each byte, from the lowest ones on. The highest bit tells that there are more.
fn add_number(bytes: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        bytes.push(number as u8 | 0x80);
        number >>= 7;
    }
    bytes.push(number as u8);
}

fn take_number(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let bits = u64::from(byte & 0x7F);
        if bits << shift >> shift != bits {
            return None;
        }
        number |= bits << shift;
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}
