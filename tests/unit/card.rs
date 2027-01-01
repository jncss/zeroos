//! Files on the card, starting from the one of "make qemu", and what is left after a power cut.

use crate::{
    Random,
    fat::{self, Error},
    sd::{BLOCK, Card, Disk},
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    process::Command,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Where the partition starts.
const PARTITION: usize = 1 << 20;

/// The kernel only has one card: the tests take turns.
static TURN: Mutex<()> = Mutex::new(());

fn insert() -> (Card, MutexGuard<'static, ()>) {
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let image = fs::read("build/sd.img").expect("build/sd.img, which \"make test\" creates");
    let card = Card(Arc::new(Mutex::new(Disk {
        image: Arc::new(image),
        changes: HashMap::new(),
        writes_left: usize::MAX,
    })));
    fat::mount(card.clone()).unwrap();
    (card, turn)
}

/// Every file of the card, with its content.
fn all_files() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut directories = vec![String::new()];
    while let Some(directory) = directories.pop() {
        for entry in fat::list(&directory).unwrap() {
            let path = format!("{directory}/{}", entry.name);
            if entry.is_directory {
                directories.push(path);
                continue;
            }
            let content = fat::read(&path).unwrap();
            assert_eq!(content.len(), entry.size, "{path}");
            files.insert(path, content);
        }
    }
    files
}

/// What another system says about the card.
fn check_from_outside(card: &Card) {
    let disk = card.0.lock().unwrap();
    let mut image = disk.image.to_vec();
    for (&number, block) in &disk.changes {
        let start = number as usize * BLOCK;
        image[start..start + BLOCK].copy_from_slice(block);
    }
    let path = "build/test-card.img";
    fs::write(path, &image[PARTITION..]).unwrap();
    let output = Command::new("fsck.fat")
        .args(["-n", path])
        .output()
        .unwrap();
    let _ = fs::remove_file(path);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "fsck.fat: {text}");
}

#[test]
fn files_are_written_and_read() {
    let (card, _turn) = insert();
    let mut expected = all_files();
    assert!(expected.contains_key("/examples/hello.elf"));
    let (_, free) = fat::usage().unwrap();

    fat::create_directory("/a directory").unwrap();
    assert_eq!(fat::create_directory("/A DIRECTORY"), Ok(false));
    let mut random = Random::new(4);
    for (number, size) in [0, 1, 511, 512, 513, 5_000, 300_000]
        .into_iter()
        .enumerate()
    {
        for name in ["short.txt", "Name that is long and has àccents.txt"] {
            // Those that start with a dot do not have a short name.
            let hidden = format!("/a directory/.{number}");
            assert_eq!(fat::write(&hidden, name.as_bytes(), None), Ok(true));
            expected.insert(hidden, name.into());

            let path = format!("/a directory/{number} {name}");
            let content = random.bytes(size);
            assert_eq!(fat::write(&path, &content, Some(1_800_000_000)), Ok(true));
            assert_eq!(fat::write(&path, &content, None), Ok(false));
            expected.insert(path, content);
        }
    }
    assert_eq!(all_files(), expected);
    assert_eq!(fat::read("/A Directory/5 SHORT.TXT").unwrap().len(), 5_000);

    // Longer, shorter, and in pieces.
    let path = "/a directory/5 short.txt";
    for size in [9_000, 100, 0, 2_000] {
        let content = random.bytes(size);
        fat::write(path, &content, None).unwrap();
        expected.insert(path.into(), content);
    }
    for size in [1, 47, 512, 3_000, 0, 70_000] {
        let more = random.bytes(size);
        fat::append(path, &more, None).unwrap();
        expected.get_mut(path).unwrap().extend(more);
    }
    assert_eq!(all_files(), expected);
    let file = fat::open(path).unwrap();
    assert_eq!(file.read(1_990, 20).unwrap(), expected[path][1_990..2_010]);
    assert_eq!(file.read(file.size - 5, 20).unwrap().len(), 5);

    // Whoever had it open cannot read what comes after it.
    fat::remove(path).unwrap();
    assert_eq!(file.read(0, 1), Err(Error::NotFound));
    expected.remove(path);
    let moved = "/programs/moved.txt";
    fat::rename("/a directory/3 short.txt", moved, false).unwrap();
    let content = expected.remove("/a directory/3 short.txt").unwrap();
    expected.insert(moved.into(), content);
    assert_eq!(
        fat::rename(moved, "/a directory/4 short.txt", false),
        Err(Error::Exists)
    );
    assert_eq!(all_files(), expected);
    check_from_outside(&card);

    assert_eq!(fat::remove_directory("/a directory"), Err(Error::NotEmpty));
    for path in expected.keys() {
        if path.starts_with("/a directory/") || path == moved {
            fat::remove(path).unwrap();
        }
    }
    fat::remove_directory("/a directory").unwrap();
    assert_eq!(fat::usage().unwrap().1, free);
    check_from_outside(&card);
}

