//! The engine of the databases: compared with goisam, with a simple map, and cutting the power.

use super::{
    Error as SystemError, abi,
    db::{
        Error, Kind, Value, key,
        pages::{Page, Pages, Source, Writing},
        record::{Field, Layout},
        tree::{self, Cursor},
    },
};
use file::Cut;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

/// The files of the board, with the same rules as those of the kernel.
pub mod file {
    use super::*;

    const BLOCK: usize = 512;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Cut {
        Before,
        /// It is left with anything.
        Halfway,
        /// It is written, but nobody gets to know.
        After,
    }

    #[derive(Default)]
    pub struct Content {
        pub bytes: Vec<u8>,
        /// How many have it to read; `usize::MAX` if somebody has it to write.
        holders: usize,
    }

    thread_local! {
        static FILES: RefCell<HashMap<String, Rc<RefCell<Content>>>> = RefCell::default();
        /// Blocks that can still be written before the power is cut.
        pub static WRITES_LEFT: Cell<usize> = const { Cell::new(usize::MAX) };
        /// The largest size of a file.
        pub static MAX_SIZE: Cell<usize> = const { Cell::new(64 << 20) };
        /// What happens to the block that is being written at that moment.
        pub static CUT: Cell<Cut> = const { Cell::new(Cut::Before) };
        pub static READS: Cell<usize> = const { Cell::new(0) };
        pub static WRITES: Cell<usize> = const { Cell::new(0) };
    }

    pub struct Editable {
        content: Rc<RefCell<Content>>,
        access: Cell<usize>,
    }

    pub fn content(path: &str) -> Rc<RefCell<Content>> {
        FILES.with_borrow_mut(|files| files.entry(path.into()).or_default().clone())
    }

    /// Spends blocks, and tells how many of them are written.
    fn spend(count: usize) -> usize {
        let done = count.min(WRITES_LEFT.get());
        if WRITES_LEFT.get() != usize::MAX {
            WRITES_LEFT.set(WRITES_LEFT.get() - done);
        }
        done
    }

    impl Editable {
        pub fn open(path: &str) -> Result<Self, SystemError> {
            Ok(Self {
                content: content(path),
                access: Cell::new(abi::LOCK_NONE),
            })
        }

        pub fn size(&self) -> Result<usize, SystemError> {
            Ok(self.content.borrow().bytes.len())
        }

        pub fn read_at(&self, position: usize, buffer: &mut [u8]) -> Result<usize, SystemError> {
            assert_ne!(self.access.get(), abi::LOCK_NONE, "reading out of turn");
            READS.set(READS.get() + 1);
            let content = self.content.borrow();
            let rest = content.bytes.get(position..).unwrap_or_default();
            let count = rest.len().min(buffer.len());
            buffer[..count].copy_from_slice(&rest[..count]);
            Ok(count)
        }

        pub fn write_at(
            &self,
            position: usize,
            content: impl AsRef<[u8]>,
        ) -> Result<(), SystemError> {
            assert_eq!(self.access.get(), abi::LOCK_WRITE, "writing out of turn");
            WRITES.set(WRITES.get() + 1);
            let new = content.as_ref();
            let bytes = &mut self.content.borrow_mut().bytes;
            let room = bytes.len().checked_sub(position);
            let (here, beyond) = new.split_at(new.len().min(room.ok_or(SystemError::Invalid)?));
            if bytes.len() + beyond.len() > MAX_SIZE.get() {
                return Err(SystemError::Full);
            }
            // What is added is there when its last block has been written.
            if !beyond.is_empty() {
                let count = beyond.len().div_ceil(BLOCK) + 1;
                if spend(count) < count {
                    return Err(SystemError::Card);
                }
            }
            let is_after = CUT.get() == Cut::After;
            for (index, block) in here.chunks(BLOCK).enumerate() {
                let old = &mut bytes[position + index * BLOCK..][..block.len()];
                let is_cut = spend(1) == 0;
                if is_cut && CUT.replace(Cut::Before) == Cut::Halfway {
                    old[block.len() / 16..].fill(0x5A);
                    return Err(SystemError::Card);
                }
                if is_cut && !is_after {
                    return Err(SystemError::Card);
                }
                old.copy_from_slice(block);
                if is_cut {
                    return Err(SystemError::Card);
                }
            }
            bytes.extend(beyond);
            Ok(())
        }

