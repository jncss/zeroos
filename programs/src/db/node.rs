//! A page of a tree: sorted cells, and a table of where each one is.
//!
//! - 0: checksum, 4 bytes, which belongs to `pages`; 4: `LEAF` or `INTERIOR`; 6: how many cells, 2 bytes;
//! - 8: where the cells start, 4 bytes; 12: bytes that they take up, without the holes, 4 bytes;
//! - 16: where each cell is, 2 bytes, in the order of their keys.
//!
//! The cells grow from the end of the page towards its start. Those of a leaf have the sizes of the key and
//! of the value, of 2 bytes, and then both. If the value is too large, its size has the highest bit, and in its
//! place there is an `Overflow`. Those of an interior page have a page, of 8 bytes, the size of a key, of 2, and the
//! key: that page leads to the keys from that one on, up to the one of the next cell. The first one is empty.

use super::{Error, pages::PageId};
use alloc::{borrow::Cow, vec::Vec};

pub const LEAF: u8 = 1;
pub const INTERIOR: u8 = 2;

const HEADER: usize = 16;
const SLOT: usize = 2;
const LEAF_HEADER: usize = 4;
const INTERIOR_HEADER: usize = 10;
const OVERFLOW_BIT: usize = 0x8000;
const OVERFLOW_SIZE: usize = 12;

/// Value that is in pages of its own: how long it is, and the first one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overflow {
    pub size: usize,
    pub first: PageId,
}

pub enum Content<'a> {
    Here(&'a [u8]),
    Elsewhere(Overflow),
}

/// A cell, in a page or ready to be put there.
pub type Cell<'a> = Cow<'a, [u8]>;

pub fn leaf_cell(key: &[u8], content: &Content) -> Cell<'static> {
    let reference;
    let (bytes, bit) = match content {
        Content::Here(value) => (*value, 0),
        Content::Elsewhere(overflow) => {
            let size = (overflow.size as u32).to_le_bytes();
            reference = [&size[..], &overflow.first.to_le_bytes()].concat();
            (&reference[..], OVERFLOW_BIT)
        }
    };
    let sizes = [key.len(), bytes.len() | bit].map(|size| (size as u16).to_le_bytes());
    Cow::Owned([sizes.as_flattened(), key, bytes].concat())
}

pub fn interior_cell(key: &[u8], child: PageId) -> Cell<'static> {
    let size = (key.len() as u16).to_le_bytes();
    Cow::Owned([&child.to_le_bytes()[..], &size, key].concat())
}

/// The key of a cell.
pub fn key_of(kind: u8, cell: &[u8]) -> &[u8] {
    match kind {
        LEAF => &cell[LEAF_HEADER..][..u16_at(cell, 0)],
        _ => &cell[INTERIOR_HEADER..],
    }
}

pub fn child_of(cell: &[u8]) -> PageId {
    let bytes = cell.first_chunk().copied();
    bytes.map_or(0, u64::from_le_bytes)
}

/// Space that some cells take up in a page.
pub fn space<'a>(cells: impl Iterator<Item = &'a Cell<'a>>) -> usize {
    cells.map(|cell| SLOT + cell.len()).sum()
}

/// What can be read of a page. Its cells are in their place: `check` has been called before, or the page
/// has been made here.
#[derive(Clone, Copy)]
pub struct Node<'a>(pub &'a [u8]);

impl<'a> Node<'a> {
    pub fn kind(&self) -> u8 {
        self.0[4]
    }

    pub fn is_leaf(&self) -> bool {
        self.kind() == LEAF
    }

    pub fn count(&self) -> usize {
        u16_at(self.0, 6)
    }

    fn start(&self) -> usize {
        u32_at(self.0, 8)
    }

    fn used(&self) -> usize {
        u32_at(self.0, 12)
    }

    /// What can have cells and the table.
    pub fn capacity(&self) -> usize {
        self.0.len() - HEADER
    }

    /// What they take up, without the holes.
    pub fn size(&self) -> usize {
        SLOT * self.count() + self.used()
    }

    /// How many cells it must have at least.
    pub fn min_count(&self) -> usize {
        if self.is_leaf() { 1 } else { 2 }
    }

    /// What comes from a file may be anything.
    pub fn check(&self) -> Result<(), Error> {
        self.is_right()
            .then_some(())
            .ok_or(Error::Corrupt("wrong page of a tree"))
    }

    fn is_right(&self) -> bool {
        let end = HEADER + SLOT * self.count();
        if !matches!(self.kind(), LEAF | INTERIOR)
            || self.count() < self.min_count()
            || !(end..=self.0.len()).contains(&self.start())
        {
            return false;
        }
        let header = match self.is_leaf() {
            true => LEAF_HEADER,
            false => INTERIOR_HEADER,
        };
        let mut used = 0;
        for index in 0..self.count() {
            let place = self.place(index);
            if place < self.start() || place + header > self.0.len() {
                return false;
            }
            let cell = &self.0[place..];
            let size = match self.is_leaf() {
                true => {
                    let size = u16_at(cell, 2);
                    let size = match size & OVERFLOW_BIT {
                        0 => size,
                        _ if size & !OVERFLOW_BIT == OVERFLOW_SIZE => OVERFLOW_SIZE,
                        _ => return false,
                    };
                    header + u16_at(cell, 0) + size
                }
                false => header + u16_at(cell, 8),
            };
            if size > cell.len() {
                return false;
            }
            used += size;
        }
        // Then all of them fit when they are put together.
        used == self.used()
            && used <= self.0.len() - self.start()
            && (self.is_leaf() || self.key(0).is_empty())
    }

