//! Lectura de la microSD.
//!
//! No hi ha cap ordre d'escriptura: les dades de la targeta no corren perill.

pub use crate::sdhost::BLOCK;
use crate::{
    sched,
    sdhost::{self, BUSY, Host, LONG_RESPONSE, MAX_BLOCKS, NO_RESPONSE},
    timer,
};
use core::fmt;

const GO_IDLE: u32 = NO_RESPONSE; // ordre 0
const ALL_SEND_CID: u32 = 2 | LONG_RESPONSE;
const SEND_RELATIVE_ADDRESS: u32 = 3;
const SELECT_CARD: u32 = 7 | BUSY;
const SEND_IF_COND: u32 = 8;
const STOP_TRANSMISSION: u32 = 12 | BUSY;
const SET_BLOCK_LENGTH: u32 = 16;
const READ_SINGLE: u32 = 17;
const READ_MULTIPLE: u32 = 18;
const APP_COMMAND: u32 = 55;
// Ordres d'aplicació: van precedides d'APP_COMMAND.
const APP_SET_BUS_WIDTH: u32 = 6;
const APP_SEND_OP_COND: u32 = 41;

/// 2,7-3,6 V, i patró que la targeta ha de repetir.
const IF_COND: u32 = 0x1AA;
const OCR_VOLTAGES: u32 = 0x00FF_8000;
const OCR_HIGH_CAPACITY: u32 = 1 << 30;
const OCR_READY: u32 = 1 << 31;
/// Errors de lectura a la resposta R1: adreça, longitud, ECC, controlador, altres.
const CARD_READ_ERRORS: u32 = 0xE038_0000;

const IDENTIFICATION_HZ: u32 = 400_000;
const TRANSFER_HZ: u32 = 25_000_000;

const START_TIMEOUT_MS: u64 = 1500;
const ATTEMPTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    NoClock,
    NoCard,
    Timeout,
    Transfer,
}

impl From<sdhost::Error> for Error {
    fn from(error: sdhost::Error) -> Self {
        match error {
            sdhost::Error::Timeout => Error::Timeout,
            sdhost::Error::Transfer => Error::Transfer,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NoClock => "el firmware no dona el rellotge del controlador",
            Error::NoCard => "no hi ha cap targeta, o no respon",
            Error::Timeout => "la targeta ha deixat de respondre",
            Error::Transfer => "error de transmissio",
        })
    }
}

pub struct Card {
    host: Host,
    /// Si les adreces són blocs (SDHC i SDXC) o bytes (SDSC).
    block_addressed: bool,
}

impl Card {
    /// Prepara el controlador i la targeta. `core_hz` és el resultat de
    /// `mailbox::sd_clock`. S'ha de cridar des d'una tasca, i un sol cop alhora.
    pub fn new(core_hz: Option<u32>) -> Result<Self, Error> {
        let mut card = Self {
            host: Host::new(core_hz.ok_or(Error::NoClock)?),
            block_addressed: false,
        };
        card.host.set_clock(IDENTIFICATION_HZ);

        card.host.command(GO_IDLE, 0)?;
        // Les targetes anteriors a la versió 2 no coneixen SEND_IF_COND.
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
        card.host.command(SELECT_CARD, address)?;

        card.host.set_clock(TRANSFER_HZ);
        card.app_command(APP_SET_BUS_WIDTH, address, 0b10)?;
        card.host.use_4_bits();
        card.host.command(SET_BLOCK_LENGTH, BLOCK as u32)?;
        Ok(card)
    }

    /// Omple `buffer`, que ha de fer un nombre enter de blocs, a partir del bloc
    /// `first`.
    pub fn read(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), Error> {
        assert!(
            buffer.len().is_multiple_of(BLOCK),
            "lectura de blocs a mitges"
        );
        let mut block = first;
        for part in buffer.chunks_mut(MAX_BLOCKS * BLOCK) {
            let mut attempt = 1;
            while let Err(error) = self.read_part(block, part) {
                // La targeta pot haver quedat a mig enviar. Si no era el cas,
                // l'ordre falla i no passa res.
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
        let address = if self.block_addressed {
            first
        } else {
            first.checked_mul(BLOCK as u32).ok_or(Error::Transfer)?
        };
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

    fn app_command(&mut self, command: u32, address: u32, argument: u32) -> Result<u32, Error> {
        self.host.command(APP_COMMAND, address)?;
        Ok(self.host.command(command, argument)?)
    }
}
