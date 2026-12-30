//! Lectura de la microSD amb el controlador EMMC (Arasan, compatible SDHCI).
//!
//! No hi ha cap ordre d'escriptura: les dades de la targeta no corren perill.

use crate::{
    gpio::{self, Function},
    mmio, sched, timer,
};
use core::fmt;

pub const BLOCK: usize = 512;

const BLOCK_SIZE_COUNT: usize = mmio::EMMC + 0x04;
const ARGUMENT: usize = mmio::EMMC + 0x08;
const COMMAND: usize = mmio::EMMC + 0x0C;
const RESPONSE: usize = mmio::EMMC + 0x10;
const DATA: usize = mmio::EMMC + 0x20;
const STATUS: usize = mmio::EMMC + 0x24;
const CONTROL0: usize = mmio::EMMC + 0x28;
const CONTROL1: usize = mmio::EMMC + 0x2C;
const EVENTS: usize = mmio::EMMC + 0x30;
const EVENTS_RECORDED: usize = mmio::EMMC + 0x34;
const EVENTS_TO_IRQ: usize = mmio::EMMC + 0x38;

const STATUS_COMMAND_BUSY: u32 = 1 << 0;
const STATUS_DATA_BUSY: u32 = 1 << 1;

const CONTROL0_4_BITS: u32 = 1 << 1;
const CONTROL0_POWER_3V3: u32 = 0xF << 8;

const CONTROL1_CLOCK_INTERNAL: u32 = 1 << 0;
const CONTROL1_CLOCK_STABLE: u32 = 1 << 1;
const CONTROL1_CLOCK_TO_CARD: u32 = 1 << 2;
const CONTROL1_MAX_DATA_TIMEOUT: u32 = 0xE << 16;
const CONTROL1_RESET_ALL: u32 = 1 << 24;
const CONTROL1_RESET_COMMAND: u32 = 1 << 25;
const CONTROL1_RESET_DATA: u32 = 1 << 26;

const EVENT_COMMAND_DONE: u32 = 1 << 0;
const EVENT_TRANSFER_DONE: u32 = 1 << 1;
const EVENT_READ_READY: u32 = 1 << 5;
const EVENT_ERRORS: u32 = 0xFFFF_8000;

// Camps del registre COMMAND.
const RESPONSE_136: u32 = 1 << 16;
const RESPONSE_48: u32 = 2 << 16;
const RESPONSE_48_BUSY: u32 = 3 << 16;
const CHECK_CRC: u32 = 1 << 19;
const CHECK_INDEX: u32 = 1 << 20;
const HAS_DATA: u32 = 1 << 21;
const ABORT: u32 = 3 << 22;
const FROM_CARD: u32 = 1 << 4;
const MULTIPLE: u32 = 1 << 5;
const COUNT_BLOCKS: u32 = 1 << 1;
/// El controlador envia tot sol STOP_TRANSMISSION en acabar.
const AUTO_STOP: u32 = 1 << 2;

const R1: u32 = RESPONSE_48 | CHECK_CRC | CHECK_INDEX;
const R1_BUSY: u32 = RESPONSE_48_BUSY | CHECK_CRC | CHECK_INDEX;

const GO_IDLE: u32 = 0;
const ALL_SEND_CID: u32 = 2 << 24 | RESPONSE_136 | CHECK_CRC;
const SEND_RELATIVE_ADDRESS: u32 = 3 << 24 | R1;
const SELECT_CARD: u32 = 7 << 24 | R1_BUSY;
const SEND_IF_COND: u32 = 8 << 24 | R1;
const STOP_TRANSMISSION: u32 = 12 << 24 | R1_BUSY | ABORT;
const SET_BLOCK_LENGTH: u32 = 16 << 24 | R1;
const READ_SINGLE: u32 = 17 << 24 | R1 | HAS_DATA | FROM_CARD;
const READ_MULTIPLE: u32 =
    18 << 24 | R1 | HAS_DATA | FROM_CARD | MULTIPLE | COUNT_BLOCKS | AUTO_STOP;
const APP_COMMAND: u32 = 55 << 24 | R1;
// Ordres d'aplicació: van precedides d'APP_COMMAND.
const APP_SET_BUS_WIDTH: u32 = 6 << 24 | R1;
const APP_SEND_OP_COND: u32 = 41 << 24 | RESPONSE_48;

/// 2,7-3,6 V, i patró que la targeta ha de repetir.
const IF_COND: u32 = 0x1AA;
const OCR_VOLTAGES: u32 = 0x00FF_8000;
const OCR_HIGH_CAPACITY: u32 = 1 << 30;
const OCR_READY: u32 = 1 << 31;
/// Errors de lectura a la resposta R1: adreça, longitud, ECC, controlador, altres.
const CARD_READ_ERRORS: u32 = 0xE038_0000;