    fn place(&self, index: usize) -> usize {
        u16_at(self.0, HEADER + SLOT * index)
    }

    pub fn cell(&self, index: usize) -> &'a [u8] {
        let cell = &self.0[self.place(index)..];
        let size = match self.is_leaf() {
            true => LEAF_HEADER + u16_at(cell, 0) + (u16_at(cell, 2) & !OVERFLOW_BIT),
            false => INTERIOR_HEADER + u16_at(cell, 8),
        };
        &cell[..size]
    }

    pub fn cells(&self) -> Vec<Cell<'a>> {
        (0..self.count())
            .map(|index| Cow::Borrowed(self.cell(index)))
            .collect()
    }

    pub fn key(&self, index: usize) -> &'a [u8] {
        key_of(self.kind(), self.cell(index))
    }

    pub fn child(&self, index: usize) -> PageId {
        child_of(self.cell(index))
    }

    /// The value of a cell of a leaf.
    pub fn content(&self, index: usize) -> Content<'a> {
        let cell = self.cell(index);
        let bytes = &cell[LEAF_HEADER + u16_at(cell, 0)..];
        match u16_at(cell, 2) & OVERFLOW_BIT {
            0 => Content::Here(bytes),
            _ => Content::Elsewhere(Overflow {
                size: u32_at(bytes, 0),
                first: child_of(&bytes[4..]),
            }),
        }
    }

    /// The first cell with a key like this one or after it, and whether it is this one.
    pub fn find(&self, key: &[u8]) -> (usize, bool) {
        let (mut low, mut high) = (0, self.count());
        while low < high {
            let middle = (low + high) / 2;
            match self.key(middle).cmp(key) {
                core::cmp::Ordering::Equal => return (middle, true),
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
            }
        }
        (low, false)
    }

    /// The cell of an interior page that leads to a key.
    pub fn find_child(&self, key: &[u8]) -> usize {
        match self.find(key) {
            (index, true) => index,
            // The first one has an empty key: nothing goes before it.
            (index, false) => index.saturating_sub(1),
        }
    }
}

/// Puts a cell in its place. If it does not fit, it returns `false` and changes nothing.
pub fn insert(page: &mut [u8], index: usize, cell: &[u8]) -> bool {
    let node = Node(page);
    let count = node.count();
    if node.size() + SLOT + cell.len() > node.capacity() {
        return false;
    }
    let end = HEADER + SLOT * count;
    if node.start() - end < SLOT + cell.len() {
        let old = page.to_vec();
        build(page, Node(&old).kind(), &Node(&old).cells());
    }
    let (start, used) = (Node(page).start() - cell.len(), Node(page).used());
    page[start..][..cell.len()].copy_from_slice(cell);
    let slot = HEADER + SLOT * index;
    page.copy_within(slot..end, slot + SLOT);
    page[slot..][..SLOT].copy_from_slice(&(start as u16).to_le_bytes());
    set_header(page, count + 1, start, used + cell.len());
    true
}

/// Its space can be used again when there is no other.
pub fn remove(page: &mut [u8], index: usize) {
    let node = Node(page);
    let (count, start, used) = (node.count(), node.start(), node.used());
    let size = node.cell(index).len();
    let slot = HEADER + SLOT * index;
    page.copy_within(slot + SLOT..HEADER + SLOT * count, slot);
    set_header(page, count - 1, start, used - size);
}

pub fn set_child(page: &mut [u8], index: usize, child: PageId) {
    let place = Node(page).place(index);
    page[place..][..8].copy_from_slice(&child.to_le_bytes());
}

/// Writes a whole page again. The cells have to fit.
pub fn build(page: &mut [u8], kind: u8, cells: &[Cell]) {
    page[..HEADER].fill(0);
    page[4] = kind;
    let mut start = page.len();
    for (index, cell) in cells.iter().enumerate() {
        start -= cell.len();
        page[start..][..cell.len()].copy_from_slice(cell);
        page[HEADER + SLOT * index..][..SLOT].copy_from_slice(&(start as u16).to_le_bytes());
    }
    let used = page.len() - start;
    set_header(page, cells.len(), start, used);
}

fn set_header(page: &mut [u8], count: usize, start: usize, used: usize) {
    page[6..8].copy_from_slice(&(count as u16).to_le_bytes());
    page[8..12].copy_from_slice(&(start as u32).to_le_bytes());
    page[12..16].copy_from_slice(&(used as u32).to_le_bytes());
}

fn u16_at(bytes: &[u8], place: usize) -> usize {
    u16::from_le_bytes([bytes[place], bytes[place + 1]]) as usize
}

fn u32_at(bytes: &[u8], place: usize) -> usize {
    u16_at(bytes, place) | u16_at(bytes, place + 2) << 16
}