        pub fn set_size(&self, size: usize) -> Result<(), SystemError> {
            assert_eq!(self.access.get(), abi::LOCK_WRITE, "writing out of turn");
            if size > MAX_SIZE.get() {
                return Err(SystemError::Full);
            }
            if spend(2) < 2 {
                return Err(SystemError::Card);
            }
            self.content.borrow_mut().bytes.resize(size, 0);
            Ok(())
        }

        pub fn take(&self, access: usize, _timeout_ms: u32) -> Result<(), SystemError> {
            assert_eq!(self.access.get(), abi::LOCK_NONE, "it already has it");
            let holders = &mut self.content.borrow_mut().holders;
            *holders = match (access, *holders) {
                (abi::LOCK_WRITE, 0) => usize::MAX,
                (abi::LOCK_READ, count) if count != usize::MAX => count + 1,
                _ => return Err(SystemError::Timeout),
            };
            self.access.set(access);
            Ok(())
        }

        pub fn leave(&self) {
            let holders = &mut self.content.borrow_mut().holders;
            match self.access.replace(abi::LOCK_NONE) {
                abi::LOCK_WRITE => *holders = 0,
                abi::LOCK_READ => *holders -= 1,
                _ => panic!("it does not have it"),
            }
        }
    }
}

const PATH: &str = "test.db";

/// An empty database with pages of another size, like those that goisam can make.
fn create(page_size: usize) {
    file::content(PATH).borrow_mut().bytes.clear();
    Pages::open(PATH, 0).unwrap();
    let content = file::content(PATH);
    let bytes = &mut content.borrow_mut().bytes;
    let mut meta = bytes[..512].to_vec();
    meta[12..16].copy_from_slice(&(page_size as u32).to_le_bytes());
    let sum = super::db::checksum(&[&meta[..72]]);
    meta[72..76].copy_from_slice(&sum.to_le_bytes());
    bytes.clear();
    bytes.resize(2 * page_size, 0);
    for page in bytes.chunks_mut(page_size) {
        page[..512].copy_from_slice(&meta);
    }
}

pub struct Random(pub u64);

/// Keys of the small pages that only differ at the end: then, those of the interior pages are long too.
const LONG: std::ops::Range<usize> = 60..129;

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 16
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }

    /// Short keys that repeat, and a few that are as long as they can be.
    fn key(&mut self, max: usize) -> Vec<u8> {
        let number = self.below(3_000) as u32;
        if max == LONG.end - 1 {
            let size = LONG.start + number as usize * 7 % LONG.len();
            return [&vec![0; size - 4][..], &number.to_be_bytes()].concat();
        }
        let size = match self.below(12) {
            0 => max,
            1 => max / 2,
            _ => 4 + number as usize % 20,
        };
        let mut key = number.to_be_bytes().repeat(size.div_ceil(4));
        key.truncate(size);
        key
    }

    fn value(&mut self) -> Vec<u8> {
        let size = match self.below(20) {
            0 => self.below(40_000),
            1..4 => self.below(1_500),
            _ => self.below(80),
        };
        vec![self.next() as u8; size]
    }
}

type Map = BTreeMap<Vec<u8>, Vec<u8>>;

/// Everything that a tree has, read in both directions.
fn all(source: &impl Source, root: u64) -> Map {
    let mut cursor = Cursor::new(source, root);
    let mut entries = Vec::new();
    let mut is_there = cursor.first().unwrap();
    while is_there {
        entries.push((
            cursor.key().unwrap().to_vec(),
            cursor.value().unwrap().unwrap(),
        ));
        is_there = cursor.next().unwrap();
    }
    assert!(entries.is_sorted_by(|a, b| a.0 < b.0));
    let mut is_there = cursor.last().unwrap();
    for (key, _) in entries.iter().rev() {
        assert!(is_there && cursor.key() == Some(key));
        is_there = cursor.previous().unwrap();
    }
    assert!(!is_there && cursor.key().is_none());
    entries.into_iter().collect()
}

/// Checks that each page is used once, free or lost, and that none is lost.
fn check(pages: &mut Pages, roots: impl Fn(u64) -> Vec<u64>) -> Result<(), Error> {
    let mut reading = pages.read()?;
    let mut seen = BTreeSet::new();
    for root in roots(reading.root()) {
        tree::check(&reading, root, &mut seen)?;
    }
    assert_eq!(reading.lost_pages(&seen)?, 0);
    Ok(())
}