#[test]
fn wrong_requests_change_nothing() {
    let (card, _turn) = insert();
    let expected = all_files();
    assert_eq!(fat::read("/nothing.txt"), Err(Error::NotFound));
    assert_eq!(fat::read("/programs"), Err(Error::NotAFile));
    assert_eq!(fat::remove("/programs"), Err(Error::NotAFile));
    assert_eq!(
        fat::write("/nothing/file.txt", b"x", None),
        Err(Error::NotFound)
    );
    let long = "x".repeat(256);
    for name in [
        ".", "..", "...", " a", "a.", "a:b", "a*", "a?", "a\"b", "a<b", "a|b", "a\\b", "a\nb", &long,
    ] {
        assert_eq!(
            fat::write(&format!("/{name}"), b"x", None),
            Err(Error::BadName),
            "{name}"
        );
    }
    assert_eq!(fat::replace("/config.txt", b"x"), Err(Error::DifferentSize));
    let (_, free) = fat::usage().unwrap();
    let too_large = vec![0; free as usize + 1];
    assert_eq!(fat::write("/large.bin", &too_large, None), Err(Error::Full));
    assert_eq!(fat::usage().unwrap().1, free);
    assert!(all_files() == expected);
    check_from_outside(&card);
}

#[test]
fn a_full_card_can_be_used_again() {
    let (card, _turn) = insert();
    let expected = all_files();
    let (_, free) = fat::usage().unwrap();
    fat::write("/large.bin", &vec![7; free as usize], None).unwrap();
    assert_eq!(fat::usage().unwrap().1, 0);
    assert_eq!(fat::write("/one.txt", b"x", None), Err(Error::Full));
    assert_eq!(
        fat::append("/config.txt", &[0; 40_000], None),
        Err(Error::Full)
    );
    check_from_outside(&card);
    fat::remove("/large.bin").unwrap();
    assert_eq!(all_files(), expected);
    assert_eq!(fat::usage().unwrap().1, free);
}

/// Does something as many times as needed, with the power cut each time one block later. `is_right`
/// tells whether the files can be like that: before, halfway or after it.
fn cut_power(
    card: &Card,
    action: impl Fn() -> Result<(), Error>,
    is_right: impl Fn(&BTreeMap<String, Vec<u8>>) -> bool,
) {
    let start = card.0.lock().unwrap().clone();
    for writes in 0.. {
        *card.0.lock().unwrap() = Disk {
            writes_left: writes,
            ..start.clone()
        };
        fat::mount(card.clone()).unwrap();
        let is_done = action().is_ok();
        // The power comes back.
        card.0.lock().unwrap().writes_left = usize::MAX;
        fat::mount(card.clone()).unwrap();
        let mut files = all_files();
        assert!(is_right(&files), "after {writes} blocks");
        // What is written from now on cannot break what there is.
        let content = Random::new(writes as u64).bytes(20_000);
        for path in ["/new 1.txt", "/new 2.txt"] {
            fat::write(path, &content, None).unwrap();
            files.insert(path.into(), content.clone());
        }
        fat::append("/new 1.txt", &content, None).unwrap();
        files.insert("/new 1.txt".into(), content.repeat(2));
        assert!(
            all_files() == files,
            "after {writes} blocks, and writing more"
        );
        if is_done {
            assert!(writes > 0);
            check_from_outside(card);
            return;
        }
    }
}

