//! Random numbers, from the generator of the chip. They are good for keys.

use crate::{Error, abi, call};

pub fn bytes<const N: usize>() -> Result<[u8; N], Error> {
    let mut result = [0; N];
    for part in result.chunks_mut(abi::MAX_RANDOM) {
        call(abi::RANDOM, [part.as_mut_ptr() as usize, part.len(), 0, 0])?;
    }
    Ok(result)
}
