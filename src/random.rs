//! Random number generator of the chip.

use crate::{lock::Lock, mmio, timer};

const CONTROL: usize = mmio::RANDOM;
const STATUS: usize = mmio::RANDOM + 0x04;
const DATA: usize = mmio::RANDOM + 0x08;

const CONTROL_ENABLE: u32 = 1 << 0;
/// The first numbers, which are less random, are discarded.
const WARM_UP_COUNT: u32 = 0x4_0000;
const TIMEOUT_MS: u64 = 2000;

/// So that two tasks do not take the same number: one of them would not be random.
static NUMBER: Lock = Lock::new();

/// Random bytes. Returns `None` if the generator does not give any.
pub fn bytes<const N: usize>() -> Option<[u8; N]> {
    if mmio::read(CONTROL) & CONTROL_ENABLE == 0 {
        mmio::write(STATUS, WARM_UP_COUNT);
        mmio::write(CONTROL, CONTROL_ENABLE);
    }
    let mut result = [0; N];
    for part in result.chunks_mut(4) {
        part.copy_from_slice(&number()?.to_le_bytes()[..part.len()]);
    }
    Some(result)
}

fn number() -> Option<u32> {
    let mut number = None;
    timer::wait_until(TIMEOUT_MS, || {
        // The 8 high bits tell how many numbers are ready.
        number = NUMBER.with(|| (mmio::read(STATUS) >> 24 != 0).then(|| mmio::read(DATA)));
        number.is_some()
    });
    number
}