/// Something at random, in the tree and in the map.
fn change(random: &mut Random, writing: &mut Writing, root: &mut u64, map: &mut Map) {
    let max = tree::max_key(writing.page_size());
    let key = random.key(max);
    if random.below(5) < 2 {
        let was_there = tree::remove(writing, root, &key).unwrap();
        assert_eq!(was_there, map.remove(&key).is_some());
    } else {
        let value = random.value();
        tree::put(writing, root, &key, &value).unwrap();
        map.insert(key, value);
    }
}

#[test]
fn trees_keep_what_a_map_keeps() {
    for (seed, page_size, cache, changes) in [
        (1, 4096, 1 << 20, usize::MAX),
        // With hardly any memory, pages come and go.
        (2, 4096, 16 << 10, 20_000),
        (3, 1024, 1 << 20, 50_000),
        (4, 512, 1 << 20, usize::MAX),
        (5, 512, 8 << 10, 10_000),
        (6, 65_536, 1 << 20, usize::MAX),
    ] {
        create(page_size);
        let mut random = Random(seed * 7_919);
        let mut pages = Pages::open(PATH, 0).unwrap();
        pages.set_memory(cache, changes);
        // Another program that has the same file open.
        let mut other = Pages::open(PATH, 0).unwrap();
        let mut map = Map::new();
        for round in 0..60 {
            let pages = if round % 3 == 2 {
                &mut other
            } else {
                &mut pages
            };
            let is_kept = random.below(6) > 0;
            let mut new = map.clone();
            let mut writing = pages.write().unwrap();
            let mut root = writing.root();
            if round % 25 == 24 {
                tree::clear(&mut writing, &mut root).unwrap();
                new.clear();
            }
            for _ in 0..random.below(200) {
                change(&mut random, &mut writing, &mut root, &mut new);
            }
            writing.set_root(root);
            assert!(all(&writing, root) == new);
            if is_kept {
                writing.commit().unwrap();
                map = new;
            } else {
                drop(writing);
            }
            check(pages, |root| vec![root]).unwrap();
            let reading = pages.read().unwrap();
            assert!(all(&reading, reading.root()) == map, "round {round}");
            let mut cursor = Cursor::new(&reading, reading.root());
            for _ in 0..50 {
                let key = random.key(tree::max_key(page_size));
                let found = tree::get(&reading, reading.root(), &key).unwrap();
                assert_eq!(found.as_ref(), map.get(&key));
                let next = map.range(key.clone()..).next();
                assert_eq!(cursor.seek(&key).unwrap(), next.is_some());
                assert_eq!(cursor.key(), next.map(|(key, _)| &key[..]));
                let previous = map.range(..key.clone()).next_back();
                assert_eq!(cursor.seek_before(&key).unwrap(), previous.is_some());
                assert_eq!(cursor.key(), previous.map(|(key, _)| &key[..]));
            }
        }
        // Everything can be removed one by one.
        let mut writing = pages.write().unwrap();
        let mut root = writing.root();
        for key in map.keys() {
            assert!(tree::remove(&mut writing, &mut root, key).unwrap());
        }
        assert_eq!(root, 0);
        writing.set_root(root);
        writing.commit().unwrap();
        check(&mut pages, |_| Vec::new()).unwrap();
    }
}

#[test]
fn pages_with_few_keys_are_shared_out() {
    create(512);
    // With these numbers, the page above also has to be split once, as its new key is longer.
    let mut random = Random(14);
    let mut pages = Pages::open(PATH, 0).unwrap();
    let mut map = Map::new();
    for round in 0..20_000 {
        let mut writing = pages.write().unwrap();
        let mut root = writing.root();
        // It grows for a while, and then it shrinks.
        let removals = if round / 100 % 2 == 0 { 2 } else { 8 };
        for _ in 0..1 + random.below(8) {
            let key = random.key(LONG.end - 1);
            if random.below(10) < removals {
                // One that is there, if there is any.
                let next = map.range(key..).next();
                if let Some(key) = next.map(|(key, _)| key.clone()) {
                    assert!(tree::remove(&mut writing, &mut root, &key).unwrap());
                    map.remove(&key);
                }
            } else {
                tree::put(&mut writing, &mut root, &key, b"value").unwrap();
                map.insert(key, b"value".into());
            }
        }
        writing.set_root(root);
        writing.commit().unwrap();
        check(&mut pages, |root| vec![root]).unwrap();
        if round % 100 == 0 {
            let reading = pages.read().unwrap();
            assert!(all(&reading, reading.root()) == map);
        }
    }
}