#[test]
fn a_power_cut_does_not_leave_files_halfway() {
    let (card, _turn) = insert();
    let mut random = Random::new(5);
    let [old, new] = [6_000, 9_000].map(|size| random.bytes(size));
    // Without the ones that take long to read each time.
    for path in all_files().keys() {
        if path.ends_with(".img") || path.starts_with("/examples/") {
            fat::remove(path).unwrap();
        }
    }
    fat::write("/state.txt", &old, None).unwrap();
    let before = all_files();
    let path = "/state.txt";
    // The other files are always the same.
    let is_right = |files: &BTreeMap<_, _>, valid: &[&[(&str, &[u8])]]| {
        valid.iter().any(|valid| {
            let mut expected = before.clone();
            expected.remove(path);
            let valid = valid
                .iter()
                .map(|&(path, content)| (path.into(), content.into()));
            expected.extend(valid);
            *files == expected
        })
    };

    let is_replaced = |files: &_| is_right(files, &[&[(path, &old)], &[(path, &new)]]);
    cut_power(
        &card,
        || fat::write(path, &new, None).map(|_| ()),
        is_replaced,
    );

    let reset = || {
        fat::mount(card.clone()).unwrap();
        for path in ["/new 1.txt", "/new 2.txt"] {
            fat::remove(path).unwrap();
        }
        let _ = fat::remove("/other name that is long.txt");
        fat::write(path, &old, None).unwrap();
    };
    reset();
    let longer = [&old[..], &new].concat();
    let is_longer = |files: &_| is_right(files, &[&[(path, &old)], &[(path, &longer)]]);
    cut_power(&card, || fat::append(path, &new, None), is_longer);

    reset();
    let is_removed = |files: &_| is_right(files, &[&[(path, &old)], &[]]);
    cut_power(&card, || fat::remove(path), is_removed);

    reset();
    let other = "/other name that is long.txt";
    let is_renamed = |files: &_| {
        let both: &[(&str, &[u8])] = &[(path, &old), (other, &old)];
        is_right(files, &[&both[..1], both, &both[1..]])
    };
    // With both names, what is left of the old one is removed by hand: writing goes on working.
    cut_power(&card, || fat::rename(path, other, false), is_renamed);
}

#[test]
fn a_damaged_card_does_not_break_the_kernel() {
    let (card, _turn) = insert();
    let start = card.0.lock().unwrap().clone();
    let mut random = Random::new(6);
    // The start of the partition, the table and the root directory.
    let first = PARTITION / BLOCK;
    for _ in 0..300 {
        let mut disk = start.clone();
        for _ in 0..1 + random.below(20) {
            let number =
                first + [random.below(2), random.below(40), random.below(1_100)][random.below(3)];
            let place = number * BLOCK;
            let old = <[u8; BLOCK]>::try_from(&disk.image[place..place + BLOCK]).unwrap();
            let block = disk.changes.entry(number as u32).or_insert(old);
            block[random.below(BLOCK)] = random.next() as u8;
        }
        *card.0.lock().unwrap() = disk;
        if fat::mount(card.clone()).is_ok() {
            // Whatever it answers.
            for path in ["", "/programs", "/examples"] {
                let _ = fat::list(path).map(|entries| entries.len());
            }
            let _ = fat::read("/examples/hello.elf");
            let _ = fat::write("/new.txt", &[1; 5_000], None);
        }
    }
}

