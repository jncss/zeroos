//! SDIO devices: access to the registers and data of each function.

use crate::{
    emmc::{self, Host},
    sched, timer,
    wifi::Cause,
};

const IDENTIFICATION_HZ: u32 = 400_000;
const TRANSFER_HZ: u32 = 25_000_000;

/// 3.2-3.4 V.
const OCR_VOLTAGES: u32 = 0b11 << 20;
const OCR_READY: u32 = 1 << 31;
/// Errors in the R5 response: CRC, illegal command, error, function and address.
const IO_ERRORS: u32 = 0xCB00;

/// Function 0 is the control of SDIO itself.
const CONTROL: u32 = 0;

// Registers of function 0.
const FUNCTIONS_ENABLED: u32 = 0x02;
const FUNCTIONS_READY: u32 = 0x03;
const INTERRUPTS_ENABLED: u32 = 0x04;
const ABORT: u32 = 0x06;
const BUS_WIDTH: u32 = 0x07;
const BUS_WIDTH_4: u8 = 0b10;
/// Three-byte address of the list of manufacturer data.
const DESCRIPTION_POINTER: u32 = 0x09;
/// Two-byte block size of a function.
const fn block_size_register(function: u32) -> u32 {
    function * 0x100 + 0x10
}

const MAX_BLOCKS: usize = 511;

/// What the address does while data is transferred.
#[derive(Clone, Copy)]
pub enum Address {
    /// It does not change: it is the input or the output of a queue.
    Fixed(u32),
    Increasing(u32),
}

pub struct Device {
    host: Host,
}

impl Device {
    /// Resets the controller and connects to the device.
    pub fn connect(base_hz: u32) -> Result<Self, Cause> {
        let mut host = Host::new(base_hz, IDENTIFICATION_HZ)?;
        host.command(emmc::GO_IDLE, 0)?;

        // The first time it only asks; then, it tells it the voltage.
        host.command(emmc::IO_SEND_OP_COND, 0)
            .map_err(|_| Cause::NoAnswer)?;
        let mut is_ready = false;
        for _ in 0..50 {
            let reply = host.command(emmc::IO_SEND_OP_COND, OCR_VOLTAGES);
            is_ready = reply.map_err(|_| Cause::NoAnswer)? & OCR_READY != 0;
            if is_ready {
                break;
            }
            sched::sleep_ms(10);
        }
        if !is_ready {
            return Err(Cause::NotReady);
        }

        let address = host.command(emmc::SEND_RELATIVE_ADDRESS, 0)?;
        host.command(emmc::SELECT_CARD, address & 0xFFFF_0000)?;
        host.set_clock(TRANSFER_HZ)?;

        let mut device = Self { host };
        let width = device.read_byte(CONTROL, BUS_WIDTH)?;
        device.write_byte(CONTROL, BUS_WIDTH, width & !0b11 | BUS_WIDTH_4)?;
        device.host.use_4_bits();
        Ok(device)
    }

    /// Starts a function, which will make long transfers in blocks of `block_size`.
    pub fn enable(&mut self, function: u32, block_size: u16, timeout_ms: u64) -> Result<(), Cause> {
        for (address, byte) in (block_size_register(function)..).zip(block_size.to_le_bytes()) {
            self.write_byte(CONTROL, address, byte)?;
        }
        let enabled = self.read_byte(CONTROL, FUNCTIONS_ENABLED)?;
        self.write_byte(CONTROL, FUNCTIONS_ENABLED, enabled | 1 << function)?;
        self.wait_for(CONTROL, FUNCTIONS_READY, 1 << function, timeout_ms)
    }

    /// Stops a function, in case it was running.
    pub fn disable(&mut self, function: u32) -> Result<(), Cause> {
        let enabled = self.read_byte(CONTROL, FUNCTIONS_ENABLED)?;
        self.write_byte(CONTROL, FUNCTIONS_ENABLED, enabled & !(1 << function))
    }

    /// Lets some functions send interrupts. Even if nobody attends to them, the device may not
    /// note that something has happened otherwise.
    pub fn enable_interrupts(&mut self, functions: &[u32]) -> Result<(), Cause> {
        const ALL: u8 = 1 << 0;
        let functions = functions
            .iter()
            .fold(0, |mask, function| mask | 1 << function);
        self.write_byte(CONTROL, INTERRUPTS_ENABLED, ALL | functions)
    }

