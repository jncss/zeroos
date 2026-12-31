//! Devices connected through I2C, such as sensors and small screens: SDA goes to GPIO 2, SCL to
//! GPIO 3, and they need no resistors, as the board already has them. They must work at 3.3 V.
//!
//! All of them share these two wires, and each one has its own address. Different programs can use
//! different devices at the same time.

use crate::{Error, Handle, abi, call};
use alloc::vec::Vec;

/// Addresses that a device can have. The others have special uses.
pub const ADDRESSES: core::ops::RangeInclusive<u8> = 0x08..=0x77;

pub struct Device(Handle);

impl Device {
    /// It does not check whether the device is there: the first transfer gives `Error::NotFound`
    /// if it is not.
    pub fn open(address: u8) -> Result<Self, Error> {
        open(address, abi::I2C_STANDARD)
    }

    /// At 400 kHz, if the device allows it, instead of 100 kHz.
    pub fn open_fast(address: u8) -> Result<Self, Error> {
        open(address, abi::I2C_FAST)
    }

    /// Sends up to 4096 bytes.
    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.write_read(data, &mut [])
    }

    /// Fills `buffer`, of up to 4096 bytes.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<(), Error> {
        self.write_read(&[], buffer)
    }

    /// Sends up to 15 bytes, normally the number of a register, and fills `buffer` with the answer,
    /// without letting anybody else use the wires in between.
    pub fn write_read(&mut self, data: &[u8], buffer: &mut [u8]) -> Result<(), Error> {
        let size = data.len().max(buffer.len());
        let mut both = Vec::new();
        both.try_reserve_exact(size).map_err(|_| Error::NoMemory)?;
        both.extend_from_slice(data);
        both.resize(size, 0);
        let address = both.as_mut_ptr() as usize;
        let arguments = [self.0.0, address, data.len(), buffer.len()];
        call(abi::TRANSFER_I2C, arguments)?;
        buffer.copy_from_slice(&both[..buffer.len()]);
        Ok(())
    }
}

fn open(address: u8, speed: usize) -> Result<Device, Error> {
    call(abi::OPEN_I2C, [address as usize, speed, 0, 0]).map(|number| Device(Handle(number)))
}