#[test]
fn keys_in_order_fill_the_pages() {
    let mut pages = Pages::open(PATH, 0).unwrap();
    let mut writing = pages.write().unwrap();
    let mut root = 0;
    for number in 0..20_000_u64 {
        tree::put(&mut writing, &mut root, &number.to_be_bytes(), &[7; 50]).unwrap();
    }
    let shape = tree::check(&writing, root, &mut BTreeSet::new()).unwrap();
    // 64 bytes each one, in pages of 4072.
    assert_eq!(
        (shape.entries, shape.leaves),
        (20_000, 20_000_usize.div_ceil(63))
    );
    writing.set_root(root);
    writing.commit().unwrap();

    // One of them only reads and writes what is needed.
    let start = file::WRITES.get();
    let mut writing = pages.write().unwrap();
    tree::put(&mut writing, &mut root, &5_u64.to_be_bytes(), b"new").unwrap();
    writing.set_root(root);
    writing.commit().unwrap();
    assert!(
        file::WRITES.get() - start <= 3,
        "{}",
        file::WRITES.get() - start
    );
    let size = file::content(PATH).borrow().bytes.len();
    for _ in 0..200 {
        let mut writing = pages.write().unwrap();
        tree::put(&mut writing, &mut root, &5_u64.to_be_bytes(), b"newer").unwrap();
        writing.set_root(root);
        writing.commit().unwrap();
    }
    // The old pages are used again.
    assert_eq!(file::content(PATH).borrow().bytes.len(), size);

    // Nothing is written if nothing changes, and the first read of each transaction is only that of the meta pages.
    let (reads, writes) = (file::READS.get(), file::WRITES.get());
    pages.write().unwrap().commit().unwrap();
    let reading = pages.read().unwrap();
    assert_eq!(
        tree::get(&reading, root, &5_u64.to_be_bytes())
            .unwrap()
            .unwrap(),
        b"newer"
    );
    assert_eq!((file::READS.get() - reads, file::WRITES.get()), (4, writes));
}

#[test]
fn a_power_cut_leaves_a_whole_transaction_or_none() {
    let mut random = Random(99);
    let mut map = Map::new();
    Pages::open(PATH, 0).unwrap();
    for round in 0..24 {
        let seed = random.next() | 1;
        let start = file::content(PATH).borrow().bytes.clone();
        // The same transaction, with the power cut each time one block later.
        for writes in 0.. {
            file::content(PATH).borrow_mut().bytes.clone_from(&start);
            let mut pages = Pages::open(PATH, 0).unwrap();
            // Some of them have to write before the end.
            pages.set_memory(1 << 20, if round % 2 == 0 { usize::MAX } else { 30_000 });
            let cut = [Cut::Before, Cut::Halfway, Cut::After][(round + writes) % 3];
            let (new, is_done) = change_and_cut(&mut pages, seed, &map, writes, cut);
            let mut now = after_cut(&map, &new, is_done);
            // The power is cut again as soon as it is back.
            if !is_done && writes % 2 == 0 {
                let mut pages = Pages::open(PATH, 0).unwrap();
                let writes = random.below(writes + 5);
                let (new, is_done) = change_and_cut(&mut pages, seed + 2, &now, writes, cut);
                now = after_cut(&now, &new, is_done);
            }
            // The same program can go on, if it was only an error of the card, and another one too.
            for pages in [&mut pages, &mut Pages::open(PATH, 0).unwrap()] {
                let mut writing = pages.write().unwrap();
                let mut root = writing.root();
                assert!(all(&writing, root) == now);
                let value = vec![random.next() as u8; 9_000];
                tree::put(&mut writing, &mut root, b"after", &value).unwrap();
                now.insert(b"after".into(), value);
                writing.set_root(root);
                writing.commit().unwrap();
                check(pages, |root| vec![root]).unwrap();
            }
            if is_done {
                map = now;
                break;
            }
        }
    }
}

