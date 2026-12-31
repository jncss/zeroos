//! Saves on the microSD card the messages of an error that stops the kernel.
//!
//! By then nothing can be relied on: the error may be in the dynamic memory, in the file
//! system or in whoever had the card. That is why there is a file reserved from the start, and
//! its blocks are written directly, after setting up the card again. The next start adds
//! what it has to the log.

use crate::{
    console, fat, log, println,
    sd::{self, BLOCK},
};
use alloc::{vec, vec::Vec};
use core::sync::atomic::{
    AtomicBool, AtomicU32,
    Ordering::{Acquire, Relaxed, Release},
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

/// Where each block of the file is on the card.
static PLACES: [AtomicU32; BLOCKS] = [const { AtomicU32::new(0) }; BLOCKS];
static CARD_CLOCK: AtomicU32 = AtomicU32::new(0);
static IS_READY: AtomicBool = AtomicBool::new(false);
static IS_SAVING: AtomicBool = AtomicBool::new(false);

/// What the log could not save.
pub struct Record {
    /// Number of the file of the log it follows. 0: there was not any yet.
    pub log: u32,
    /// Bytes that did not fit, before the text.
    pub lost: u32,
    pub text: Vec<u8>,
}

/// What the previous start left in the file, if it ended with an error.
pub fn last() -> Result<Option<Record>, fat::Error> {
    match fat::read(FILE) {
        Ok(content) => Ok(parse(&content)),
        Err(fat::Error::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Creates the file, or empties it, and notes where it is. From then on, errors are saved.
/// `clock` is the result of `mailbox::sd_clock`.
pub fn prepare(clock: Option<u32>) -> Result<(), fat::Error> {
    let mut empty = vec![0; BLOCKS * BLOCK];
    for (index, block) in empty.as_chunks_mut::<BLOCK>().0.iter_mut().enumerate() {
        block[..START].copy_from_slice(&start_of(index));
    }
    fat::write(FILE, &empty, None)?;

    let places = fat::blocks(FILE)?;
    if places.len() != BLOCKS {
        return Err(fat::Error::Corrupt);
    }
    for (place, block) in PLACES.iter().zip(places) {
        place.store(block, Relaxed);
    }
    CARD_CLOCK.store(clock.ok_or(sd::Error::NoClock)?, Relaxed);
    IS_READY.store(true, Release);
    Ok(())
}

/// Saves the messages that the log has not saved. It must only be called by a core that is
/// reporting a fatal error, with the others stopped.
pub fn save() {
    // Without the file, or if the error is in here, there is nothing else to be done.
    if !IS_READY.load(Acquire) || IS_SAVING.swap(true, Relaxed) {
        return;
    }
    match write() {
        Ok(()) => println!("*** saved: the next start will add it to the log"),
        Err(error) => println!("*** not saved in the log: {error}"),
    }
}

fn write() -> Result<(), fat::Error> {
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
    block.fill(0);
    block[..START].copy_from_slice(&start_of(0));
    let numbers = [log, (end - start) as u32, (start - saved) as u32, sum];
    for (field, number) in block[START..]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(numbers)
    {
        *field = number.to_le_bytes();
    }
    write_block(&mut card, 0, &block)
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

/// What there is in the file, if it is whole.
fn parse(content: &[u8]) -> Option<Record> {
    let (blocks, []) = content.as_chunks::<BLOCK>() else {
        return None;
    };
    let (first, rest) = blocks.split_first()?;
    let number = |index: usize| {
        let field = first[START..].as_chunks::<4>().0[index];
        u32::from_le_bytes(field)
    };
    let [log, size, lost, sum] = core::array::from_fn(number);
    let size = size as usize;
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
    (add_to_sum(SUM_START, &text) == sum).then_some(Record { log, lost, text })
}

const SUM_START: u32 = 0x811C_9DC5;

/// FNV-1a.
fn add_to_sum(sum: u32, bytes: &[u8]) -> u32 {
    let add = |sum: u32, &byte: &u8| (sum ^ byte as u32).wrapping_mul(0x0100_0193);
    bytes.iter().fold(sum, add)
}
