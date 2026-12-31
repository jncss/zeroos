//! SDHOST controller, connected to the microSD card.
//!
//! It is undocumented: this follows the drivers from Linux (`bcm2835.c`) and U-Boot
//! (`bcm2835_sdhost.c`).

use crate::{
    gpio::{self, Function, Pull},
    irq, mmio, sched, timer,
};

pub const BLOCK: usize = 512;
/// Blocks that can be read or written at once. The counter has 9 bits.
pub const MAX_BLOCKS: usize = 256;

const COMMAND: usize = mmio::SDHOST;
const ARGUMENT: usize = mmio::SDHOST + 0x04;
const TIMEOUT: usize = mmio::SDHOST + 0x08;
const CLOCK_DIVIDER: usize = mmio::SDHOST + 0x0C;
const RESPONSE: usize = mmio::SDHOST + 0x10;
const STATUS: usize = mmio::SDHOST + 0x20;
const POWER: usize = mmio::SDHOST + 0x30;
const DEBUG: usize = mmio::SDHOST + 0x34;
const CONFIG: usize = mmio::SDHOST + 0x38;
const BLOCK_SIZE: usize = mmio::SDHOST + 0x3C;
const DATA: usize = mmio::SDHOST + 0x40;
const BLOCK_COUNT: usize = mmio::SDHOST + 0x50;

// Fields of COMMAND, besides the command number.
const COMMAND_NEW: u32 = 1 << 15;
const COMMAND_FAILED: u32 = 1 << 14;
/// The card may take some time to be ready after responding.
pub const BUSY: u32 = 1 << 11;
pub const NO_RESPONSE: u32 = 1 << 10;
pub const LONG_RESPONSE: u32 = 1 << 9;
pub const READ: u32 = 1 << 6;
const WRITE: u32 = 1 << 7;

const STATUS_BUSY_END: u32 = 1 << 10;
const STATUS_TIMEOUTS: u32 = 1 << 7 | 1 << 6; // data and command
const STATUS_ERRORS: u32 = STATUS_TIMEOUTS | 1 << 5 | 1 << 4 | 1 << 3; // CRC16, CRC7, memory
const STATUS_ALL: u32 = 0x7F8;

const CONFIG_BUSY_END: u32 = 1 << 10; // without this, STATUS_BUSY_END is not set
const CONFIG_SLOW_CARD: u32 = 1 << 3; // always use all the divisor bits
const CONFIG_4_BITS: u32 = 1 << 2;
const CONFIG_WIDE_INTERNAL: u32 = 1 << 1;
const CONFIG_BASE: u32 = CONFIG_BUSY_END | CONFIG_SLOW_CARD | CONFIG_WIDE_INTERNAL;

// Fields of DEBUG: internal state, and words in the buffer.
const DEBUG_STATE: u32 = 0xF;
const STATE_IDENTIFICATION: u32 = 0;
const STATE_IDLE: u32 = 1;
/// Waiting for the data of the next block that has to be written, even if there are no more.
const STATE_WRITE_START: u32 = 10;
const DEBUG_FORCE_IDLE: u32 = 1 << 19;
/// Words that fit in the buffer.
const BUFFER: u32 = 16;
/// Buffer thresholds, at 4 words because of a bug in the chip.
const DEBUG_THRESHOLDS: u32 = 0x1F << 14 | 0x1F << 9;
const DEBUG_THRESHOLDS_4: u32 = 4 << 14 | 4 << 9;

const TIMEOUT_MS: u64 = 500;
/// The card may need to rearrange its content before writing.
const WRITE_TIMEOUT_MS: u64 = 1000;
const MAX_DIVIDER: u32 = 0x7FF + 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Timeout,
    Transfer,
    /// The controller does not finish a write. It has the DEBUG register.
    Stuck(u32),
}

pub struct Host {
    /// Maximum frequency of the clock from which the card clock is derived.
    core_hz: u32,
}