/// Changes some things, with the power cut after some blocks. Returns what there should be, and whether it is known to
/// be there.
fn change_and_cut(pages: &mut Pages, seed: u64, map: &Map, writes: usize, cut: Cut) -> (Map, bool) {
    let (mut random, mut new) = (Random(seed), map.clone());
    file::WRITES_LEFT.set(writes);
    file::CUT.set(cut);
    let result = (|| {
        let mut writing = pages.write()?;
        let mut root = writing.root();
        for _ in 0..1 + random.below(25) {
            let (key, value) = (random.key(1024), random.value());
            if random.below(3) == 0 {
                tree::remove(&mut writing, &mut root, &key)?;
                new.remove(&key);
            } else {
                tree::put(&mut writing, &mut root, &key, &value)?;
                new.insert(key, value);
            }
        }
        writing.set_root(root);
        writing.commit()
    })();
    file::WRITES_LEFT.set(usize::MAX);
    file::CUT.set(Cut::Before);
    if result.is_err() {
        assert_eq!(result, Err(Error::File(SystemError::Card)));
    }
    (new, result.is_ok())
}

/// Checks the file after a cut, and returns what it has: everything or nothing of the last transaction.
fn after_cut(old: &Map, new: &Map, is_done: bool) -> Map {
    let mut pages = Pages::open(PATH, 0).unwrap();
    check(&mut pages, |root| vec![root]).unwrap();
    let reading = pages.read().unwrap();
    let now = all(&reading, reading.root());
    assert!(now == *new || now == *old && !is_done);
    now
}

#[test]
fn a_power_cut_while_creating_it_leaves_nothing() {
    for writes in 0..40 {
        file::content(PATH).borrow_mut().bytes.clear();
        file::WRITES_LEFT.set(writes);
        let result = Pages::open(PATH, 0).err();
        file::WRITES_LEFT.set(usize::MAX);
        let size = file::content(PATH).borrow().bytes.len();
        assert!(result.is_none() || size == 0);
        Pages::open(PATH, 0).unwrap().write().unwrap();
    }
}

#[test]
fn pages_are_joined_when_they_are_left_empty() {
    for page_size in [512, 4096] {
        create(page_size);
        let mut pages = Pages::open(PATH, 0).unwrap();
        let mut writing = pages.write().unwrap();
        let mut root = 0;
        for number in 0..10_000_u32 {
            tree::put(&mut writing, &mut root, &number.to_be_bytes(), &[7; 30]).unwrap();
        }
        let shape =
            |writing: &Writing, root| tree::check(writing, root, &mut BTreeSet::new()).unwrap();
        let full = shape(&writing, root);
        for number in (0..10_000_u32).filter(|number| number % 20 != 0) {
            assert!(tree::remove(&mut writing, &mut root, &number.to_be_bytes()).unwrap());
        }
        let left = shape(&writing, root);
        assert_eq!(left.entries, 500);
        // They would fit in a twentieth of the pages.
        assert!(left.leaves * 10 <= full.leaves, "{left:?} {full:?}");
    }
}

/// A page of a file, without its last bytes.
fn page(kind: u8, cells: &[&[u8]]) -> Vec<u8> {
    let mut page = vec![0; 504];
    let cells: Vec<_> = cells.iter().map(|&cell| cell.into()).collect();
    super::db::node::build(&mut page, kind, &cells);
    page
}

#[test]
fn cells_that_go_out_of_their_page_are_found() {
    let cell = |key: u16, value: u16| {
        let sizes = [key.to_le_bytes(), value.to_le_bytes()].concat();
        [&sizes[..], b"abcdef"].concat()
    };
    let right = page(1, &[&cell(2, 4), &cell(3, 3)]);
    assert_eq!(tree::check_page(&right), Ok(()));
    // The first one is at the end of the page, and the other one makes up for what it has too much.
    for (first, second) in [
        ((2, 5), (3, 2)),
        ((60_000, 4), (3, 3)),
        ((2, 0x8004), (3, 3)),
    ] {
        let wrong = page(1, &[&cell(first.0, first.1), &cell(second.0, second.1)]);
        assert!(tree::check_page(&wrong).is_err(), "{first:?} {second:?}");
    }
    assert!(tree::check_page(&page(7, &[&cell(2, 4)])).is_err());
    let mut wrong = right;
    wrong[12] += 1; // what all of them take up
    assert!(tree::check_page(&wrong).is_err());
}

