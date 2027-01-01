//! Pages of a file, and transactions that change them all at once or not at all.
//!
//! Pages 0 and 1 are the meta pages: the one with the highest transaction leads to everything else, and the next
//! transaction writes the other one. All the others start with a checksum, of 4 bytes, and end with the
//! transaction that wrote them, of 8. Numbers are in little-endian.

use super::{
    Error,
    crc::checksum,
    free::{self, PageSet},
};
use crate::{abi, file::Editable};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    vec,
    vec::Vec,
};
use core::cell::RefCell;

pub type PageId = u64;

pub const META_PAGES: u64 = 2;
/// At the end of each page, for the transaction.
pub const TRAILER: usize = 8;
/// Kind of the pages that have which ones are free. Those of the trees have others.
pub const FREE_LIST: u8 = 4;

const PAGE_SIZE: usize = 4096;
const PAGE_SIZES: core::ops::RangeInclusive<usize> = 512..=65536;
const MAGIC: [u8; 8] = *b"GOISAM\0\x01";
const VERSION: u32 = 4;
const META_SIZE: usize = 144;
/// What is written of a meta page: a single block of the card.
const META_BLOCK: usize = 512;

/// The file grows by this much, so that it does not have to do it in each transaction.
const GROWTH: usize = 64 << 10;
/// Consecutive pages that are written at once.
const MAX_WRITE: usize = 256 << 10;

/// Memory for the pages that have been read, and for those that a transaction changes before it starts writing
/// them in the file.
const CACHE_SIZE: usize = 1 << 20;
const CHANGES_SIZE: usize = 4 << 20;

/// Content of a page, which many can have.
#[derive(Clone)]
pub struct Page(Rc<Vec<u8>>);

impl Page {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Rc::new(bytes))
    }

    /// Without the trailer. The first 4 bytes do not belong to the trees either.
    pub fn body(&self) -> &[u8] {
        &self.0[..self.0.len() - TRAILER]
    }

    fn transaction(&self) -> u64 {
        self.0.last_chunk().copied().map_or(0, u64::from_le_bytes)
    }
}

/// From where trees can be read.
pub trait Source {
    fn page(&self, id: PageId) -> Result<Page, Error>;
    fn page_size(&self) -> usize;
    /// First page of what the file has, or 0.
    fn root(&self) -> PageId;
}

/// What a meta page has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Meta {
    page_size: usize,
    transaction: u64,
    root: PageId,
    free_list: PageId,
    pages: u64,
    /// Only to be told: free pages, and those of their list.
    free: u64,
    list_pages: u64,
    /// What a newer version has added: it can be ignored, or only read, or not even that.
    features: [u64; 3],
    /// For the program.
    user_version: u64,
}

/// The free pages, as the current meta page says.
#[derive(Clone)]
struct Free {
    set: PageSet,
    /// Those of the list itself.
    list: Vec<PageId>,
}

pub struct Pages {
    file: Editable,
    /// The last one that has been seen.
    meta: Meta,
    /// Whether everything here is what the meta page says.
    is_known: bool,
    free: Option<Free>,
    cache: RefCell<Cache>,
    cache_size: usize,
    changes_size: usize,
    timeout_ms: u32,
}

impl Pages {
    /// Opens a file, or creates it.
    pub fn open(path: &str, timeout_ms: u32) -> Result<Self, Error> {
        let empty = Meta {
            page_size: PAGE_SIZE,
            transaction: 0,
            root: 0,
            free_list: 0,
            pages: META_PAGES,
            free: 0,
            list_pages: 0,
            features: [0; 3],
            user_version: 0,
        };
        let mut pages = Self {
            file: Editable::open(path)?,
            meta: empty,
            is_known: false,
            free: None,
            cache: RefCell::default(),
            cache_size: CACHE_SIZE,
            changes_size: CHANGES_SIZE,
            timeout_ms,
        };
        if pages.file.size()? == 0 {
            pages.file.take(abi::LOCK_WRITE, timeout_ms)?;
            let result = pages.create();
            pages.file.leave();
            result?;
        }
        pages.read()?;
        Ok(pages)
    }

