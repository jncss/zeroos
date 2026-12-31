//! Reading and writing blocks of the microSD card.

pub use crate::sdhost::BLOCK;
use crate::{
    sched,
    sdhost::{self, BUSY, Host, LONG_RESPONSE, MAX_BLOCKS, NO_RESPONSE},
    timer,
};
use core::fmt;

const GO_IDLE: u32 = NO_RESPONSE; // command 0
const ALL_SEND_CID: u32 = 2 | LONG_RESPONSE;
const SEND_RELATIVE_ADDRESS: u32 = 3;
const SELECT_CARD: u32 = 7 | BUSY;
const SEND_IF_COND: u32 = 8;
const STOP_TRANSMISSION: u32 = 12 | BUSY;
const SEND_STATUS: u32 = 13;
const SET_BLOCK_LENGTH: u32 = 16;
const READ_SINGLE: u32 = 17;
const READ_MULTIPLE: u32 = 18;
const WRITE_SINGLE: u32 = 24;
const WRITE_MULTIPLE: u32 = 25;
const APP_COMMAND: u32 = 55;
// Application commands: they are preceded by APP_COMMAND.
const APP_SET_BUS_WIDTH: u32 = 6;
const APP_SEND_OP_COND: u32 = 41;

/// 2.7-3.6 V, and a pattern that the card must repeat.
const IF_COND: u32 = 0x1AA;
const OCR_VOLTAGES: u32 = 0x00FF_8000;
const OCR_HIGH_CAPACITY: u32 = 1 << 30;
const OCR_READY: u32 = 1 << 31;
/// Read errors in the R1 response: address, length, ECC, controller, others.
const CARD_READ_ERRORS: u32 = 0xE038_0000;

/// Write errors: the same ones, and those of write protection and erasing.
const CARD_WRITE_ERRORS: u32 = 0xFC39_8000;
/// The card accepts data, and it is in the state that it goes back to after a transfer.
const CARD_READY: u32 = 1 << 8 | 4 << 9;
const CARD_READY_MASK: u32 = 1 << 8 | 0xF << 9;

const IDENTIFICATION_HZ: u32 = 400_000;
const TRANSFER_HZ: u32 = 25_000_000;

const START_TIMEOUT_MS: u64 = 1500;
const WRITE_TIMEOUT_MS: u64 = 1000;
const ATTEMPTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    NoClock,
    NoCard,
    Timeout,
    Transfer,
    Stuck(u32),
}

impl From<sdhost::Error> for Error {
    fn from(error: sdhost::Error) -> Self {
        match error {
            sdhost::Error::Timeout => Error::Timeout,
            sdhost::Error::Transfer => Error::Transfer,
            sdhost::Error::Stuck(state) => Error::Stuck(state),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NoClock => "the firmware does not give the controller clock",
            Error::NoCard => "there is no card, or it does not answer",
            Error::Timeout => "the card has stopped answering",
            Error::Transfer => "transmission error",
            Error::Stuck(state) => {
                return write!(f, "the card does not finish writing ({state:#x})");
            }
        })
    }
}

pub struct Card {
    host: Host,
    core_hz: Option<u32>,
    /// Number that the card has chosen for itself.
    address: u32,
    /// Whether addresses are blocks (SDHC and SDXC) or bytes (SDSC).
    block_addressed: bool,
}

impl Card {
    /// Sets up the controller and the card. `core_hz` is the result of
    /// `mailbox::sd_clock`. Must be called from a task, and only once at a time.
    pub fn new(core_hz: Option<u32>) -> Result<Self, Error> {
        let mut card = Self {
            host: Host::new(core_hz.ok_or(Error::NoClock)?),
            core_hz,
            address: 0,
            block_addressed: false,
        };
        card.host.set_clock(IDENTIFICATION_HZ);

        card.host.command(GO_IDLE, 0)?;
        // Cards older than version 2 do not know SEND_IF_COND.
        let version_2 = card
            .host
            .command(SEND_IF_COND, IF_COND)
            .is_ok_and(|reply| reply & 0xFFF == IF_COND);

        let capacity = if version_2 { OCR_HIGH_CAPACITY } else { 0 };
        let deadline = timer::uptime_ms() + START_TIMEOUT_MS;
        let conditions = loop {
            let reply = card
                .app_command(APP_SEND_OP_COND, 0, capacity | OCR_VOLTAGES)
                .map_err(|_| Error::NoCard)?;
            if reply & OCR_READY != 0 {
                break reply;
            }
            if timer::uptime_ms() > deadline {
                return Err(Error::NoCard);
            }
            sched::sleep_ms(10);
        };
        card.block_addressed = conditions & OCR_HIGH_CAPACITY != 0;

        card.host.command(ALL_SEND_CID, 0)?;
        let address = card.host.command(SEND_RELATIVE_ADDRESS, 0)? & 0xFFFF_0000;
        card.address = address;
        card.host.command(SELECT_CARD, address)?;

        card.host.set_clock(TRANSFER_HZ);
        card.app_command(APP_SET_BUS_WIDTH, address, 0b10)?;
        card.host.use_4_bits();
        card.host.command(SET_BLOCK_LENGTH, BLOCK as u32)?;
        Ok(card)
    }