const IDENTIFICATION_HZ: u32 = 400_000;
const TRANSFER_HZ: u32 = 25_000_000;

const COMMAND_TIMEOUT_MS: u64 = 500;
const START_TIMEOUT_MS: u64 = 1500;
const ATTEMPTS: usize = 3;
/// Blocs que es demanen de cop, com a màxim. El comptador és de 16 bits.
const MAX_BLOCKS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    NoClock,
    NoCard,
    Timeout,
    Transfer,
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
    /// Freqüència d'entrada del controlador.
    base_hz: u32,
    /// Temps mínim entre dues escriptures als registres.
    write_delay_us: u64,
    /// Si les adreces són blocs (SDHC i SDXC) o bytes (SDSC).
    block_addressed: bool,
}

impl Card {
    /// Prepara el controlador i la targeta. `base_hz` és el resultat de
    /// `mailbox::sd_clock`. S'ha de cridar des d'una tasca, i un sol cop alhora.
    pub fn new(base_hz: Option<u32>) -> Result<Self, Error> {
        let mut card = Self {
            base_hz: base_hz.ok_or(Error::NoClock)?,
            write_delay_us: 0,
            block_addressed: false,
        };
        card.reset_controller()?;

        card.command(GO_IDLE, 0)?;
        // Les targetes anteriors a la versió 2 no coneixen SEND_IF_COND.
        let version_2 = card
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

        card.command(ALL_SEND_CID, 0)?;
        let address = card.command(SEND_RELATIVE_ADDRESS, 0)? & 0xFFFF_0000;
        card.command(SELECT_CARD, address)?;

        card.set_clock(TRANSFER_HZ)?;
        card.app_command(APP_SET_BUS_WIDTH, address, 0b10)?;
        card.write(CONTROL0, mmio::read(CONTROL0) | CONTROL0_4_BITS);
        card.command(SET_BLOCK_LENGTH, BLOCK as u32)?;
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
                let _ = self.command(STOP_TRANSMISSION, 0);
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
        let blocks = (buffer.len() / BLOCK) as u32;
        let address = if self.block_addressed {
            first
        } else {
            first.checked_mul(BLOCK as u32).ok_or(Error::Transfer)?
        };

        let command = if blocks == 1 {
            READ_SINGLE
        } else {
            READ_MULTIPLE
        };
        self.wait_idle(STATUS_COMMAND_BUSY | STATUS_DATA_BUSY)?;
        self.write(BLOCK_SIZE_COUNT, blocks << 16 | BLOCK as u32);
        if self.command(command, address)? & CARD_READ_ERRORS != 0 {
            return self.fail(Error::Transfer);
        }

        // Si aquesta tasca perd el torn a mitja lectura, el controlador para el
        // rellotge de la targeta quan té la memòria plena: no es perd res.
        for block in buffer.as_chunks_mut::<BLOCK>().0 {
            self.wait_event(EVENT_READ_READY)?;
            for word in block.as_chunks_mut::<4>().0 {
                *word = mmio::read(DATA).to_le_bytes();
            }
        }
        self.wait_event(EVENT_TRANSFER_DONE)
    }

    fn reset_controller(&mut self) -> Result<(), Error> {
        // Aquest controlador també pot estar connectat al xip Wi-Fi (34-39).
        for pin in 34..=39 {
            gpio::set_function(pin, Function::Input);
        }
        for pin in 48..=53 {
            gpio::set_function(pin, Function::Alt3);
            gpio::enable_pull_up(pin);
        }

        self.write_delay_us = write_delay_us(IDENTIFICATION_HZ);
        self.write(CONTROL1, CONTROL1_RESET_ALL);
        wait_until(COMMAND_TIMEOUT_MS, || {
            mmio::read(CONTROL1) & CONTROL1_RESET_ALL == 0
        })?;
        self.write(CONTROL0, CONTROL0_POWER_3V3);
        timer::delay_us(2000);

        // Es fa per consulta: els esdeveniments s'anoten, però no interrompen.
        self.write(EVENTS_TO_IRQ, 0);
        self.write(EVENTS_RECORDED, u32::MAX);
        self.set_clock(IDENTIFICATION_HZ)
    }