    /// Memory for pages that have been read, and for those that a transaction changes, in bytes.
    pub fn set_memory(&mut self, cache: usize, changes: usize) {
        (self.cache_size, self.changes_size) = (cache, changes);
    }

    fn create(&mut self) -> Result<(), Error> {
        // Another program may have done it meanwhile.
        if self.file.size()? == 0 {
            let mut both = vec![0; 2 * PAGE_SIZE];
            for page in both.chunks_mut(PAGE_SIZE) {
                self.meta.write(page);
            }
            // At the end of a file, all of it is written or nothing.
            self.file.write_at(0, both)?;
        }
        Ok(())
    }

    /// Starts reading. Until the result is dropped, nobody can write.
    pub fn read(&mut self) -> Result<Reading<'_>, Error> {
        self.start(abi::LOCK_READ)?;
        Ok(Reading(self))
    }

    /// Starts a transaction, when nobody else is reading or writing. If it is dropped without `commit`,
    /// nothing changes.
    pub fn write(&mut self) -> Result<Writing<'_>, Error> {
        self.start(abi::LOCK_WRITE)?;
        // Dropping it is what ends it, also if something fails here.
        let mut writing = Writing {
            root: self.meta.root,
            count: self.meta.pages,
            free: PageSet::default(),
            dirty: BTreeMap::new(),
            written: BTreeSet::new(),
            freed: BTreeSet::new(),
            reusable: BTreeSet::new(),
            is_broken: false,
            pages: self,
        };
        if writing.pages.meta.features[1] != 0 {
            return Err(Error::Version(VERSION));
        }
        writing.free = writing.pages.free()?.set.clone();
        Ok(writing)
    }

    /// Takes the file, and looks at what others have done meanwhile.
    fn start(&mut self, access: usize) -> Result<(), Error> {
        self.file.take(access, self.timeout_ms)?;
        let result = self.refresh();
        if result.is_err() {
            self.file.leave();
        }
        result
    }

    fn refresh(&mut self) -> Result<(), Error> {
        let meta = self.read_meta()?;
        if !self.is_known || meta != self.meta {
            if self.file.size()? < meta.pages as usize * meta.page_size {
                return Err(Error::Corrupt("the file is not whole"));
            }
            *self.cache.borrow_mut() = Cache::default();
            self.free = None;
            self.meta = meta;
            self.is_known = true;
        }
        Ok(())
    }

    /// The newest meta page. The other one may be wrong, if the power was cut while it was being written.
    fn read_meta(&self) -> Result<Meta, Error> {
        let read = |place: usize| {
            let mut bytes = [0; META_SIZE];
            let count = self.file.read_at(place, &mut bytes)?;
            match count == META_SIZE {
                true => Meta::read(&bytes),
                false => Err(Error::Corrupt("there is no meta page")),
            }
        };
        let first = read(0);
        // If the first one is wrong, the size of the pages is not known.
        let second = match &first {
            Ok(meta) => read(meta.page_size),
            Err(Error::File(_) | Error::Version(_)) => return first,
            Err(_) => {
                let sizes = (9..=16).map(|bits| 1 << bits);
                let mut found = sizes.map(|size| (size, read(size)));
                let found = found.find(|(size, meta)| match meta {
                    Ok(meta) => meta.page_size == *size,
                    Err(error) => matches!(error, Error::File(_) | Error::Version(_)),
                });
                found.map_or(Err(Error::NotADatabase), |(_, meta)| meta)
            }
        };
        match (first, second) {
            // What there is in the other one would be an old state.
            (_, Err(error @ (Error::File(_) | Error::Version(_)))) => Err(error),
            (Ok(first), Ok(second)) if first.page_size == second.page_size => {
                let is_second = second.transaction > first.transaction;
                Ok(if is_second { second } else { first })
            }
            (Ok(meta), _) | (Err(_), Ok(meta)) => Ok(meta),
            (Err(error), Err(_)) => Err(error),
        }
    }

    fn free(&mut self) -> Result<&Free, Error> {
        const TWICE: Error = Error::Corrupt("a page is free twice");
        if self.free.is_none() {
            let (mut list, mut runs) = (Vec::new(), Vec::new());
            let mut next = self.meta.free_list;
            while next != 0 {
                if list.len() as u64 > self.meta.pages {
                    return Err(Error::Corrupt("the list of free pages does not end"));
                }
                list.push(next);
                let page = self.load(next, self.meta.pages, self.meta.transaction)?;
                next = free::read(page.body(), self.meta.pages, &mut runs)?;
            }
            let set = PageSet::new(runs).ok_or(TWICE)?;
            let of_list = PageSet::of(list.iter().copied()).ok_or(TWICE)?;
            set.with(&of_list).ok_or(TWICE)?;
            self.free = Some(Free { set, list });
        }
        self.free.as_ref().ok_or(TWICE)
    }

    /// Reads a page from the file. It cannot have been written after the transaction that reads it.
    fn load(&self, id: PageId, count: u64, transaction: u64) -> Result<Page, Error> {
        if !(META_PAGES..count).contains(&id) {
            return Err(Error::Corrupt("a page is not in the file"));
        }
        let size = self.meta.page_size;
        let mut bytes = vec![0; size];
        let read = self.file.read_at(id as usize * size, &mut bytes)?;
        let sum = bytes.first_chunk().copied().map(u32::from_le_bytes);
        if read != size || sum != Some(checksum(&[&id.to_le_bytes(), &bytes[4..]])) {
            return Err(Error::Corrupt("the checksum of a page is wrong"));
        }
        let page = Page::new(bytes);
        match (1..=transaction).contains(&page.transaction()) {
            true => Ok(page),
            false => Err(Error::Corrupt("a page is from another transaction")),
        }
    }

    fn page(&self, id: PageId, count: u64, transaction: u64) -> Result<Page, Error> {
        if let Some(page) = self.cache.borrow_mut().get(id) {
            return Ok(page);
        }
        let page = self.load(id, count, transaction)?;
        // From here on, whoever reads it knows that everything is in its place.
        super::tree::check_page(page.body())?;
        self.keep(id, &page);
        Ok(page)
    }

    fn keep(&self, id: PageId, page: &Page) {
        let max = self.cache_size / self.meta.page_size;
        self.cache.borrow_mut().put(id, page.clone(), max);
    }
}