#[test]
fn files_are_changed_in_place() {
    let (card, _turn) = insert();
    let (_, free) = fat::usage().unwrap();
    let mut random = Random::new(7);
    fat::create_directory("/edited").unwrap();
    let mut expected = all_files();
    let paths = ["/edited/one.bin", "/edited/Another with a long name.bin"];
    let mut files = Vec::new();
    for path in paths {
        // Two that see the same.
        files.push([path, path].map(|path| fat::edit(path, None).unwrap()));
        expected.insert(path.into(), Vec::new());
    }
    for step in 0..1_500 {
        let which = random.below(2);
        let (path, file) = (paths[which], &files[which][random.below(2)]);
        let content = expected.get_mut(path).unwrap();
        let size = content.len();
        match random.below(8) {
            0 => {
                let new = random.below(60_000);
                file.set_size(new, None).unwrap();
                content.resize(new, 0);
            }
            1 => {
                let more = random.bytes(3_000);
                fat::append(path, &more, None).unwrap();
                content.extend(more);
            }
            2 => assert_eq!(
                file.write(size + 1, b"x", None),
                Err(Error::BeyondEnd),
                "{step}"
            ),
            kind => {
                // Whole blocks, pieces of them, or at the end.
                let unit = if kind < 5 { BLOCK } else { 1 };
                let start = match kind {
                    3 | 6 => size,
                    _ => random.below(size + 1) / unit * unit,
                };
                let count = 1 + random.below(20);
                let count = count * if kind < 5 { BLOCK } else { 97 };
                let part = random.bytes(count);
                file.write(start, &part, None).unwrap();
                content.resize(size.max(start + part.len()), 0);
                content[start..start + part.len()].copy_from_slice(&part);
            }
        }
        for file in &files[which] {
            assert_eq!(file.size(), Ok(content.len()), "{step}");
            let start = random.below(content.len() + 1);
            let end = content.len().min(start + 5_000);
            assert!(file.read(start, 5_000).unwrap() == content[start..end]);
        }
        if step % 100 == 0 {
            assert!(all_files() == expected, "{step}");
            check_from_outside(&card);
        }
    }
    assert!(all_files() == expected);
    check_from_outside(&card);

    // With another name and in another directory, it is the same file.
    let moved = "/programs/Moved with a long name.bin";
    let [file, same] = files.remove(0);
    fat::rename(paths[0], moved, false).unwrap();
    // What takes its place is not touched.
    fat::write(paths[0], &[1; 3_000], None).unwrap();
    file.set_size(10, None).unwrap();
    same.write(10, &[9; 40_000], None).unwrap();
    assert_eq!(fat::read(moved).unwrap()[10..], [9; 40_000]);
    assert_eq!(fat::read(paths[0]).unwrap(), [1; 3_000]);

    // Whoever reads a file cannot go on if a part of it goes to others.
    let reader = fat::open(moved).unwrap();
    file.write(0, &[3; 512], None).unwrap();
    assert_eq!(reader.read(0, 1).unwrap(), [3]);
    file.set_size(5, None).unwrap();
    assert_eq!(reader.read(0, 1), Err(Error::NotFound));

    // Replaced, also by one that is moved there, or removed, even if they are empty.
    let gone = |file: &fat::Edited| {
        assert_eq!(file.size(), Err(Error::NotFound));
        assert_eq!(file.read(0, 1), Err(Error::NotFound));
        assert_eq!(file.write(0, b"x", None), Err(Error::NotFound));
        assert_eq!(file.set_size(0, None), Err(Error::NotFound));
    };
    fat::write(moved, b"new", None).unwrap();
    gone(&file);
    gone(&same);
    let file = fat::edit(moved, None).unwrap();
    assert_eq!(file.read(0, 10).unwrap(), b"new");
    fat::rename(paths[0], moved, true).unwrap();
    gone(&file);
    let file = fat::edit(moved, None).unwrap();
    file.set_size(0, None).unwrap();
    fat::remove(moved).unwrap();
    gone(&file);
    fat::write(moved, b"", None).unwrap();
    gone(&file);
    fat::remove(moved).unwrap();

    assert!(matches!(fat::edit("/programs", None), Err(Error::NotAFile)));
    assert!(matches!(fat::edit("/no/file", None), Err(Error::NotFound)));
    fat::remove(paths[1]).unwrap();
    fat::remove_directory("/edited").unwrap();
    assert_eq!(fat::usage().unwrap().1, free);
    check_from_outside(&card);
}

