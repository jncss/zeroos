//! Xip Wi-Fi de la placa (família Broadcom 43430), connectat per SDIO.
//!
//! De moment només s'engega i s'identifica. Se segueixen els passos dels drivers de Linux
//! (`brcmfmac`) i de Circle (`ether4330.c`).

use crate::{
    emmc::{self, Host},
    gpio::{self, Function, Pull},
    sched, timer,
};
use core::fmt;

/// Pins del xip: encesa i rellotge lent, que configura el firmware de la GPU.
const POWER_PIN: u32 = 41;
const SLOW_CLOCK_PIN: u32 = 43;

const IDENTIFICATION_HZ: u32 = 400_000;
const TRANSFER_HZ: u32 = 25_000_000;

/// 3,2-3,4 V.
const OCR_VOLTAGES: u32 = 0b11 << 20;
const OCR_READY: u32 = 1 << 31;
/// Errors de la resposta R5: CRC, ordre il·legal, error, funció i adreça.
const IO_ERRORS: u32 = 0xCB00;

/// Funcions SDIO: la 0 és el control de l'SDIO mateix, i la 1, l'accés al xip.
const CONTROL: u32 = 0;
const CHIP: u32 = 1;

// Registres de la funció 0.
const FUNCTIONS_ENABLED: u32 = 0x02;
const FUNCTIONS_READY: u32 = 0x03;
const BUS_WIDTH: u32 = 0x07;
const BUS_WIDTH_4: u8 = 0b10;
/// Adreça, de tres bytes, de la llista de dades del fabricant.
const DESCRIPTION_POINTER: u32 = 0x09;

// Registres de la funció 1.
/// Tres bytes: part alta de l'adreça del bus intern que es veu a `WINDOW`.
const WINDOW_ADDRESS: u32 = 0x1_000A;
const CLOCK_CONTROL: u32 = 0x1_000E;
const PULL_UPS: u32 = 0x1_000F;

const CLOCK_FORCE: u8 = 1 << 0;
const CLOCK_REQUEST: u8 = 1 << 3;
const CLOCK_MANUAL: u8 = 1 << 5;
/// Rellotge bàsic i rellotge ràpid disponibles.
const CLOCK_AVAILABLE: u8 = 1 << 6 | 1 << 7;

/// La finestra fa 32 KB. El bit 15 demana accessos de 32 bits.
const WINDOW_SIZE: u32 = 0x8000;
const WINDOW_32_BITS: u32 = 0x8000;

/// Adreça, al bus intern, del registre que identifica el xip.
const CHIP_ID: u32 = 0x1800_0000;

const TIMEOUT_MS: u64 = 500;

#[derive(Debug, PartialEq)]
pub enum Error {
    NoClock,
    /// No respon a la primera ordre.
    NoAnswer,
    /// Ha respost, però ha fallat aquest pas.
    Failed(&'static str, emmc::Error),
    /// Una ordre ha acabat amb aquests errors.
    Rejected(&'static str, u32),
    NotReady(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NoClock => write!(f, "el firmware no dona el rellotge del controlador"),
            Error::NoAnswer => write!(f, "el xip no respon"),
            Error::Failed(step, emmc::Error::Timeout) => write!(f, "{step}: no respon"),
            Error::Failed(step, emmc::Error::Transfer) => {
                write!(f, "{step}: error de transmissio")
            }
            Error::Rejected(step, bits) => write!(f, "{step}: rebutjat ({bits:#x})"),
            Error::NotReady(step) => write!(f, "{step}: no acaba"),
        }
    }
}

/// Xip identificat.
#[derive(Debug, PartialEq)]
pub struct Chip {
    pub id: u16,
    pub revision: u8,
    /// Fabricant i model, segons l'SDIO.
    pub vendor: u16,
    pub device: u16,
}

/// Engega el xip, si cal, i l'identifica. `base_hz` és el resultat de
/// `mailbox::wifi_clock`. S'ha de cridar des d'una tasca.
pub fn identify(base_hz: Option<u32>) -> Result<Chip, Error> {
    let base_hz = base_hz.ok_or(Error::NoClock)?;
    for pin in 34..=39 {
        let pull = if pin == 34 { Pull::None } else { Pull::Up }; // 34: rellotge
        gpio::set_pull(pin, pull);
        gpio::set_function(pin, Function::Alt3);
    }
    // Normalment el firmware de la GPU ja l'ha engegat. Si no va bé, es torna a engegar.
    let attempt = || Bus::connect(base_hz)?.identify();
    attempt().or_else(|_| {
        power_cycle();
        attempt()
    })
}

/// Estat dels pins del xip, per saber què falla si no respon.
pub struct Pins;

impl fmt::Display for Pins {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for pin in [POWER_PIN, SLOW_CLOCK_PIN] {
            let function = gpio::function(pin);
            write!(
                f,
                "GPIO{pin}: funcio {function}, nivell {}; ",
                gpio::level(pin) as u8
            )?;
        }
        write!(f, "SDIO:")?;
        (34..=39).try_for_each(|pin| write!(f, " {}", gpio::level(pin) as u8))
    }
}

