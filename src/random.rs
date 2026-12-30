//! Generador de números a l'atzar del xip.

use crate::{mmio, timer};

const CONTROL: usize = mmio::RANDOM;
const STATUS: usize = mmio::RANDOM + 0x04;
const DATA: usize = mmio::RANDOM + 0x08;

const CONTROL_ENABLE: u32 = 1 << 0;
/// Els primers números, que surten menys a l'atzar, es descarten.
const WARM_UP_COUNT: u32 = 0x4_0000;
const TIMEOUT_MS: u64 = 2000;

/// Bytes a l'atzar. Retorna `None` si el generador no en dona.
pub fn bytes<const N: usize>() -> Option<[u8; N]> {
    if mmio::read(CONTROL) & CONTROL_ENABLE == 0 {
        mmio::write(STATUS, WARM_UP_COUNT);
        mmio::write(CONTROL, CONTROL_ENABLE);
    }
    let mut result = [0; N];
    for part in result.chunks_mut(4) {
        // Els 8 bits alts diuen quants números hi ha a punt.
        if !timer::wait_until(TIMEOUT_MS, || mmio::read(STATUS) >> 24 != 0) {
            return None;
        }
        part.copy_from_slice(&mmio::read(DATA).to_le_bytes()[..part.len()]);
    }
    Some(result)
}