impl Host {
    /// Connects the card to the controller and resets it. Must be called from a task.
    pub fn new(core_hz: u32) -> Self {
        for pin in 48..=53 {
            gpio::set_pull(pin, Pull::Up);
            gpio::set_function(pin, Function::Alt0);
        }

        mmio::write(POWER, 0);
        for register in [COMMAND, ARGUMENT, CLOCK_DIVIDER, CONFIG] {
            mmio::write(register, 0);
        }
        mmio::write(TIMEOUT, 0xF0_0000);
        mmio::write(STATUS, STATUS_ALL);
        mmio::write(BLOCK_SIZE, 0);
        mmio::write(BLOCK_COUNT, 0);
        let debug = mmio::read(DEBUG) & !DEBUG_THRESHOLDS;
        mmio::write(DEBUG, debug | DEBUG_THRESHOLDS_4);
        sched::sleep_ms(20);
        mmio::write(POWER, 1);
        sched::sleep_ms(20);
        mmio::write(CONFIG, CONFIG_BASE);
        let mut host = Self { core_hz };
        if words_available() != 0 {
            // From a transfer that was cut short: they would be taken as part of the next one.
            host.recover();
        }
        host
    }

    /// Sets the card clock as fast as possible without exceeding `hz`.
    pub fn set_clock(&mut self, hz: u32) {
        let divider = self.core_hz.div_ceil(hz).clamp(2, MAX_DIVIDER);
        mmio::write(CLOCK_DIVIDER, divider - 2);
        mmio::write(TIMEOUT, self.core_hz / divider / 2); // half a second
        timer::delay_us(2000); // the card needs 74 cycles before the first command
    }

    pub fn use_4_bits(&mut self) {
        // QEMU does not allow reading this register.
        mmio::write(CONFIG, CONFIG_BASE | CONFIG_4_BITS);
    }

    /// Sends a command and returns the first 32 bits of the response.
    pub fn command(&mut self, command: u32, argument: u32) -> Result<u32, Error> {
        self.start_command(command, argument)?;
        self.finish_command(command)
    }

    /// Sends a read command and fills `buffer`, which must be between 1 and `MAX_BLOCKS`
    /// whole blocks. Returns the response. If it fails, `recover` must be called.
    pub fn read(&mut self, command: u32, argument: u32, buffer: &mut [u8]) -> Result<u32, Error> {
        mmio::write(BLOCK_SIZE, BLOCK as u32);
        mmio::write(BLOCK_COUNT, (buffer.len() / BLOCK) as u32);
        let reply = self.command(command | READ, argument)?;

        // If this task is preempted in the middle of a read, the controller stops the
        // card clock when its memory is full: nothing is lost.
        let mut available = 0;
        for word in buffer.as_chunks_mut::<4>().0 {
            if available == 0 {
                let has_data = timer::wait_until(TIMEOUT_MS, || {
                    available = words_available();
                    available != 0 || mmio::read(STATUS) & STATUS_ERRORS != 0
                });
                if !has_data {
                    return Err(Error::Timeout);
                }
                if available == 0 {
                    return Err(take_error());
                }
            }
            *word = mmio::read(DATA).to_le_bytes();
            available -= 1;
        }
        // CRC errors are not known until the block has ended.
        self.wait_idle()?;
        if mmio::read(STATUS) & STATUS_ERRORS != 0 {
            return Err(take_error());
        }
        Ok(reply)
    }

    /// Sends a write command and the data, which must be between 1 and `MAX_BLOCKS` whole
    /// blocks. Returns the response. If it fails, both the controller and the card must be
    /// set up again.
    pub fn write(&mut self, command: u32, argument: u32, data: &[u8]) -> Result<u32, Error> {
        // Anything left in the buffer would end up in the card.
        wait_written()?;
        mmio::write(BLOCK_SIZE, BLOCK as u32);
        mmio::write(BLOCK_COUNT, (data.len() / BLOCK) as u32);
        let reply = self.command(command | WRITE, argument)?;
        for block in data.as_chunks::<BLOCK>().0 {
            wait_written()?;
            // Without interrupts, because it is not known what the controller does if the
            // data stops in the middle of a block. It takes about 50 microseconds.
            irq::without(|| send_block(block))?;
        }
        wait_written()?;
        let debug = mmio::read(DEBUG);
        if debug & DEBUG_STATE == STATE_WRITE_START {
            // It does not leave this state by itself.
            mmio::write(DEBUG, debug | DEBUG_FORCE_IDLE);
        }
        Ok(reply)
    }

