//! Controlador EMMC (Arasan, compatible SDHCI), connectat al xip Wi-Fi.
//!
//! Hi ha les ordres que necessiten els dispositius SDIO.

use crate::{mmio, timer};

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
const EVENT_WRITE_READY: u32 = 1 << 4;
const EVENT_READ_READY: u32 = 1 << 5;
const EVENT_ERRORS: u32 = 0xFFFF_8000;

// Camps del registre COMMAND. El número d'ordre va als bits 24-29.
const RESPONSE_48: u32 = 2 << 16;
const RESPONSE_48_BUSY: u32 = 3 << 16;
const CHECK_CRC: u32 = 1 << 19;
const CHECK_INDEX: u32 = 1 << 20;
const HAS_DATA: u32 = 1 << 21;
const FROM_CARD: u32 = 1 << 4;
const MULTIPLE_BLOCKS: u32 = 1 << 5 | 1 << 1; // i en compta els blocs

const CHECKED: u32 = RESPONSE_48 | CHECK_CRC | CHECK_INDEX;

pub const GO_IDLE: u32 = 0;
pub const SEND_RELATIVE_ADDRESS: u32 = 3 << 24 | CHECKED;
pub const IO_SEND_OP_COND: u32 = 5 << 24 | RESPONSE_48;
pub const SELECT_CARD: u32 = 7 << 24 | RESPONSE_48_BUSY | CHECK_CRC | CHECK_INDEX;
/// Llegeix o escriu un byte.
pub const IO_DIRECT: u32 = 52 << 24 | CHECKED;
/// Llegeix o escriu diversos bytes.
pub const IO_EXTENDED: u32 = 53 << 24 | CHECKED;

const TIMEOUT_MS: u64 = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Timeout,
    Transfer,
}

pub struct Host {
    /// Freqüència d'entrada del controlador.
    base_hz: u32,
    /// Temps mínim entre dues escriptures als registres.
    write_delay_us: u64,
}

impl Host {
    /// Reinicia el controlador i posa el rellotge del dispositiu a `hz`. `base_hz` és el
    /// resultat de `mailbox::wifi_clock`.
    pub fn new(base_hz: u32, hz: u32) -> Result<Self, Error> {
        let mut host = Self {
            base_hz,
            write_delay_us: write_delay_us(hz),
        };
        host.write(CONTROL1, CONTROL1_RESET_ALL);
        wait(|| mmio::read(CONTROL1) & CONTROL1_RESET_ALL == 0)?;
        host.write(CONTROL0, CONTROL0_POWER_3V3);
        timer::delay_us(2000);

        // Es fa per consulta: els esdeveniments s'anoten, però no interrompen.
        host.write(EVENTS_TO_IRQ, 0);
        host.write(EVENTS_RECORDED, u32::MAX);
        host.set_clock(hz)?;
        Ok(host)
    }

    /// Posa el rellotge del dispositiu tan ràpid com pugui sense passar de `hz`.
    pub fn set_clock(&mut self, hz: u32) -> Result<(), Error> {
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
        wait(|| mmio::read(CONTROL1) & CONTROL1_CLOCK_STABLE != 0)?;
        self.write(CONTROL1, control | CONTROL1_CLOCK_TO_CARD);
        self.write_delay_us = write_delay_us(self.base_hz / (2 * divider));
        timer::delay_us(2000); // calen 74 cicles abans de la primera ordre
        Ok(())
    }

    pub fn use_4_bits(&mut self) {
        self.write(CONTROL0, mmio::read(CONTROL0) | CONTROL0_4_BITS);
    }

    /// Envia una ordre sense dades i en retorna la resposta.
    pub fn command(&mut self, command: u32, argument: u32) -> Result<u32, Error> {
        let waits_busy = command & RESPONSE_48_BUSY == RESPONSE_48_BUSY;
        let mut busy = STATUS_COMMAND_BUSY;
        if waits_busy || command & HAS_DATA != 0 {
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

    /// Envia una ordre que llegeix `buffer`, repartit en blocs de `block` bytes. Totes dues
    /// mides han de ser múltiples de 4. Retorna la resposta.
    pub fn read(
        &mut self,
        command: u32,
        argument: u32,
        block: usize,
        buffer: &mut [u8],
    ) -> Result<u32, Error> {
        let command = command | HAS_DATA | FROM_CARD;
        let reply = self.start_transfer(command, argument, block, buffer.len())?;
        for part in buffer.chunks_mut(block) {
            self.wait_event(EVENT_READ_READY)?;
            for word in part.as_chunks_mut::<4>().0 {
                *word = mmio::read(DATA).to_le_bytes();
            }
        }
        self.wait_event(EVENT_TRANSFER_DONE)?;
        Ok(reply)
    }

    /// Com `read`, però escriu `data`.
    pub fn write_data(
        &mut self,
        command: u32,
        argument: u32,
        block: usize,
        data: &[u8],
    ) -> Result<u32, Error> {
        let reply = self.start_transfer(command | HAS_DATA, argument, block, data.len())?;
        for part in data.chunks(block) {
            self.wait_event(EVENT_WRITE_READY)?;
            for word in part.as_chunks::<4>().0 {
                // Les dades van a una memòria a part: no cal l'espera de `write`.
                mmio::write(DATA, u32::from_le_bytes(*word));
            }
        }
        self.wait_event(EVENT_TRANSFER_DONE)?;
        Ok(reply)
    }

    fn start_transfer(
        &mut self,
        command: u32,
        argument: u32,
        block: usize,
        size: usize,
    ) -> Result<u32, Error> {
        assert!(
            size > 0 && size.is_multiple_of(block) && block.is_multiple_of(4),
            "transferencia de blocs a mitges"
        );
        let blocks = (size / block) as u32;
        let multiple = if blocks > 1 { MULTIPLE_BLOCKS } else { 0 };
        self.wait_idle(STATUS_COMMAND_BUSY | STATUS_DATA_BUSY)?;
        self.write(BLOCK_SIZE_COUNT, blocks << 16 | block as u32);
        self.command(command | multiple, argument)
    }

    fn wait_idle(&mut self, busy: u32) -> Result<(), Error> {
        wait(|| mmio::read(STATUS) & busy == 0).or_else(|error| self.fail(error))
    }

    /// Espera un esdeveniment i l'esborra.
    fn wait_event(&mut self, event: u32) -> Result<(), Error> {
        if let Err(error) = wait(|| mmio::read(EVENTS) & (event | EVENT_ERRORS) != 0) {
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
            let _ = wait(|| mmio::read(CONTROL1) & reset == 0);
        }
        self.write(EVENTS, u32::MAX);
        Err(error)
    }

    /// Aquest controlador pot perdre una escriptura si l'anterior s'ha fet menys de dos
    /// cicles del rellotge del dispositiu abans.
    fn write(&self, register: usize, value: u32) {
        mmio::write(register, value);
        timer::delay_us(self.write_delay_us);
    }
}

fn write_delay_us(hz: u32) -> u64 {
    2_000_000 / hz as u64 + 1
}

fn wait(condition: impl FnMut() -> bool) -> Result<(), Error> {
    timer::wait_until(TIMEOUT_MS, condition)
        .then_some(())
        .ok_or(Error::Timeout)
}