#[test]
fn wrong_large_values_are_found() {
    /// Pages that are not in any file.
    struct Made(BTreeMap<u64, Page>);

    impl Source for Made {
        fn page(&self, id: u64) -> Result<Page, Error> {
            self.0
                .get(&id)
                .cloned()
                .ok_or(Error::Corrupt("there is no page"))
        }

        fn page_size(&self) -> usize {
            512
        }

        fn root(&self) -> u64 {
            2
        }
    }

    // Two pages are needed: each one has 488 bytes.
    let read = |size: u32, links: [u64; 2], kind: u8| {
        let reference = [&size.to_le_bytes()[..], &3_u64.to_le_bytes()].concat();
        let leaf = page(1, &[&[&[1, 0, 12, 0x80, b'k'][..], &reference].concat()]);
        let mut pages = vec![(2, leaf)];
        for (id, next) in [3, 4].into_iter().zip(links) {
            let mut part = vec![9; 504];
            part[4] = kind;
            part[8..16].copy_from_slice(&next.to_le_bytes());
            pages.push((id, part));
        }
        let with_end = |body: Vec<u8>| Page::new([body, vec![0; 8]].concat());
        let pages = pages.into_iter().map(|(id, body)| (id, with_end(body)));
        tree::get(&Made(pages.collect()), 2, b"k")
    };
    assert_eq!(read(600, [4, 0], 3), Ok(Some(vec![9; 600])));
    for (size, links, kind) in [
        (600, [4, 4], 3),
        (600, [0, 0], 3),
        (400, [4, 0], 3),
        (1_000, [4, 0], 3),
        (600, [3, 0], 3),
        (0, [0, 0], 3),
        (u32::MAX, [4, 3], 3),
        (600, [4, 0], 1),
    ] {
        assert!(read(size, links, kind).is_err(), "{size} {links:?} {kind}");
    }
}

#[test]
fn a_full_card_changes_nothing() {
    let mut pages = Pages::open(PATH, 0).unwrap();
    file::MAX_SIZE.set(300_000);
    let mut map = Map::new();
    let mut failures = 0;
    for number in 0..200_u32 {
        let mut writing = pages.write().unwrap();
        let mut root = writing.root();
        tree::put(&mut writing, &mut root, &number.to_be_bytes(), &[3; 3_000]).unwrap();
        writing.set_root(root);
        match writing.commit() {
            Ok(()) => drop(map.insert(number.to_be_bytes().to_vec(), vec![3; 3_000])),
            Err(error) => {
                assert_eq!(error, Error::File(SystemError::Full));
                failures += 1;
            }
        }
    }
    assert!(failures > 0 && map.len() > 50, "{}", map.len());
    check(&mut pages, |root| vec![root]).unwrap();
    // There is always room to remove something, as some pages are free.
    let mut writing = pages.write().unwrap();
    let mut root = writing.root();
    assert!(all(&writing, root) == map);
    tree::clear(&mut writing, &mut root).unwrap();
    writing.set_root(root);
    writing.commit().unwrap();
}

#[test]
fn programs_take_turns_with_a_database() {
    let [mut one, mut two, mut three] = [(); 3].map(|_| Pages::open(PATH, 0).unwrap());
    let busy = Error::File(SystemError::Timeout);
    let reading = one.read().unwrap();
    let also = two.read().unwrap();
    assert_eq!(three.write().err(), Some(busy.clone()));
    drop((reading, also));
    let writing = three.write().unwrap();
    assert_eq!(one.read().err(), Some(busy.clone()));
    assert_eq!(two.write().err(), Some(busy));
    drop(writing);
    assert!(one.write().is_ok());
}

