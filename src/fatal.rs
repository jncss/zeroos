//! Saves on the microSD card the messages of an error that stops the kernel, and restarts the
//! board.
//!
//! By then nothing can be relied on: the error may be in the dynamic memory, in the file
//! system or in whoever had the card. That is why there is a file reserved from the start, and
//! its blocks are written directly, after setting up the card again. The next start adds
//! what it has to the log.
//!
//! The file also has how many errors there have been in a row, so that a board that always
//! fails does not restart forever. While the kernel runs, the file says so: if the next start
//! still finds that, it is because the watchdog restarted the board and nothing could be
//! saved. That is why the watchdog is only started once the file is ready.

use crate::{
    clock, console, fat, log, restart,
    sd::{self, BLOCK},
    timer, trial,
};
use alloc::{vec, vec::Vec};
use core::{
    hint::spin_loop,
    sync::atomic::{
        AtomicBool, AtomicU32,
        Ordering::{Acquire, Relaxed, Release},
    },
};

const FILE: &str = "system/logs/error.bin";
const BLOCKS: usize = 32;
/// Each block starts with this and its number: nothing else is ever written over, even if the
/// places are wrong.
const MARK: &[u8; 12] = b"zeroos error";
const START: usize = MARK.len() + 4;
const ROOM: usize = BLOCK - START;
/// The first block does not have text, but what is needed to read it.
const CAPACITY: usize = (BLOCKS - 1) * ROOM;

/// After this many errors in a row, the board stays stopped.
pub const MAX_ERRORS: u32 = 3;
/// An error after working for this long has nothing to do with the previous ones.
const STABLE_MS: u64 = 10 * 60 * 1000;
/// Time to read the message on the screen.
const READING_MS: u64 = 10_000;

/// Where each block of the file is on the card.
static PLACES: [AtomicU32; BLOCKS] = [const { AtomicU32::new(0) }; BLOCKS];
static CARD_CLOCK: AtomicU32 = AtomicU32::new(0);
/// Errors in a row before this start.
static PREVIOUS_ERRORS: AtomicU32 = AtomicU32::new(0);
/// Errors in a row that there will be if the kernel hangs, as the file says.
static NEXT_ERRORS: AtomicU32 = AtomicU32::new(0);
static IS_READY: AtomicBool = AtomicBool::new(false);
static IS_SAVING: AtomicBool = AtomicBool::new(false);

/// What the log could not save.
pub struct Record {
    /// Number of the file of the log it follows. 0: there was not any yet. `None`: the last
    /// one.
    pub log: Option<u32>,
    /// Bytes that did not fit, before the text.
    pub lost: u32,
    /// Errors in a row, counting this one. Only 0 if it was of a kernel, or settings, on trial.
    pub errors: u32,
    pub text: Vec<u8>,
}

/// First block of the file, which tells what is in the rest.
#[derive(Default)]
struct Header {
    log: u32,
    size: u32,
    lost: u32,
    sum: u32,
    errors: u32,
    /// Not 0: the kernel is running, and there is no text yet.
    is_running: u32,
    /// The two halves of `clock::local_start`, or 0 if the time was not known.
    start: [u32; 2],
}

/// As if the console had written it, without the time.
const HUNG: &str =
    "             FATAL  kernel   it stopped and could not save why: restarted by the watchdog\n";