/// The file as it was after a transaction.
pub struct Reading<'a>(&'a mut Pages);

impl Reading<'_> {
    pub fn user_version(&self) -> u64 {
        self.0.meta.user_version
    }

    /// How many pages are neither used nor free. It fails if any of those of `used` is free.
    pub fn lost_pages(&mut self, used: &BTreeSet<PageId>) -> Result<u64, Error> {
        const TWICE: Error = Error::Corrupt("a page in use is free");
        let used = PageSet::of(used.iter().copied()).ok_or(TWICE)?;
        let free = self.0.free()?;
        let list = PageSet::of(free.list.iter().copied()).ok_or(TWICE)?;
        let all = free.set.with(&list).and_then(|free| free.with(&used));
        let count = META_PAGES + all.ok_or(TWICE)?.count();
        Ok(self.0.meta.pages.saturating_sub(count))
    }
}

impl Source for Reading<'_> {
    fn page(&self, id: PageId) -> Result<Page, Error> {
        let meta = &self.0.meta;
        self.0.page(id, meta.pages, meta.transaction)
    }

    fn page_size(&self) -> usize {
        self.0.meta.page_size
    }

    fn root(&self) -> PageId {
        self.0.meta.root
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.file.leave();
    }
}

/// A transaction that can change the file.
pub struct Writing<'a> {
    pages: &'a mut Pages,
    root: PageId,
    /// Pages that the file will have.
    count: u64,
    /// Those that can still be taken.
    free: PageSet,
    /// New pages, which can be changed.
    dirty: BTreeMap<PageId, Page>,
    /// New pages that are already in the file, as there were too many.
    written: BTreeSet<PageId>,
    /// Pages that were in use, and no longer are. They cannot be used yet, as the current meta page leads to them.
    freed: BTreeSet<PageId>,
    /// New pages that are no longer in use.
    reusable: BTreeSet<PageId>,
    is_broken: bool,
}