#[test]
fn damaged_databases_give_errors() {
    let original = include_bytes!("../db/goisam.db");
    let mut random = Random(5);
    let read = |bytes: Vec<u8>| -> Result<(), Error> {
        file::content(PATH).borrow_mut().bytes = bytes;
        let mut pages = Pages::open(PATH, 0)?;
        let catalog = {
            let reading = pages.read()?;
            let mut cursor = Cursor::new(&reading, reading.root());
            let mut is_there = cursor.first()?;
            while is_there {
                cursor.value()?;
                is_there = cursor.next()?;
            }
            reading.root()
        };
        let mut reading = pages.read()?;
        let mut seen = BTreeSet::new();
        tree::check(&reading, catalog, &mut seen)?;
        for root in 2..40 {
            let _ = tree::check(&reading, root, &mut BTreeSet::new());
        }
        let _ = reading.lost_pages(&seen);
        drop(reading);
        let mut writing = pages.write()?;
        for root in 2..40 {
            let mut root = root;
            for _ in 0..5 {
                let _ = tree::put(&mut writing, &mut root, &random.key(200), &[1; 100]);
                let _ = tree::remove(&mut writing, &mut root, &random.key(200));
            }
        }
        let _ = writing.commit();
        Ok(())
    };
    let mut read = read;
    read(original.to_vec()).unwrap();
    for cut in [0, 1, 143, 144, 1023, 1024, 1168, 5_000] {
        let result = read(original[..cut].to_vec());
        assert_eq!(result.is_ok(), cut == 0, "{cut}"); // an empty one is a new one
    }
    assert_eq!(read(vec![b'x'; 9_000]), Err(Error::NotADatabase));
    let mut random = Random(6);
    for _ in 0..3_000 {
        let mut bytes = original.to_vec();
        let page = random.below(bytes.len() / 1024);
        for _ in 0..1 + random.below(3) {
            let place = match random.below(2) {
                0 => random.below(40),
                _ => random.below(1024),
            };
            bytes[page * 1024 + place] = random.next() as u8;
        }
        if random.below(4) > 0 {
            // As if somebody had done it on purpose: the checksums are right.
            let sum = |pieces: &[&[u8]]| super::db::checksum(pieces).to_le_bytes();
            let bytes = &mut bytes[page * 1024..][..1024];
            if page < 2 {
                let (first, second) = (sum(&[&bytes[..72]]), sum(&[&bytes[76..140]]));
                bytes[72..76].copy_from_slice(&first);
                bytes[140..144].copy_from_slice(&second);
            } else {
                let right = sum(&[&(page as u64).to_le_bytes(), &bytes[4..]]);
                bytes[..4].copy_from_slice(&right);
            }
        }
        let _ = read(bytes);
    }
}

fn unhex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    let bytes = digits.map(|pair| u8::from_str_radix(str::from_utf8(pair).unwrap(), 16).unwrap());
    bytes.collect()
}

#[test]
fn keys_and_records_are_those_of_goisam() {
    let vectors = include_str!("../db/vectors.txt");
    let mut kinds = BTreeSet::new();
    let mut records = Vec::new();
    for line in vectors.lines().skip(1) {
        if let Some(sum) = line.strip_prefix("fold ") {
            let mut all = String::new();
            for letter in '\0'..'\u{11000}' {
                all += &super::db::fold(&letter.to_string());
                all.push('\n');
            }
            let found = format!("{:08x}", super::db::checksum(&[all.as_bytes()]));
            assert_eq!(found, sum);
            continue;
        }
        let parts: Vec<_> = line.split('\t').collect();
        if let ["record", bytes] = parts[..] {
            records.push(unhex(bytes));
            continue;
        }
        let ["key", text, kind, flags, bytes] = parts[..] else {
            panic!("{line}");
        };
        let kind = Kind::from_number(kind.parse().unwrap()).unwrap();
        kinds.insert(kind as u8);
        let flags: u8 = flags.parse().unwrap();
        let (_, text) = text.split_once(':').unwrap_or(("", ""));
        let value = match kind {
            _ if line.starts_with("key\tnull") => Value::Null,
            Kind::Int => Value::Int(text.parse().unwrap()),
            Kind::Unsigned => Value::Unsigned(text.parse().unwrap()),
            Kind::Float => Value::Float(text.parse().unwrap()),
            Kind::Text => Value::Text(text.into()),
            Kind::Bytes => Value::Bytes(unhex(text)),
            Kind::Bool => Value::Bool(text == "true"),
        };
        let field = key::Field {
            name: "x".into(),
            kind,
            is_descending: flags & 1 != 0,
            is_nullable: flags & 2 != 0,
            is_text: flags & 4 != 0,
        };
        let encoded = key::encode(&[field.clone()], &[value.clone()]).unwrap();
        assert_eq!(encoded, unhex(bytes), "{line}");
        let with_more = [&encoded[..], b"more"].concat();
        let (values, rest) = key::decode(&[field.clone()], &with_more).unwrap();
        assert_eq!(rest, b"more");
        // What has been simplified, and -0 and NaN, do not come back the same, but give the same key.
        assert_eq!(
            key::encode(&[field.clone()], &values).unwrap(),
            encoded,
            "{line}"
        );
        if !field.is_text && !["-0", "NaN"].contains(&text) {
            assert_eq!(values, [value], "{line}");
        }
    }
    assert_eq!(kinds.len(), 6);

    let mut values = vec![
        Value::Int(-5),
        Value::Text("àb".into()),
        Value::Unsigned(7),
        Value::Bytes(vec![1, 0]),
        Value::Float(2.25),
        Value::Bool(true),
        Value::Text(String::new()),
        Value::Int(9),
        Value::Text("end".into()),
    ];
    let fields = values.iter().enumerate().map(|(index, value)| Field {
        name: index.to_string(),
        kind: value.kind().unwrap(),
        is_nullable: index % 2 == 1,
    });
    let layout = Layout::new(258, fields.collect());
    assert_eq!(records.len(), 2);
    for record in &records {
        assert_eq!(layout.encode(&values).unwrap(), *record);
        assert_eq!(layout.decode(record).unwrap(), values);
        for size in 0..record.len() {
            assert!(layout.decode(&record[..size]).is_err());
        }
        for value in values.iter_mut().skip(1).step_by(2) {
            *value = Value::Null;
        }
    }
    values[0] = Value::Null;
    assert_eq!(layout.encode(&values), Err(Error::WrongType("0".into())));
    values[0] = Value::Bool(true);
    assert_eq!(layout.encode(&values), Err(Error::WrongType("0".into())));
}