/// What the previous start left in the file, if it ended with an error.
pub fn last() -> Result<Option<Record>, fat::Error> {
    match fat::read(FILE) {
        Ok(content) => Ok(parse(&content)),
        Err(fat::Error::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Creates the file, or empties it, and notes where it is. From then on, errors are saved and
/// the watchdog runs.
/// `clock` is the result of `mailbox::sd_clock`, and `errors`, how many there have been in a
/// row.
pub fn prepare(clock: Option<u32>, errors: u32) -> Result<(), fat::Error> {
    // Whoever unplugs the board and plugs it in again wants it to try again.
    let errors = if restart::was_restarted() { errors } else { 0 };
    PREVIOUS_ERRORS.store(errors, Relaxed);
    // After a trial, the usual kernel and settings come back: they have not failed.
    let next = if trial::is_on_trial() { 0 } else { errors + 1 };
    fat::write(FILE, &empty(next, true), None)?;
    NEXT_ERRORS.store(next, Relaxed);

    let places = fat::blocks(FILE)?;
    if places.len() != BLOCKS {
        return Err(fat::Error::Corrupt);
    }
    for (place, block) in PLACES.iter().zip(places) {
        place.store(block, Relaxed);
    }
    CARD_CLOCK.store(clock.ok_or(sd::Error::NoClock)?, Relaxed);
    IS_READY.store(true, Release);
    restart::start_watchdog();
    Ok(())
}

pub fn is_ready() -> bool {
    IS_READY.load(Acquire)
}

/// If the kernel has been working for long, notes that the errors start from 1 again.
pub fn note_stable() -> Result<(), fat::Error> {
    if !is_ready() || timer::uptime_ms() < STABLE_MS || NEXT_ERRORS.load(Relaxed) == 1 {
        return Ok(());
    }
    // Only once, even if it fails.
    NEXT_ERRORS.store(1, Relaxed);
    fat::replace(FILE, &empty(1, true))
}

/// Notes that the board is going to restart because it has been asked to.
pub fn close() {
    if is_ready()
        && let Err(error) = fat::replace(FILE, &empty(0, false))
    {
        warning!(
            "log",
            "{error}; the next start will take this one for an error"
        );
    }
}

/// Content of the file without any text.
fn empty(errors: u32, is_running: bool) -> Vec<u8> {
    let mut content = vec![0; BLOCKS * BLOCK];
    for (index, block) in content.as_chunks_mut::<BLOCK>().0.iter_mut().enumerate() {
        block[..START].copy_from_slice(&start_of(index));
    }
    let header = Header {
        errors,
        is_running: is_running.into(),
        ..Default::default()
    };
    content[..BLOCK].copy_from_slice(&header.encode());
    content
}

/// Saves the messages that the log has not saved and restarts the board. It only returns if
/// the board must stay stopped. It must only be called by a core that is reporting a fatal
/// error, with the others stopped.
pub fn save_and_restart() {
    // Without the file, or if the error is in here, there is nothing else to be done. In the
    // second case, the watchdog will restart the board.
    if !IS_READY.load(Acquire) || IS_SAVING.swap(true, Relaxed) {
        return;
    }
    let errors = match (trial::is_on_trial(), PREVIOUS_ERRORS.load(Relaxed)) {
        (true, _) => 0,
        (false, _) if timer::uptime_ms() >= STABLE_MS => 1,
        (false, previous) => previous.saturating_add(1),
    };
    match write(errors) {
        Ok(()) => fatal!("saved: the next start will add it to the log"),
        Err(error) => fatal!("not saved in the log: {error}"),
    }
    restart::feed_watchdog();
    if errors >= MAX_ERRORS {
        restart::stop_watchdog();
        return show_limit(errors);
    }
    fatal!("restarting in {} s", READING_MS / 1000);
    let end = timer::uptime_ms() + READING_MS;
    while timer::uptime_ms() < end {
        spin_loop();
    }
    restart::restart()
}

/// Tells that the board is not going to restart any more.
pub fn show_limit(errors: u32) {
    fatal!("{errors} errors in a row: not restarting; unplug the board and plug it in again");
}

fn write(errors: u32) -> Result<(), fat::Error> {
    let mut card = sd::Card::new(Some(CARD_CLOCK.load(Relaxed)))?;
    let (log, saved) = log::saved();
    let end = console::written();
    // If there is too much, the last ones are the ones that matter.
    let start = saved.max(end.saturating_sub(CAPACITY)).min(end);

    let mut sum = SUM_START;
    let mut block = [0; BLOCK];
    for (index, position) in (1..BLOCKS).zip((start..end).step_by(ROOM)) {
        block[..START].copy_from_slice(&start_of(index));
        let (_, count) = console::history(position, &mut block[START..]);
        block[START + count..].fill(0);
        sum = add_to_sum(sum, &block[START..START + count]);
        write_block(&mut card, index, &block)?;
    }

    // At the end: without it, the rest does not count.
    let start_time = clock::local_start().unwrap_or(0);
    let header = Header {
        log,
        size: (end - start) as u32,
        lost: (start - saved) as u32,
        sum,
        errors,
        is_running: 0,
        start: [start_time as u32, (start_time >> 32) as u32],
    };
    write_block(&mut card, 0, &header.encode())
}

impl Header {
    fn encode(&self) -> [u8; BLOCK] {
        let mut block = [0; BLOCK];
        block[..START].copy_from_slice(&start_of(0));
        let fields = block[START..].as_chunks_mut::<4>().0;
        let numbers = [
            self.log,
            self.size,
            self.lost,
            self.sum,
            self.errors,
            self.is_running,
            self.start[0],
            self.start[1],
        ];
        for (field, number) in fields.iter_mut().zip(numbers) {
            *field = number.to_le_bytes();
        }
        block
    }

    /// `None` if it is not the first block.
    fn parse(block: &[u8; BLOCK]) -> Option<Self> {
        let fields = block.strip_prefix(&start_of(0))?.as_chunks::<4>().0;
        let number = |index: usize| u32::from_le_bytes(fields[index]);
        let [log, size, lost, sum, errors, is_running, low, high] = core::array::from_fn(number);
        Some(Self {
            log,
            size,
            lost,
            sum,
            errors,
            is_running,
            start: [low, high],
        })
    }
}

/// Writes a block of the file, if what there is in its place is really that block.
fn write_block(card: &mut sd::Card, index: usize, block: &[u8; BLOCK]) -> Result<(), fat::Error> {
    let place = PLACES[index].load(Relaxed);
    let mut current = [0; BLOCK];
    card.read(place, &mut current)?;
    if current[..START] != start_of(index) {
        return Err(fat::Error::Corrupt);
    }
    card.write(place, block)?;
    card.read(place, &mut current)?;
    (current == *block)
        .then_some(())
        .ok_or(fat::Error::NotWritten)
}

fn start_of(index: usize) -> [u8; START] {
    let mut start = [0; START];
    start[..MARK.len()].copy_from_slice(MARK);
    start[MARK.len()..].copy_from_slice(&(index as u32).to_le_bytes());
    start
}

/// What there is in the file, if it is whole and there was an error.
fn parse(content: &[u8]) -> Option<Record> {
    let (blocks, []) = content.as_chunks::<BLOCK>() else {
        return None;
    };
    let (first, rest) = blocks.split_first()?;
    let header = Header::parse(first)?;
    if header.is_running != 0 {
        // If it was unplugged, it did not fail.
        return restart::was_restarted().then(|| Record {
            log: None,
            lost: 0,
            errors: header.errors,
            text: HUNG.into(),
        });
    }
    let size = header.size as usize;
    let used = size.div_ceil(ROOM);
    let is_marked = |(index, block): (usize, &[u8; BLOCK])| block[..START] == start_of(index);
    if size == 0 || used > rest.len() || !blocks.iter().take(used + 1).enumerate().all(is_marked) {
        return None;
    }
    let mut text: Vec<u8> = rest[..used]
        .iter()
        .flat_map(|block| &block[START..])
        .copied()
        .collect();
    text.truncate(size);
    let start = header.start[0] as u64 | (header.start[1] as u64) << 32;
    let start = Some(start).filter(|&start| start != 0);
    (add_to_sum(SUM_START, &text) == header.sum).then(|| Record {
        log: Some(header.log),
        lost: header.lost,
        errors: header.errors,
        text: console::with_dates(&text, start, &mut None),
    })
}

const SUM_START: u32 = 0x811C_9DC5;

/// FNV-1a.
fn add_to_sum(sum: u32, bytes: &[u8]) -> u32 {
    let add = |sum: u32, &byte: &u8| (sum ^ byte as u32).wrapping_mul(0x0100_0193);
    bytes.iter().fold(sum, add)
}