impl Writing<'_> {
    pub fn set_root(&mut self, root: PageId) {
        self.root = root;
    }

    pub fn user_version(&self) -> u64 {
        self.pages.meta.user_version
    }

    pub fn is_broken(&self) -> bool {
        self.is_broken
    }

    /// Does something that leaves the trees wrong if it fails halfway: then, this cannot be saved.
    pub fn change<R>(&mut self, f: impl FnOnce(&mut Self) -> Result<R, Error>) -> Result<R, Error> {
        if self.is_broken {
            return Err(Error::Broken);
        }
        self.is_broken = true;
        let result = f(self)?;
        self.is_broken = false;
        Ok(result)
    }

    /// Something has been left halfway: this cannot be saved.
    pub fn spoil(&mut self) {
        self.is_broken = true;
    }

    /// A new page, full of zeros.
    pub fn add(&mut self) -> PageId {
        let empty = vec![0; self.pages.meta.page_size];
        self.add_copy(&Page::new(empty))
    }

    /// A new page, with the same content as another one.
    pub fn add_copy(&mut self, page: &Page) -> PageId {
        let id = self.reusable.pop_last().or_else(|| self.free.pop());
        let id = id.unwrap_or_else(|| {
            self.count += 1;
            self.count - 1
        });
        self.dirty.insert(id, page.clone());
        id
    }

    /// Whether a page is new, so that it can be changed.
    pub fn is_new(&self, id: PageId) -> bool {
        self.dirty.contains_key(&id)
    }

    /// Changes a page, which must be new, without the trailer.
    pub fn edit(&mut self, id: PageId) -> Result<&mut [u8], Error> {
        let page = self.dirty.get_mut(&id);
        let page = page.ok_or(Error::Corrupt("a page is used twice"))?;
        // Whoever was reading it goes on with what it had.
        let bytes = Rc::make_mut(&mut page.0);
        let size = bytes.len() - TRAILER;
        Ok(&mut bytes[..size])
    }

    pub fn free(&mut self, id: PageId) -> Result<(), Error> {
        let is_new = self.dirty.remove(&id).is_some() || self.written.remove(&id);
        let is_right = match is_new {
            true => self.reusable.insert(id),
            false => {
                (META_PAGES..self.count).contains(&id)
                    && !self.reusable.contains(&id)
                    && self.freed.insert(id)
            }
        };
        let error = Error::Corrupt("a page is used twice");
        is_right.then_some(()).ok_or(error)
    }

    /// If there are too many new pages, writes them in the file: from then on, they have to be copied to be changed.
    /// Nothing leads to them until `commit`.
    pub fn make_room(&mut self) -> Result<(), Error> {
        if self.dirty.len() * self.pages.meta.page_size <= self.pages.changes_size {
            return Ok(());
        }
        self.change(|writing| {
            let mut dirty = core::mem::take(&mut writing.dirty);
            writing.write_pages(&mut dirty)?;
            for (id, page) in &dirty {
                writing.pages.keep(*id, page);
            }
            writing.written.extend(dirty.into_keys());
            Ok(())
        })
    }

    /// Saves everything. If it fails, nothing has changed, unless the error is in the last block that is written:
    /// then, whether it has changed is known in the next transaction.
    pub fn commit(mut self) -> Result<(), Error> {
        const TWICE: Error = Error::Corrupt("a page is free twice");
        if self.is_broken {
            return Err(Error::Broken);
        }
        let old = self.pages.meta;
        let is_same = self.dirty.is_empty() && self.written.is_empty() && self.freed.is_empty();
        if is_same && self.root == old.root {
            return Ok(());
        }

        let reusable = PageSet::of(self.reusable.iter().copied()).ok_or(TWICE)?;
        let mut usable = self.free.with(&reusable).ok_or(TWICE)?;
        // These cannot be used yet, but can be from the next transaction on.
        let old_list = self.pages.free()?.list.iter();
        let waiting = PageSet::of(self.freed.iter().chain(old_list).copied()).ok_or(TWICE)?;
        // The pages for the list are taken from those that it has.
        let mut list = Vec::new();
        let (free, groups) = loop {
            let free = usable.with(&waiting).ok_or(TWICE)?;
            let groups = free::pack(&free, old.page_size);
            if groups.len() <= list.len() {
                break (free, groups);
            }
            while list.len() < groups.len() {
                list.push(usable.pop().unwrap_or_else(|| {
                    self.count += 1;
                    self.count - 1
                }));
            }
        };

        let mut dirty = core::mem::take(&mut self.dirty);
        for (index, id) in list.iter().enumerate() {
            let mut page = vec![0; old.page_size];
            let next = list.get(index + 1).copied().unwrap_or(0);
            free::write(&mut page, groups.get(index), next);
            dirty.insert(*id, Page::new(page));
        }
        self.write_pages(&mut dirty)?;

        let meta = Meta {
            transaction: old.transaction + 1,
            root: self.root,
            free_list: list.first().copied().unwrap_or(0),
            pages: self.count,
            free: free.count(),
            list_pages: list.len() as u64,
            ..old
        };
        // It takes up one block of the card, which is written whole or left wrong: then, there is still the other.
        let mut block = [0; META_BLOCK];
        meta.write(&mut block);
        let place = (meta.transaction % META_PAGES) as usize * meta.page_size;
        self.pages.file.write_at(place, block)?;

        for id in &list {
            dirty.remove(id);
        }
        for (id, page) in &dirty {
            self.pages.keep(*id, page);
        }
        self.pages.meta = meta;
        self.pages.free = Some(Free { set: free, list });
        Ok(())
    }

    /// Writes pages in the file, with the consecutive ones together.
    fn write_pages(&mut self, pages: &mut BTreeMap<PageId, Page>) -> Result<(), Error> {
        let old = self.pages.meta;
        let size = old.page_size;
        let mut end = self.pages.file.size()?;
        let mut run: Vec<u8> = Vec::new();
        let mut place = 0;
        for (&id, page) in pages {
            let bytes = Rc::make_mut(&mut page.0);
            bytes[size - TRAILER..].copy_from_slice(&(old.transaction + 1).to_le_bytes());
            let sum = checksum(&[&id.to_le_bytes(), &bytes[4..]]);
            bytes[..4].copy_from_slice(&sum.to_le_bytes());
            let start = id as usize * size;
            if start != place + run.len() || run.len() + size > MAX_WRITE {
                self.write_run(place, &mut run, &mut end)?;
                place = start;
            }
            run.extend_from_slice(bytes);
        }
        self.write_run(place, &mut run, &mut end)?;
        // The last pages may not be in use after all.
        let needed = self.count as usize * size;
        if end < needed {
            self.pages.file.set_size(needed)?;
        }
        Ok(())
    }

    /// Writes at `place`, and leaves `run` empty. `end` is the size of the file.
    fn write_run(&self, place: usize, run: &mut Vec<u8>, end: &mut usize) -> Result<(), Error> {
        let file = &self.pages.file;
        if place > *end {
            file.set_size(place)?;
            *end = place;
        }
        let size = run.len();
        let after = place + size;
        if after > *end {
            // All at once takes less than doing it again later.
            run.resize(after.next_multiple_of(GROWTH) - place, 0);
            let result = file.write_at(place, &*run);
            *end = place + run.len();
            if result == Err(crate::Error::Full) {
                run.truncate(size);
                file.write_at(place, &*run)?;
                *end = after;
            } else {
                result?;
            }
        } else if size > 0 {
            file.write_at(place, &*run)?;
        }
        run.clear();
        Ok(())
    }
}