#[test]
fn a_database_of_goisam_can_be_read_and_changed() {
    file::content(PATH).borrow_mut().bytes = include_bytes!("../db/goisam.db").to_vec();
    let mut pages = Pages::open(PATH, 0).unwrap();
    /// The numbers after `"Root":`, which are those of the table and its indexes.
    fn roots(definition: &[u8]) -> Vec<u64> {
        let text = str::from_utf8(definition).unwrap();
        let parts = text.split("\"Root\":").skip(1);
        let digits = parts.map(|part| part.split([',', '}']).next().unwrap());
        digits.map(|digits| digits.parse().unwrap()).collect()
    }
    let mut reading = pages.read().unwrap();
    let catalog = all(&reading, reading.root());
    let names: Vec<_> = catalog
        .keys()
        .map(|name| str::from_utf8(name).unwrap())
        .collect();
    assert_eq!(names, ["clients", "readings"]);
    let mut seen = BTreeSet::new();
    let mut trees = vec![reading.root()];
    trees.extend(catalog.values().flat_map(|definition| roots(definition)));
    let shapes: Vec<_> = trees
        .iter()
        .map(|&root| tree::check(&reading, root, &mut seen).unwrap())
        .collect();
    assert_eq!(reading.lost_pages(&seen).unwrap(), 0);
    // The catalog; the clients and their two indexes; the readings that are left, and theirs.
    let entries: Vec<_> = shapes.iter().map(|shape| shape.entries).collect();
    assert_eq!(entries, [2, 2, 2, 2, 41, 41]);
    assert!(shapes[1].overflows > 1);

    let field = |name: &str, kind, is_nullable| Field {
        name: name.into(),
        kind,
        is_nullable,
    };
    let layout = Layout::new(
        1,
        vec![
            field("id", Kind::Int, false),
            field("name", Kind::Text, false),
            field("city", Kind::Text, true),
            field("notes", Kind::Text, false),
        ],
    );
    let clients: Vec<_> = all(&reading, trees[1])
        .values()
        .map(|record| layout.decode(record).unwrap())
        .collect();
    let text = |text: &str| Value::Text(text.into());
    assert_eq!(
        clients,
        [
            vec![
                Value::Int(1),
                text("Àngels"),
                text("Vic"),
                text(&"long ".repeat(1000))
            ],
            vec![Value::Int(2), text("Biel"), Value::Null, text("")],
        ]
    );
    drop(reading);

    // Its free pages are used, and nothing else moves.
    let mut writing = pages.write().unwrap();
    let mut root = writing.root();
    tree::put(&mut writing, &mut root, b"other", &[5; 3_000]).unwrap();
    writing.set_root(root);
    writing.commit().unwrap();
    check(&mut pages, |root| {
        let mut all = vec![root];
        all.extend(&trees[1..]);
        all
    })
    .unwrap();
}