    /// Manufacturer and model. They are in a list of elements with type, size and content.
    pub fn description(&mut self) -> Result<(u16, u16), Cause> {
        const MANUFACTURER: u8 = 0x20;
        const END: u8 = 0xFF;
        let [low, middle, high] = self.read_bytes(CONTROL, DESCRIPTION_POINTER)?;
        let mut address = u32::from_le_bytes([low, middle, high, 0]);
        for _ in 0..32 {
            let [kind, size] = self.read_bytes(CONTROL, address)?;
            match kind {
                MANUFACTURER if size >= 4 => {
                    let [a, b, c, d] = self.read_bytes(CONTROL, address + 2)?;
                    return Ok((u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d])));
                }
                END => break,
                0 => address += 1, // padding, without a size
                _ => address += 2 + size as u32,
            }
        }
        Err(Cause::Unsupported)
    }

    /// Waits until a register has any of the bits in `mask`.
    pub fn wait_for(
        &mut self,
        function: u32,
        address: u32,
        mask: u8,
        timeout_ms: u64,
    ) -> Result<(), Cause> {
        let deadline = timer::uptime_ms() + timeout_ms;
        while self.read_byte(function, address)? & mask == 0 {
            if timer::uptime_ms() > deadline {
                return Err(Cause::NotReady);
            }
            sched::sleep_ms(1);
        }
        Ok(())
    }

    pub fn read_byte(&mut self, function: u32, address: u32) -> Result<u8, Cause> {
        self.direct(function << 28 | address << 9)
    }

    pub fn write_byte(&mut self, function: u32, address: u32, value: u8) -> Result<(), Cause> {
        self.direct(1 << 31 | function << 28 | address << 9 | value as u32)
            .map(|_| ())
    }

    fn read_bytes<const N: usize>(
        &mut self,
        function: u32,
        address: u32,
    ) -> Result<[u8; N], Cause> {
        let mut bytes = [0; N];
        for (byte, address) in bytes.iter_mut().zip(address..) {
            *byte = self.read_byte(function, address)?;
        }
        Ok(bytes)
    }

    fn direct(&mut self, argument: u32) -> Result<u8, Cause> {
        let reply = self.host.command(emmc::IO_DIRECT, argument)?;
        check(reply)?;
        Ok(reply as u8)
    }

    /// Fills `buffer`, whose size must be a multiple of 4 bytes. `block` is the block
    /// size of the function.
    pub fn read(
        &mut self,
        function: u32,
        address: Address,
        block: usize,
        buffer: &mut [u8],
    ) -> Result<(), Cause> {
        let mut done = 0;
        while done < buffer.len() {
            let part = Part::new(function, address, block, done, buffer.len());
            let data = &mut buffer[done..done + part.size];
            let result = self
                .host
                .read(emmc::IO_EXTENDED, part.argument, part.block, data);
            self.finish(function, result)?;
            done += part.size;
        }
        Ok(())
    }

    /// Like `read`, but writes `data`.
    pub fn write(
        &mut self,
        function: u32,
        address: Address,
        block: usize,
        data: &[u8],
    ) -> Result<(), Cause> {
        let mut done = 0;
        while done < data.len() {
            let part = Part::new(function, address, block, done, data.len());
            let argument = 1 << 31 | part.argument;
            let data = &data[done..done + part.size];
            let result = self
                .host
                .write_data(emmc::IO_EXTENDED, argument, part.block, data);
            self.finish(function, result)?;
            done += part.size;
        }
        Ok(())
    }

    /// If the transfer has failed, makes the device abort it.
    fn finish(&mut self, function: u32, result: Result<u32, emmc::Error>) -> Result<(), Cause> {
        let result = result.map_err(Cause::from).and_then(check);
        if result.is_err() {
            let _ = self.write_byte(CONTROL, ABORT, function as u8);
        }
        result
    }
}

/// Piece of a transfer that can be done with a single command.
struct Part {
    argument: u32,
    block: usize,
    size: usize,
}

impl Part {
    /// Piece starting at `done`, of a transfer of `total` bytes.
    fn new(function: u32, address: Address, block: usize, done: usize, total: usize) -> Self {
        const BLOCK_MODE: u32 = 1 << 27;
        const INCREASING: u32 = 1 << 26;
        let address = match address {
            Address::Fixed(address) => address << 9,
            Address::Increasing(address) => INCREASING | (address + done as u32) << 9,
        };
        let rest = total - done;
        if rest > block {
            let blocks = (rest / block).min(MAX_BLOCKS);
            Self {
                argument: function << 28 | BLOCK_MODE | address | blocks as u32,
                block,
                size: blocks * block,
            }
        } else {
            Self {
                argument: function << 28 | address | (rest as u32 & 0x1FF), // 0 means 512
                block: rest,
                size: rest,
            }
        }
    }
}

fn check(reply: u32) -> Result<(), Cause> {
    match reply & IO_ERRORS {
        0 => Ok(()),
        errors => Err(Cause::Rejected(errors)),
    }
}
