//! Controlador SDHOST, connectat a la microSD.
//!
//! No està documentat: se segueixen els drivers de Linux (`bcm2835.c`) i U-Boot
//! (`bcm2835_sdhost.c`). Només serveix per llegir: no hi ha manera d'enviar dades a la
//! targeta.

use crate::{
    gpio::{self, Function, Pull},
    mmio, sched, timer,
};

pub const BLOCK: usize = 512;
/// Blocs que es poden llegir de cop. El comptador és de 9 bits.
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

// Camps de COMMAND, a més del número d'ordre.
const COMMAND_NEW: u32 = 1 << 15;
const COMMAND_FAILED: u32 = 1 << 14;
/// La targeta pot trigar a estar a punt després de respondre.
pub const BUSY: u32 = 1 << 11;
pub const NO_RESPONSE: u32 = 1 << 10;
pub const LONG_RESPONSE: u32 = 1 << 9;
pub const READ: u32 = 1 << 6;

const STATUS_BUSY_END: u32 = 1 << 10;
const STATUS_TIMEOUTS: u32 = 1 << 7 | 1 << 6; // dades i ordre
const STATUS_ERRORS: u32 = STATUS_TIMEOUTS | 1 << 5 | 1 << 4 | 1 << 3; // CRC16, CRC7, memòria
const STATUS_ALL: u32 = 0x7F8;

const CONFIG_BUSY_END: u32 = 1 << 10; // sense això no s'activa STATUS_BUSY_END
const CONFIG_SLOW_CARD: u32 = 1 << 3; // fa servir sempre tots els bits del divisor
const CONFIG_4_BITS: u32 = 1 << 2;
const CONFIG_WIDE_INTERNAL: u32 = 1 << 1;
const CONFIG_BASE: u32 = CONFIG_BUSY_END | CONFIG_SLOW_CARD | CONFIG_WIDE_INTERNAL;

// Camps de DEBUG: estat intern, i paraules que hi ha a la memòria intermèdia.
const DEBUG_STATE: u32 = 0xF;
const STATE_IDENTIFICATION: u32 = 0;
const STATE_IDLE: u32 = 1;
const DEBUG_FORCE_IDLE: u32 = 1 << 19;
/// Llindars de la memòria intermèdia, a 4 paraules per un error del xip.
const DEBUG_THRESHOLDS: u32 = 0x1F << 14 | 0x1F << 9;
const DEBUG_THRESHOLDS_4: u32 = 4 << 14 | 4 << 9;

const TIMEOUT_MS: u64 = 500;
const MAX_DIVIDER: u32 = 0x7FF + 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Timeout,
    Transfer,
}

pub struct Host {
    /// Freqüència màxima del rellotge del qual surt el de la targeta.
    core_hz: u32,
}

impl Host {
    /// Connecta la targeta al controlador i el reinicia. S'ha de cridar des d'una tasca.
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
        Self { core_hz }
    }

    /// Posa el rellotge de la targeta tan ràpid com pugui sense passar de `hz`.
    pub fn set_clock(&mut self, hz: u32) {
        let divider = self.core_hz.div_ceil(hz).clamp(2, MAX_DIVIDER);
        mmio::write(CLOCK_DIVIDER, divider - 2);
        mmio::write(TIMEOUT, self.core_hz / divider / 2); // mig segon
        timer::delay_us(2000); // la targeta necessita 74 cicles abans de la primera ordre
    }

    pub fn use_4_bits(&mut self) {
        // QEMU no deixa llegir aquest registre.
        mmio::write(CONFIG, CONFIG_BASE | CONFIG_4_BITS);
    }

    /// Envia una ordre i en retorna els primers 32 bits de la resposta.
    pub fn command(&mut self, command: u32, argument: u32) -> Result<u32, Error> {
        self.start_command(command, argument)?;
        self.finish_command(command)
    }

    /// Envia una ordre de lectura i omple `buffer`, que ha de fer entre 1 i `MAX_BLOCKS`
    /// blocs sencers. Retorna la resposta. Si falla, cal cridar `recover`.
    pub fn read(&mut self, command: u32, argument: u32, buffer: &mut [u8]) -> Result<u32, Error> {
        mmio::write(BLOCK_SIZE, BLOCK as u32);
        mmio::write(BLOCK_COUNT, (buffer.len() / BLOCK) as u32);
        let reply = self.command(command | READ, argument)?;

        // Si aquesta tasca perd el torn a mitja lectura, el controlador para el rellotge
        // de la targeta quan té la memòria plena: no es perd res.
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
        // Els errors de CRC no se saben fins que s'ha acabat el bloc.
        self.wait_idle()?;
        if mmio::read(STATUS) & STATUS_ERRORS != 0 {
            return Err(take_error());
        }
        Ok(reply)
    }

    /// Espera que acabi la transferència de dades, un cop llegides totes.
    fn wait_idle(&mut self) -> Result<(), Error> {
        const READING: u32 = 2;
        const READ_WAIT: u32 = 4;
        let start = timer::uptime_ms();
        let is_idle = timer::wait_until(TIMEOUT_MS, || {
            let debug = mmio::read(DEBUG);
            match debug & DEBUG_STATE {
                STATE_IDENTIFICATION | STATE_IDLE => true,
                READING if timer::uptime_ms() - start < 10 => false, // encara pot acabar
                // Ja té tots els blocs, però d'aquests estats no en surt tot sol.
                READING | READ_WAIT => {
                    mmio::write(DEBUG, debug | DEBUG_FORCE_IDLE);
                    true
                }
                _ => false,
            }
        });
        is_idle.then_some(()).ok_or(Error::Timeout)
    }

    /// Després d'una lectura fallida, deixa el controlador a punt per a una altra ordre.
    /// Abans cal haver fet que la targeta deixi d'enviar dades.
    pub fn recover(&mut self) {
        mmio::write(DEBUG, mmio::read(DEBUG) | DEBUG_FORCE_IDLE);
        // Llença el que hagi quedat a la memòria intermèdia.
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
        mmio::write(STATUS, STATUS_ERRORS | STATUS_BUSY_END); // oblida els anteriors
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

    /// Espera que s'acabi d'enviar l'última ordre, i retorna el registre COMMAND.
    fn wait_command(&mut self) -> Result<u32, Error> {
        let is_done = timer::wait_until(TIMEOUT_MS, || mmio::read(COMMAND) & COMMAND_NEW == 0);
        is_done.then(|| mmio::read(COMMAND)).ok_or(Error::Timeout)
    }
}

/// Paraules llegides de la targeta que esperen a la memòria intermèdia.
fn words_available() -> u32 {
    mmio::read(DEBUG) >> 4 & 0x1F
}

/// Interpreta l'error que indica STATUS, i l'esborra.
fn take_error() -> Error {
    let status = mmio::read(STATUS);
    mmio::write(STATUS, STATUS_ERRORS);
    if status & STATUS_ERRORS & !STATUS_TIMEOUTS != 0 {
        Error::Transfer
    } else {
        Error::Timeout
    }
}