#[test]
fn files_that_do_not_fit_stay_as_they_were() {
    let (card, _turn) = insert();
    let file = fat::edit("/edited.bin", None).unwrap();
    file.write(0, &[1; 5_000], None).unwrap();
    let (_, free) = fat::usage().unwrap();
    let large = vec![2; free as usize + 100_000];
    assert_eq!(file.write(100, &large, None), Err(Error::Full));
    assert_eq!(file.set_size(large.len(), None), Err(Error::Full));
    assert_eq!(file.read(0, 10_000).unwrap(), [1; 5_000]);
    assert_eq!(fat::usage().unwrap().1, free);
    check_from_outside(&card);
}

#[test]
fn a_power_cut_does_not_break_what_is_changed_in_place() {
    let (card, _turn) = insert();
    for path in all_files().keys() {
        if path.ends_with(".img") || path.starts_with("/examples/") {
            fat::remove(path).unwrap();
        }
    }
    let path = "/state.bin";
    let mut random = Random::new(8);
    let old = random.bytes(6_000);
    let new = random.bytes(9_000);
    fat::write(path, &old, None).unwrap();
    let others = {
        let mut files = all_files();
        files.remove(path);
        files
    };
    let check = |files: &BTreeMap<_, _>, is_valid: &dyn Fn(&[u8]) -> bool| {
        let mut files = files.clone();
        let content = files.remove(path).unwrap();
        files == others && is_valid(&content)
    };
    let reset = || {
        fat::mount(card.clone()).unwrap();
        for path in ["/new 1.txt", "/new 2.txt"] {
            fat::remove(path).unwrap();
        }
        fat::write(path, &old, None).unwrap();
    };
    // Each block is either the old one or the new one.
    let is_mixed = |content: &[u8]| {
        let blocks = content.chunks(BLOCK).zip(old.chunks(BLOCK));
        let mut blocks = blocks.zip(new.chunks(BLOCK));
        content.len() == old.len()
            && blocks.all(|((block, old), new)| block == old || *block == new[..block.len()])
    };
    cut_power(
        &card,
        || fat::edit(path, None)?.write(0, &new[..old.len()], None),
        |files| check(files, &is_mixed),
    );

    for size in [0, 100, 4_096, 20_000] {
        reset();
        let mut resized = old.clone();
        resized.resize(size, 0);
        cut_power(
            &card,
            || fat::edit(path, None)?.set_size(size, None),
            |files| check(files, &|content| content == old || content == resized),
        );
    }

    reset();
    let longer = [&old[..], &new].concat();
    cut_power(
        &card,
        || fat::edit(path, None)?.write(old.len(), &new, None),
        |files| check(files, &|content| content == old || content == longer),
    );
}

#[test]
fn files_are_taken_in_order() {
    use fat::Access::{Read, Write};
    let (_card, _turn) = insert();
    let [a, b, c, d] = [(); 4].map(|_| fat::edit("/taken.bin", None).unwrap());
    let other = fat::edit("/other.bin", None).unwrap();
    assert_eq!(a.take(Read), Ok(Some(true)));
    assert_eq!(a.take(Read), Ok(Some(true)));
    assert_eq!(a.take(Write), Ok(None));
    assert_eq!(b.take(Read), Ok(Some(true)));
    assert_eq!(c.take(Write), Ok(Some(false)));
    // Otherwise, those that read could leave it waiting forever.
    assert_eq!(d.take(Read), Ok(Some(false)));
    assert_eq!(other.take(Write), Ok(Some(true)));
    a.release();
    assert_eq!(c.take(Write), Ok(Some(false)));
    drop(b);
    assert_eq!(c.take(Write), Ok(Some(true)));
    assert_eq!(d.take(Read), Ok(Some(false)));
    assert_eq!(a.take(Write), Ok(Some(false)));
    // One that no longer waits does not hold the others up.
    a.release();
    drop(c);
    assert_eq!(d.take(Read), Ok(Some(true)));
    assert_eq!(a.take(Read), Ok(Some(true)));
}