impl Source for Writing<'_> {
    fn page(&self, id: PageId) -> Result<Page, Error> {
        match self.dirty.get(&id) {
            Some(page) => Ok(page.clone()),
            None => self
                .pages
                .page(id, self.count, self.pages.meta.transaction + 1),
        }
    }

    fn page_size(&self) -> usize {
        self.pages.meta.page_size
    }

    fn root(&self) -> PageId {
        self.root
    }
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.pages.file.leave();
    }
}

impl Meta {
    fn read(bytes: &[u8; META_SIZE]) -> Result<Self, Error> {
        const WRONG: Error = Error::Corrupt("the meta page is wrong");
        let u32_at = |place: usize| {
            let bytes = bytes[place..].first_chunk().copied();
            bytes.map_or(0, u32::from_le_bytes)
        };
        let u64_at = |place: usize| u64::from(u32_at(place)) | u64::from(u32_at(place + 4)) << 32;
        if bytes[..8] != MAGIC {
            return Err(Error::NotADatabase);
        }
        if u32_at(72) != checksum(&[&bytes[..72]]) {
            return Err(WRONG);
        }
        if u32_at(8) != VERSION {
            return Err(Error::Version(u32_at(8)));
        }
        if u32_at(140) != checksum(&[&bytes[76..140]]) {
            return Err(WRONG);
        }
        let meta = Self {
            page_size: u32_at(12) as usize,
            transaction: u64_at(16),
            root: u64_at(24),
            free_list: u64_at(32),
            pages: u64_at(40),
            free: u64_at(48) + u64_at(56),
            list_pages: u64_at(64),
            features: [76, 84, 92].map(u64_at),
            user_version: u64_at(100),
        };
        let is_right = PAGE_SIZES.contains(&meta.page_size)
            && meta.page_size.is_power_of_two()
            && (META_PAGES..1 << 40).contains(&meta.pages)
            && meta.root < meta.pages
            && meta.free_list < meta.pages;
        match meta.features[2] {
            _ if !is_right => Err(WRONG),
            0 => Ok(meta),
            _ => Err(Error::Version(VERSION)),
        }
    }

