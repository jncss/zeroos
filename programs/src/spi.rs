//! Devices connected through SPI, such as screens and fast sensors: MOSI goes to GPIO 10, MISO to
//! GPIO 9, SCLK to GPIO 11, and the wire that chooses the device (CS or CE), to GPIO 8 for device 0
//! or to GPIO 7 for device 1. They must work at 3.3 V.
//!
//! Different programs can use the two devices at the same time. Nothing tells whether a device is
//! there: if it is not, what is received has no meaning.

use crate::{Error, Handle, abi, call};
use alloc::vec::Vec;

pub struct Device(Handle);

impl Device {
    /// `number` is 0 or 1. `frequency`, in Hz, goes from 100 kHz to 50 MHz, and `mode`, from 0 to 3:
    /// both are in the documentation of the device. The real frequency may be a bit lower.
    pub fn open(number: u32, frequency: u32, mode: u32) -> Result<Self, Error> {
        let arguments = [number as usize, frequency as usize, mode as usize, 0];
        call(abi::OPEN_SPI, arguments).map(|number| Self(Handle(number)))
    }

    /// Sends up to 4096 bytes, and replaces them with those that the device sends at the same time.
    /// The device is chosen from the first one to the last one.
    pub fn transfer(&mut self, data: &mut [u8]) -> Result<(), Error> {
        let address = data.as_mut_ptr() as usize;
        call(abi::TRANSFER_SPI, [self.0.0, address, data.len(), 0]).map(|_| ())
    }

    /// Sends up to 4096 bytes.
    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.write_read(data, &mut [])
    }

    /// Sends `data`, normally the number of a register, and then fills `buffer` with the answer. Both
    /// together can be up to 4096 bytes.
    pub fn write_read(&mut self, data: &[u8], buffer: &mut [u8]) -> Result<(), Error> {
        let size = data.len() + buffer.len();
        let mut both = Vec::new();
        both.try_reserve_exact(size).map_err(|_| Error::NoMemory)?;
        both.extend_from_slice(data);
        both.resize(size, 0);
        self.transfer(&mut both)?;
        buffer.copy_from_slice(&both[data.len()..]);
        Ok(())
    }
}