fn power_cycle() {
    gpio::set_level(POWER_PIN, false);
    gpio::set_function(POWER_PIN, Function::Output);
    sched::sleep_ms(20);
    gpio::set_level(POWER_PIN, true);
    sched::sleep_ms(150);
}

/// Comunicació amb el xip.
struct Bus {
    host: Host,
}

impl Bus {
    fn connect(base_hz: u32) -> Result<Self, Error> {
        let start = |error| Error::Failed("controlador", error);
        let mut host = Host::new(base_hz, IDENTIFICATION_HZ).map_err(start)?;
        host.command(emmc::GO_IDLE, 0).map_err(start)?;

        // La primera vegada només pregunta; després, li diu el voltatge.
        host.command(emmc::IO_SEND_OP_COND, 0)
            .map_err(|_| Error::NoAnswer)?;
        let mut is_ready = false;
        for _ in 0..50 {
            let reply = host.command(emmc::IO_SEND_OP_COND, OCR_VOLTAGES);
            is_ready = reply.map_err(|_| Error::NoAnswer)? & OCR_READY != 0;
            if is_ready {
                break;
            }
            sched::sleep_ms(10);
        }
        if !is_ready {
            return Err(Error::NotReady("engegada"));
        }

        let select = |error| Error::Failed("seleccio", error);
        let address = host
            .command(emmc::SEND_RELATIVE_ADDRESS, 0)
            .map_err(select)?;
        host.command(emmc::SELECT_CARD, address & 0xFFFF_0000)
            .map_err(select)?;
        host.set_clock(TRANSFER_HZ).map_err(select)?;
        Ok(Self { host })
    }

    fn identify(&mut self) -> Result<Chip, Error> {
        let (vendor, device) = self.description()?;

        let width = self.read(CONTROL, BUS_WIDTH, "amplada")?;
        self.write(CONTROL, BUS_WIDTH, width & !0b11 | BUS_WIDTH_4, "amplada")?;
        self.host.use_4_bits();

        let step = "acces al xip";
        let enabled = self.read(CONTROL, FUNCTIONS_ENABLED, step)?;
        self.write(CONTROL, FUNCTIONS_ENABLED, enabled | 1 << CHIP, step)?;
        self.wait_for(CONTROL, FUNCTIONS_READY, 1 << CHIP, step)?;

        // Fins que no té el rellotge bàsic en marxa, no se'n pot llegir la memòria.
        let step = "rellotge";
        self.write(CHIP, CLOCK_CONTROL, CLOCK_MANUAL | CLOCK_REQUEST, step)?;
        self.wait_for(CHIP, CLOCK_CONTROL, CLOCK_AVAILABLE, step)?;
        self.write(CHIP, CLOCK_CONTROL, CLOCK_MANUAL | CLOCK_FORCE, step)?;
        timer::delay_us(65);
        self.write(CHIP, PULL_UPS, 0, step)?;

        let word = self.read_memory(CHIP_ID, "identificacio")?;
        Ok(Chip {
            id: word as u16,
            revision: (word >> 16 & 0xF) as u8,
            vendor,
            device,
        })
    }