    /// Waits for the data transfer to end, once all of it has been read.
    fn wait_idle(&mut self) -> Result<(), Error> {
        const READING: u32 = 2;
        const READ_WAIT: u32 = 4;
        let start = timer::uptime_ms();
        let is_idle = timer::wait_until(TIMEOUT_MS, || {
            let debug = mmio::read(DEBUG);
            match debug & DEBUG_STATE {
                STATE_IDENTIFICATION | STATE_IDLE => true,
                READING if timer::uptime_ms() - start < 10 => false, // it may still finish
                // It already has all the blocks, but it does not leave these states by
                // itself.
                READING | READ_WAIT => {
                    mmio::write(DEBUG, debug | DEBUG_FORCE_IDLE);
                    true
                }
                _ => false,
            }
        });
        is_idle.then_some(()).ok_or(Error::Timeout)
    }

    /// After a failed read, leaves the controller ready for another command. The card
    /// must have been made to stop sending data before.
    pub fn recover(&mut self) {
        mmio::write(DEBUG, mmio::read(DEBUG) | DEBUG_FORCE_IDLE);
        // Discard whatever is left in the buffer.
        timer::wait_until(TIMEOUT_MS, || {
            let available = words_available();
            for _ in 0..available {
                mmio::read(DATA);
            }
            available == 0
        });
        mmio::write(STATUS, STATUS_ALL);
    }

    fn start_command(&mut self, command: u32, argument: u32) -> Result<(), Error> {
        self.wait_command()?;
        mmio::write(STATUS, STATUS_ERRORS | STATUS_BUSY_END); // forget the previous ones
        mmio::write(ARGUMENT, argument);
        mmio::write(COMMAND, command | COMMAND_NEW);
        Ok(())
    }

    fn finish_command(&mut self, command: u32) -> Result<u32, Error> {
        if command & BUSY != 0 {
            let is_done = timer::wait_until(TIMEOUT_MS, || {
                mmio::read(STATUS) & (STATUS_BUSY_END | STATUS_ERRORS) != 0
            });
            if !is_done {
                return Err(Error::Timeout);
            }
        }
        if self.wait_command()? & COMMAND_FAILED != 0 {
            return Err(take_error());
        }
        Ok(mmio::read(RESPONSE))
    }

    /// Waits until the last command has been sent, and returns the COMMAND register.
    fn wait_command(&mut self) -> Result<u32, Error> {
        let is_done = timer::wait_until(TIMEOUT_MS, || mmio::read(COMMAND) & COMMAND_NEW == 0);
        is_done.then(|| mmio::read(COMMAND)).ok_or(Error::Timeout)
    }
}

/// Waits until the card has accepted everything sent to it.
fn wait_written() -> Result<(), Error> {
    let is_done = timer::wait_until(WRITE_TIMEOUT_MS, || {
        let state = mmio::read(DEBUG) & DEBUG_STATE;
        let is_waiting = matches!(state, STATE_IDENTIFICATION | STATE_IDLE | STATE_WRITE_START);
        is_waiting && words_available() == 0 || mmio::read(STATUS) & STATUS_ERRORS != 0
    });
    if mmio::read(STATUS) & STATUS_ERRORS != 0 {
        return Err(take_error());
    }
    is_done
        .then_some(())
        .ok_or_else(|| Error::Stuck(mmio::read(DEBUG)))
}

/// Puts a block in the buffer as the card accepts it.
fn send_block(block: &[u8; BLOCK]) -> Result<(), Error> {
    const TIMEOUT_MS: u64 = 10;
    let mut free = 0;
    for word in block.as_chunks::<4>().0 {
        if free == 0 {
            let has_space = timer::wait_until(TIMEOUT_MS, || {
                free = BUFFER.saturating_sub(words_available());
                free != 0
            });
            if !has_space {
                return Err(match mmio::read(STATUS) & STATUS_ERRORS {
                    0 => Error::Stuck(mmio::read(DEBUG)),
                    _ => take_error(),
                });
            }
        }
        mmio::write(DATA, u32::from_le_bytes(*word));
        free -= 1;
    }
    Ok(())
}

/// Words waiting in the buffer, in either direction.
fn words_available() -> u32 {
    mmio::read(DEBUG) >> 4 & 0x1F
}

/// Interprets the error shown in STATUS, and clears it.
fn take_error() -> Error {
    let status = mmio::read(STATUS);
    mmio::write(STATUS, STATUS_ERRORS);
    if status & STATUS_ERRORS & !STATUS_TIMEOUTS != 0 {
        Error::Transfer
    } else {
        Error::Timeout
    }
}