    /// Fills `buffer`, which must be a whole number of blocks, starting at block
    /// `first`.
    pub fn read(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), Error> {
        assert!(buffer.len().is_multiple_of(BLOCK), "reading partial blocks");
        let mut block = first;
        for part in buffer.chunks_mut(MAX_BLOCKS * BLOCK) {
            let mut attempt = 1;
            while let Err(error) = self.read_part(block, part) {
                // The card may have been left halfway through sending. If that was not
                // the case, the command fails and nothing happens.
                let _ = self.host.command(STOP_TRANSMISSION, 0);
                self.host.recover();
                if attempt == ATTEMPTS {
                    return Err(error);
                }
                attempt += 1;
            }
            block += (part.len() / BLOCK) as u32;
        }
        Ok(())
    }

    fn read_part(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), Error> {
        let address = self.address_of(first)?;
        let is_multiple = buffer.len() > BLOCK;
        let command = if is_multiple {
            READ_MULTIPLE
        } else {
            READ_SINGLE
        };
        let reply = self.host.read(command, address, buffer)?;
        if is_multiple {
            self.host.command(STOP_TRANSMISSION, 0)?;
        }
        if reply & CARD_READ_ERRORS != 0 {
            return Err(Error::Transfer);
        }
        Ok(())
    }

    /// Writes `data`, which must be a whole number of blocks, starting at block `first`.
    pub fn write(&mut self, first: u32, data: &[u8]) -> Result<(), Error> {
        assert!(data.len().is_multiple_of(BLOCK), "writing partial blocks");
        let mut block = first;
        for part in data.chunks(MAX_BLOCKS * BLOCK) {
            let mut attempt = 1;
            while let Err(error) = self.write_part(block, part) {
                if attempt == ATTEMPTS {
                    return Err(error);
                }
                attempt += 1;
                // It is not known how the card and the controller have been left.
                *self = Self::new(self.core_hz)?;
            }
            block += (part.len() / BLOCK) as u32;
        }
        Ok(())
    }

    fn write_part(&mut self, first: u32, data: &[u8]) -> Result<(), Error> {
        let address = self.address_of(first)?;
        let is_multiple = data.len() > BLOCK;
        let command = if is_multiple {
            WRITE_MULTIPLE
        } else {
            WRITE_SINGLE
        };
        let mut errors = self.host.write(command, address, data)?;
        if is_multiple {
            errors |= self.host.command(STOP_TRANSMISSION, 0)?;
        }
        // The data is safe only when the card is ready again.
        let deadline = timer::uptime_ms() + WRITE_TIMEOUT_MS;
        loop {
            let status = self.host.command(SEND_STATUS, self.address)?;
            errors |= status;
            if errors & CARD_WRITE_ERRORS != 0 {
                return Err(Error::Transfer);
            }
            if status & CARD_READY_MASK == CARD_READY {
                return Ok(());
            }
            if timer::uptime_ms() > deadline {
                return Err(Error::Timeout);
            }
            sched::yield_now();
        }
    }

    /// How the card calls a block.
    fn address_of(&self, block: u32) -> Result<u32, Error> {
        if self.block_addressed {
            Ok(block)
        } else {
            block.checked_mul(BLOCK as u32).ok_or(Error::Transfer)
        }
    }

    fn app_command(&mut self, command: u32, address: u32, argument: u32) -> Result<u32, Error> {
        self.host.command(APP_COMMAND, address)?;
        Ok(self.host.command(command, argument)?)
    }
}