    /// Fabricant i model. Són en una llista d'elements amb tipus, mida i contingut.
    fn description(&mut self) -> Result<(u16, u16), Error> {
        const MANUFACTURER: u8 = 0x20;
        const END: u8 = 0xFF;
        const STEP: &str = "descripcio";
        let [low, middle, high] = self.read_bytes(CONTROL, DESCRIPTION_POINTER, STEP)?;
        let mut address = u32::from_le_bytes([low, middle, high, 0]);
        for _ in 0..32 {
            let [kind, size] = self.read_bytes(CONTROL, address, STEP)?;
            match kind {
                MANUFACTURER if size >= 4 => {
                    let [a, b, c, d] = self.read_bytes(CONTROL, address + 2, STEP)?;
                    return Ok((u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d])));
                }
                END => break,
                0 => address += 1, // farciment, sense mida
                _ => address += 2 + size as u32,
            }
        }
        Err(Error::NotReady(STEP))
    }

    /// Llegeix 32 bits del bus intern del xip.
    fn read_memory(&mut self, address: u32, step: &'static str) -> Result<u32, Error> {
        let window = address & !(WINDOW_SIZE - 1);
        for (register, shift) in (WINDOW_ADDRESS..).zip([8, 16, 24]) {
            self.write(CHIP, register, (window >> shift) as u8, step)?;
        }
        let offset = (address % WINDOW_SIZE) | WINDOW_32_BITS;
        // Quatre bytes en adreces consecutives.
        let argument = CHIP << 28 | 1 << 26 | offset << 9 | 4;
        let (reply, word) = self
            .host
            .read_word(emmc::IO_READ_EXTENDED, argument)
            .map_err(|error| Error::Failed(step, error))?;
        check(reply, step)?;
        Ok(word)
    }

    fn read_bytes<const N: usize>(
        &mut self,
        function: u32,
        address: u32,
        step: &'static str,
    ) -> Result<[u8; N], Error> {
        let mut bytes = [0; N];
        for (byte, address) in bytes.iter_mut().zip(address..) {
            *byte = self.read(function, address, step)?;
        }
        Ok(bytes)
    }

    /// Espera que un registre tingui algun dels bits de `mask`.
    fn wait_for(
        &mut self,
        function: u32,
        address: u32,
        mask: u8,
        step: &'static str,
    ) -> Result<(), Error> {
        let deadline = timer::uptime_ms() + TIMEOUT_MS;
        while self.read(function, address, step)? & mask == 0 {
            if timer::uptime_ms() > deadline {
                return Err(Error::NotReady(step));
            }
            sched::sleep_ms(1);
        }
        Ok(())
    }

    fn read(&mut self, function: u32, address: u32, step: &'static str) -> Result<u8, Error> {
        self.direct(function << 28 | address << 9, step)
    }

    fn write(
        &mut self,
        function: u32,
        address: u32,
        value: u8,
        step: &'static str,
    ) -> Result<(), Error> {
        let argument = 1 << 31 | function << 28 | address << 9 | value as u32;
        self.direct(argument, step).map(|_| ())
    }

    fn direct(&mut self, argument: u32, step: &'static str) -> Result<u8, Error> {
        let reply = self
            .host
            .command(emmc::IO_DIRECT, argument)
            .map_err(|error| Error::Failed(step, error))?;
        check(reply, step)?;
        Ok(reply as u8)
    }
}

fn check(reply: u32, step: &'static str) -> Result<(), Error> {
    match reply & IO_ERRORS {
        0 => Ok(()),
        errors => Err(Error::Rejected(step, errors)),
    }
}