    /// Posa el rellotge de la targeta tan ràpid com pugui sense passar de `hz`.
    fn set_clock(&mut self, hz: u32) -> Result<(), Error> {
        self.wait_idle(STATUS_COMMAND_BUSY | STATUS_DATA_BUSY)?;

        // La freqüència es divideix per 2 * `divider`, que ha de ser potència de 2.
        let mut divider = 1;
        while self.base_hz / (2 * divider) > hz && divider < 512 {
            divider *= 2;
        }
        let bits = (divider & 0xFF) << 8 | (divider >> 8) << 6;

        self.write(CONTROL1, CONTROL1_MAX_DATA_TIMEOUT); // para el rellotge
        timer::delay_us(2000);
        let control = CONTROL1_MAX_DATA_TIMEOUT | bits | CONTROL1_CLOCK_INTERNAL;
        self.write(CONTROL1, control);
        wait_until(COMMAND_TIMEOUT_MS, || {
            mmio::read(CONTROL1) & CONTROL1_CLOCK_STABLE != 0
        })?;
        self.write(CONTROL1, control | CONTROL1_CLOCK_TO_CARD);
        self.write_delay_us = write_delay_us(self.base_hz / (2 * divider));
        timer::delay_us(2000); // la targeta necessita 74 cicles abans de la primera ordre
        Ok(())
    }

    fn app_command(&mut self, command: u32, address: u32, argument: u32) -> Result<u32, Error> {
        self.command(APP_COMMAND, address)?;
        self.command(command, argument)
    }

    /// Envia una ordre i en retorna els primers 32 bits de la resposta. Si porta
    /// dades, les ha de llegir qui crida.
    fn command(&mut self, command: u32, argument: u32) -> Result<u32, Error> {
        let waits_busy = command & RESPONSE_48_BUSY == RESPONSE_48_BUSY;
        let mut busy = STATUS_COMMAND_BUSY;
        if (waits_busy || command & HAS_DATA != 0) && command & ABORT != ABORT {
            busy |= STATUS_DATA_BUSY;
        }
        self.wait_idle(busy)?;

        self.write(EVENTS, u32::MAX); // oblida els anteriors
        self.write(ARGUMENT, argument);
        self.write(COMMAND, command);
        self.wait_event(EVENT_COMMAND_DONE)?;
        let reply = mmio::read(RESPONSE);
        if waits_busy {
            self.wait_event(EVENT_TRANSFER_DONE)?;
        }
        Ok(reply)
    }

    fn wait_idle(&mut self, busy: u32) -> Result<(), Error> {
        wait_until(COMMAND_TIMEOUT_MS, || mmio::read(STATUS) & busy == 0)
            .or_else(|error| self.fail(error))
    }

    /// Espera un esdeveniment i l'esborra.
    fn wait_event(&mut self, event: u32) -> Result<(), Error> {
        let result = wait_until(COMMAND_TIMEOUT_MS, || {
            mmio::read(EVENTS) & (event | EVENT_ERRORS) != 0
        });
        if let Err(error) = result {
            return self.fail(error);
        }
        if mmio::read(EVENTS) & EVENT_ERRORS != 0 {
            return self.fail(Error::Transfer);
        }
        self.write(EVENTS, event);
        Ok(())
    }

    /// Després d'un error, deixa el controlador a punt per a una altra ordre.
    fn fail(&mut self, error: Error) -> Result<(), Error> {
        // Per separat: hi ha versions de QEMU que no fan cas de les dues alhora.
        for reset in [CONTROL1_RESET_COMMAND, CONTROL1_RESET_DATA] {
            self.write(CONTROL1, mmio::read(CONTROL1) | reset);
            let _ = wait_until(COMMAND_TIMEOUT_MS, || mmio::read(CONTROL1) & reset == 0);
        }
        self.write(EVENTS, u32::MAX);
        Err(error)
    }

    /// Aquest controlador pot perdre una escriptura si l'anterior s'ha fet menys de
    /// dos cicles del rellotge de la targeta abans.
    fn write(&self, register: usize, value: u32) {
        mmio::write(register, value);
        timer::delay_us(self.write_delay_us);
    }
}

fn write_delay_us(hz: u32) -> u64 {
    2_000_000 / hz as u64 + 1
}

fn wait_until(timeout_ms: u64, mut condition: impl FnMut() -> bool) -> Result<(), Error> {
    let deadline = timer::uptime_ms() + timeout_ms;
    loop {
        // L'hora es mira abans que la condició: si la tasca perd el torn entremig,
        // no es dona per esgotat un temps en què no s'ha pogut comprovar res.
        let expired = timer::uptime_ms() > deadline;
        if condition() {
            return Ok(());
        }
        if expired {
            return Err(Error::Timeout);
        }
        core::hint::spin_loop();
    }
}