    /// Writes it at the start of `page`.
    fn write(&self, page: &mut [u8]) {
        page[..8].copy_from_slice(&MAGIC);
        page[8..12].copy_from_slice(&VERSION.to_le_bytes());
        page[12..16].copy_from_slice(&(self.page_size as u32).to_le_bytes());
        let numbers = [
            (16, self.transaction),
            (24, self.root),
            (32, self.free_list),
            (40, self.pages),
            (48, self.free),
            (56, 0), // none has to wait
            (64, self.list_pages),
            (76, self.features[0]),
            (84, self.features[1]),
            (92, self.features[2]),
            (100, self.user_version),
        ];
        for (place, number) in numbers {
            page[place..place + 8].copy_from_slice(&number.to_le_bytes());
        }
        for (place, part) in [(72, 0..72), (140, 76..140)] {
            let sum = checksum(&[&page[part]]);
            page[place..place + 4].copy_from_slice(&sum.to_le_bytes());
        }
    }
}

/// The last pages that have been used. When `new` has half of them, it becomes `old`, and what was there is forgotten.
#[derive(Default)]
struct Cache {
    new: BTreeMap<PageId, Page>,
    old: BTreeMap<PageId, Page>,
}

impl Cache {
    fn get(&mut self, id: PageId) -> Option<Page> {
        if let Some(page) = self.new.get(&id) {
            return Some(page.clone());
        }
        let page = self.old.remove(&id)?;
        self.new.insert(id, page.clone());
        Some(page)
    }

    fn put(&mut self, id: PageId, page: Page, max: usize) {
        self.old.remove(&id);
        if self.new.len() >= max / 2 && !self.new.contains_key(&id) {
            self.old = core::mem::take(&mut self.new);
        }
        self.new.insert(id, page);
    }
}
