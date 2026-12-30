//! Xip Wi-Fi de la placa (família Broadcom 43430): identificació, càrrega del firmware i
//! arrencada.
//!
//! El xip té un processador i una memòria propis, que es veuen per un bus intern. Cada part
//! del xip («core») hi té uns registres i uns altres per reiniciar-la. Se segueixen els
//! drivers de Linux (`brcmfmac`) i de Circle (`ether4330.c`).

use crate::{
    gpio::{self, Function, Pull},
    sched,
    sdio::{Address, Device},
    timer,
    wifi::{Cause, Error, Step},
};
use alloc::vec;
use core::fmt;

/// Pins del xip: encesa i rellotge lent, que configura el firmware de la GPU.
const POWER_PIN: u32 = 41;
const SLOW_CLOCK_PIN: u32 = 43;

/// Funcions SDIO: accés al bus intern i cua de paquets.
const BUS: u32 = 1;
const PACKETS: u32 = 2;
const BUS_BLOCK: usize = 64;
const PACKETS_BLOCK: usize = 512;

// Registres de la funció 1.
/// Tres bytes: part alta de l'adreça del bus intern que es veu a la finestra.
const WINDOW_ADDRESS: u32 = 0x1_000A;
const PACKET_CONTROL: u32 = 0x1_000D;
const CLOCK_CONTROL: u32 = 0x1_000E;
const PULL_UPS: u32 = 0x1_000F;
/// Dos bytes: el que queda per llegir del paquet actual.
const PACKET_REST: u32 = 0x1_001B;

const PACKET_DISCARD: u8 = 1 << 0;

const CLOCK_FORCE_BASIC: u8 = 1 << 0;
const CLOCK_FORCE_FAST: u8 = 1 << 1;
const CLOCK_REQUEST_BASIC: u8 = 1 << 3;
const CLOCK_REQUEST_FAST: u8 = 1 << 4;
const CLOCK_MANUAL: u8 = 1 << 5;
const CLOCK_BASIC_READY: u8 = 1 << 6;
const CLOCK_FAST_READY: u8 = 1 << 7;

/// La finestra fa 32 KB. El bit 15 demana accessos de 32 bits.
const WINDOW_SIZE: u32 = 0x8000;
const WINDOW_32_BITS: u32 = 0x8000;

// Adreces fixes del bus intern: identificació, i on comença la llista de cores.
const CHIP_ID: u32 = 0x1800_0000;
const CORE_LIST_POINTER: u32 = 0x1800_00FC;

// Registres del core comú.
const COMMON_PULL_UPS: u32 = 0x58;
const COMMON_PULL_DOWNS: u32 = 0x5C;

// Registres del core de memòria.
const RAM_INFO: u32 = 0x00;
const RAM_BANK: u32 = 0x10;
const RAM_BANK_INFO: u32 = 0x40;
const RAM_BANK_REMAP: u32 = 0x44;

// Registres del core SDIO.
const EVENTS: u32 = 0x20;
const EVENTS_MASK: u32 = 0x24;
const TO_CHIP: u32 = 0x40;
const TO_CHIP_DATA: u32 = 0x48;
const FROM_CHIP_DATA: u32 = 0x4C;

const EVENT_FLOW_CHANGE: u32 = 1 << 5;
const EVENT_PACKET: u32 = 1 << 6;
const EVENT_MESSAGE: u32 = 1 << 7;
const MESSAGE_ACKNOWLEDGE: u32 = 1 << 1;
const MESSAGE_HALTED: u32 = 1 << 4;
const PROTOCOL_VERSION: u32 = 4 << 16;

// Registres per reiniciar un core.
const CORE_CONTROL: u32 = 0x408;
const CORE_RESET: u32 = 0x800;
const CORE_CLOCK: u32 = 1 << 0;
const CORE_FORCE_CLOCK: u32 = 1 << 1;
const RADIO_CLOCK: u32 = 1 << 2;
const RADIO_RESET: u32 = 1 << 3;

const TIMEOUT_MS: u64 = 500;
/// El firmware engega el rellotge ràpid quan ja ha arrencat.
const START_TIMEOUT_MS: u64 = 5000;
const ATTEMPTS: usize = 3;

pub struct Chip {
    device: Device,
    /// Part del bus intern que es veu ara a la finestra.
    window: Option<u32>,
    cores: Cores,
    pub id: u16,
    pub revision: u8,
    /// Fabricant i model, segons l'SDIO.
    pub vendor: u16,
    pub model: u16,
}

/// Adreces dels cores que fan falta: registres, o registres per reiniciar-los.
#[derive(Default)]
struct Cores {
    common: u32,
    sdio: u32,
    ram: u32,
    ram_revision: u8,
    ram_reset: u32,
    processor_reset: u32,
    radio_reset: u32,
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

impl Chip {
    /// Engega el xip, si cal, i l'identifica. `base_hz` és el resultat de
    /// `mailbox::wifi_clock`. S'ha de cridar des d'una tasca.
    pub fn identify(base_hz: u32) -> Result<Self, Error> {
        for pin in 34..=39 {
            let pull = if pin == 34 { Pull::None } else { Pull::Up }; // 34: rellotge
            gpio::set_pull(pin, pull);
            gpio::set_function(pin, Function::Alt3);
        }
        // Normalment el firmware de la GPU ja l'ha engegat. Si no va bé, es torna a engegar.
        Self::try_identify(base_hz).or_else(|_| {
            power_cycle();
            Self::try_identify(base_hz)
        })
    }

    fn try_identify(base_hz: u32) -> Result<Self, Error> {
        let mut device = Device::connect(base_hz).step("connexio")?;
        let (vendor, model) = device.description().step("descripcio")?;
        let mut chip = Self {
            device,
            window: None,
            cores: Cores::default(),
            id: 0,
            revision: 0,
            vendor,
            model,
        };
        chip.device
            .enable(BUS, BUS_BLOCK as u16, TIMEOUT_MS)
            .step("acces al xip")?;
        chip.start_basic_clock().step("rellotge")?;
        let word = chip.read_register(CHIP_ID).step("identificacio")?;
        chip.id = word as u16;
        chip.revision = (word >> 16 & 0xF) as u8;
        Ok(chip)
    }

    /// Fins que no té el rellotge bàsic en marxa, no se'n pot llegir la memòria.
    fn start_basic_clock(&mut self) -> Result<(), Cause> {
        self.set_clock(CLOCK_MANUAL | CLOCK_REQUEST_BASIC)?;
        let ready = CLOCK_BASIC_READY | CLOCK_FAST_READY;
        self.device
            .wait_for(BUS, CLOCK_CONTROL, ready, TIMEOUT_MS)?;
        self.set_clock(CLOCK_MANUAL | CLOCK_FORCE_BASIC)?;
        timer::delay_us(65);
        self.device.write_byte(BUS, PULL_UPS, 0)
    }

    fn set_clock(&mut self, value: u8) -> Result<(), Cause> {
        self.device.write_byte(BUS, CLOCK_CONTROL, value)
    }

    /// Copia el firmware a la memòria del xip i l'engega. `settings` és el fitxer amb la
    /// configuració de la placa.
    pub fn start(&mut self, firmware: &[u8], settings: &[u8]) -> Result<(), Error> {
        self.find_cores().step("parts del xip")?;
        let ram_size = self.prepare_memory().step("memoria del xip")?;
        self.load(firmware, settings, ram_size)
            .step("copia del firmware")?;
        self.write_register(self.cores.sdio + EVENTS, u32::MAX)
            .and_then(|()| self.reset_core(self.cores.processor_reset, 0, 0))
            .step("engegada del firmware")?;
        self.connect_firmware().step("arrencada del firmware")
    }

    /// Llegeix la llista de cores. Cada un té una descripció seguida de les seves adreces.
    fn find_cores(&mut self) -> Result<(), Cause> {
        const COMMON: u32 = 0x800;
        const RAM: u32 = 0x80E;
        const RADIO: u32 = 0x812;
        const SDIO: u32 = 0x829;
        const PROCESSOR: u32 = 0x82A; // Cortex-M3

        let list = self.read_register(CORE_LIST_POINTER)?;
        let mut bytes = [0; 512];
        self.read_memory(list, &mut bytes)?;
        let mut words = bytes
            .as_chunks()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .peekable();

        let mut found = Cores::default();
        let (mut core, mut revision, mut reset_kind) = (0, 0, 0);
        while let Some(word) = words.next() {
            // Tipus de cada paraula. En les adreces, el bit 3 vol dir que en ve una altra
            // amb la part alta.
            match word & 0xF {
                0xF => break,
                0x1 => {
                    if let Some(second) = words.next_if(|second| second & 0xF == 1) {
                        core = word >> 8 & 0xFFF;
                        revision = (second >> 24) as u8;
                        // Els cores que poden iniciar accessos es reinicien pel costat 3.
                        let is_master = words.peek().is_some_and(|word| word & 0xF == 3);
                        reset_kind = if is_master { 3 } else { 2 };
                    }
                }
                0x5 | 0xD => {
                    if word & 1 << 3 != 0 {
                        words.next();
                    }
                    let size = word >> 4 & 0b11;
                    if size == 3 {
                        // La mida va en una altra paraula.
                        if words.next().is_some_and(|size| size & 1 << 3 != 0) {
                            words.next();
                        }
                    }
                    if size > 1 {
                        continue; // els registres fan 4 o 8 KB: això és memòria
                    }
                    let kind = word >> 6 & 0b11;
                    let is_reset = match kind {
                        0 => false,
                        kind if kind == reset_kind => true,
                        _ => continue,
                    };
                    let slot = match (core, is_reset) {
                        (COMMON, false) => &mut found.common,
                        (SDIO, false) => &mut found.sdio,
                        (RAM, false) => {
                            found.ram_revision = revision;
                            &mut found.ram
                        }
                        (RAM, true) => &mut found.ram_reset,
                        (PROCESSOR, true) => &mut found.processor_reset,
                        (RADIO, true) => &mut found.radio_reset,
                        _ => continue,
                    };
                    // Si en té més d'una, la bona és la primera.
                    if *slot == 0 {
                        *slot = word & 0xFFFF_F000;
                    }
                }
                _ => {}
            }
        }
        let needed = [
            found.common,
            found.sdio,
            found.ram,
            found.ram_reset,
            found.processor_reset,
            found.radio_reset,
        ];
        // Les revisions 0-7 i 12 de la memòria es mesuren d'una altra manera.
        if needed.contains(&0) || matches!(found.ram_revision, 0..=7 | 12) {
            return Err(Cause::Unsupported);
        }
        self.cores = found;
        Ok(())
    }

    /// Atura el processador, i deixa la memòria a punt. En retorna la mida.
    fn prepare_memory(&mut self) -> Result<u32, Cause> {
        self.stop_core(self.cores.processor_reset, 0, 0)?;
        let reset = RADIO_RESET | RADIO_CLOCK;
        self.reset_core(self.cores.radio_reset, reset, RADIO_CLOCK)?;
        self.reset_core(self.cores.ram_reset, 0, 0)?;

        let ram = self.cores.ram;
        let banks_mask = if self.cores.ram_revision >= 23 {
            0x1F
        } else {
            0xF
        };
        let banks = self.read_register(ram + RAM_INFO)? >> 4 & banks_mask;
        let mut size = 0;
        for bank in 0..banks {
            self.write_register(ram + RAM_BANK, bank)?;
            let info = self.read_register(ram + RAM_BANK_INFO)?;
            size += ((info & 0x7F) + 1) * 8192;
        }
        // Aquesta família té el banc 3 desviat.
        self.write_register(ram + RAM_BANK, 3)?;
        self.write_register(ram + RAM_BANK_REMAP, 0)?;

        self.write_register(self.cores.common + COMMON_PULL_UPS, 0)?;
        self.write_register(self.cores.common + COMMON_PULL_DOWNS, 0)?;
        Ok(size)
    }

    /// El firmware va al principi de la memòria i la configuració, al final.
    fn load(&mut self, firmware: &[u8], settings: &[u8], ram_size: u32) -> Result<(), Cause> {
        self.set_clock(CLOCK_REQUEST_BASIC)?;
        self.device
            .wait_for(BUS, CLOCK_CONTROL, CLOCK_BASIC_READY, TIMEOUT_MS)?;

        let mut firmware = firmware.to_vec();
        firmware.resize(firmware.len().next_multiple_of(4), 0);

        let mut settings = condense(settings);
        // L'última paraula en diu la mida, i la repeteix invertida.
        let words = (settings.len() / 4) as u32;
        settings.extend((words & 0xFFFF | !words << 16).to_le_bytes());

        if firmware.len() + settings.len() > ram_size as usize {
            return Err(Cause::Unsupported);
        }
        let settings_address = ram_size - settings.len() as u32;
        for (address, data) in [(0, &firmware), (settings_address, &settings)] {
            self.write_memory(address, data)?;
            let mut copy = vec![0; data.len()];
            self.read_memory(address, &mut copy)?;
            if copy != *data {
                return Err(Cause::Damaged);
            }
        }
        Ok(())
    }

    /// Espera que el firmware arrenqui, i obre la cua de paquets.
    fn connect_firmware(&mut self) -> Result<(), Cause> {
        self.set_clock(0)?;
        sched::sleep_ms(1);
        self.set_clock(CLOCK_REQUEST_FAST)?;
        self.device
            .wait_for(BUS, CLOCK_CONTROL, CLOCK_FAST_READY, START_TIMEOUT_MS)?;
        // Si es deixés parar el rellotge, el xip s'adormiria i caldria despertar-lo.
        self.set_clock(CLOCK_REQUEST_FAST | CLOCK_FORCE_FAST)?;
        sched::sleep_ms(10);

        let sdio = self.cores.sdio;
        self.write_register(sdio + TO_CHIP_DATA, PROTOCOL_VERSION)?;
        let events = EVENT_FLOW_CHANGE | EVENT_PACKET | EVENT_MESSAGE;
        self.write_register(sdio + EVENTS_MASK, events)?;
        self.device
            .enable(PACKETS, PACKETS_BLOCK as u16, START_TIMEOUT_MS)
    }

    /// Atén els avisos del firmware. Falla si diu que s'ha aturat per un error.
    pub fn check_firmware(&mut self) -> Result<(), Cause> {
        let sdio = self.cores.sdio;
        let events = self.read_register(sdio + EVENTS)?;
        if events == 0 {
            return Ok(());
        }
        self.write_register(sdio + EVENTS, events)?; // els esborra
        if events & EVENT_MESSAGE != 0 {
            let message = self.read_register(sdio + FROM_CHIP_DATA)?;
            self.write_register(sdio + TO_CHIP, MESSAGE_ACKNOWLEDGE)?;
            if message & MESSAGE_HALTED != 0 {
                return Err(Cause::Halted);
            }
        }
        Ok(())
    }

    /// Llegeix de la cua de paquets. La mida ha de ser múltiple de 4.
    pub fn read_packet(&mut self, buffer: &mut [u8]) -> Result<(), Cause> {
        self.device
            .read(PACKETS, Address::Fixed(0), PACKETS_BLOCK, buffer)
    }

    /// Escriu a la cua de paquets. La mida ha de ser múltiple de 4.
    pub fn write_packet(&mut self, data: &[u8]) -> Result<(), Cause> {
        self.device
            .write(PACKETS, Address::Fixed(0), PACKETS_BLOCK, data)
    }

    /// Llença el que queda del paquet que s'estava llegint.
    pub fn discard_packet(&mut self) -> Result<(), Cause> {
        self.device
            .write_byte(BUS, PACKET_CONTROL, PACKET_DISCARD)?;
        let deadline = timer::uptime_ms() + TIMEOUT_MS;
        while self.device.read_byte(BUS, PACKET_REST)? != 0
            || self.device.read_byte(BUS, PACKET_REST + 1)? != 0
        {
            if timer::uptime_ms() > deadline {
                return Err(Cause::NotReady);
            }
        }
        Ok(())
    }

    /// Atura un core. `before` i `during` són bits propis del core, per abans d'aturar-lo i
    /// per mentre està aturat.
    fn stop_core(&mut self, core: u32, before: u32, during: u32) -> Result<(), Cause> {
        const CLOCKS: u32 = CORE_CLOCK | CORE_FORCE_CLOCK;
        if self.read_register(core + CORE_RESET)? & 1 == 0 {
            self.write_register(core + CORE_CONTROL, CLOCKS | before)?;
            self.read_register(core + CORE_CONTROL)?; // espera que hi arribi
            self.write_register(core + CORE_RESET, 1)?;
            self.wait_reset(core, 1)?;
        }
        self.write_register(core + CORE_CONTROL, CLOCKS | during)?;
        self.read_register(core + CORE_CONTROL)?;
        Ok(())
    }

    /// Atura un core i el torna a engegar.
    fn reset_core(&mut self, core: u32, before: u32, during: u32) -> Result<(), Cause> {
        self.stop_core(core, before, during)?;
        self.write_register(core + CORE_RESET, 0)?;
        self.wait_reset(core, 0)?;
        self.write_register(core + CORE_CONTROL, CORE_CLOCK | during)?;
        self.read_register(core + CORE_CONTROL)?;
        Ok(())
    }

    fn wait_reset(&mut self, core: u32, value: u32) -> Result<(), Cause> {
        for _ in 0..50 {
            timer::delay_us(40);
            if self.read_register(core + CORE_RESET)? & 1 == value {
                return Ok(());
            }
            self.write_register(core + CORE_RESET, value)?;
        }
        Err(Cause::NotReady)
    }

    fn read_register(&mut self, address: u32) -> Result<u32, Cause> {
        let mut bytes = [0; 4];
        self.read_memory(address, &mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn write_register(&mut self, address: u32, value: u32) -> Result<(), Cause> {
        self.write_memory(address, &value.to_le_bytes())
    }

    /// Llegeix del bus intern. L'adreça i la mida han de ser múltiples de 4.
    fn read_memory(&mut self, address: u32, buffer: &mut [u8]) -> Result<(), Cause> {
        let mut done = 0;
        while done < buffer.len() {
            let start = address + done as u32;
            let size = (buffer.len() - done).min((WINDOW_SIZE - start % WINDOW_SIZE) as usize);
            let part = &mut buffer[done..done + size];
            self.retry(|chip| {
                let address = chip.move_window(start)?;
                chip.device.read(BUS, address, BUS_BLOCK, part)
            })?;
            done += size;
        }
        Ok(())
    }

    /// Escriu al bus intern. L'adreça i la mida han de ser múltiples de 4.
    fn write_memory(&mut self, address: u32, data: &[u8]) -> Result<(), Cause> {
        let mut done = 0;
        while done < data.len() {
            let start = address + done as u32;
            let size = (data.len() - done).min((WINDOW_SIZE - start % WINDOW_SIZE) as usize);
            let part = &data[done..done + size];
            self.retry(|chip| {
                let address = chip.move_window(start)?;
                chip.device.write(BUS, address, BUS_BLOCK, part)
            })?;
            done += size;
        }
        Ok(())
    }

    fn retry(
        &mut self,
        mut access: impl FnMut(&mut Self) -> Result<(), Cause>,
    ) -> Result<(), Cause> {
        for _ in 1..ATTEMPTS {
            if access(self).is_ok() {
                return Ok(());
            }
            self.window = None; // no se sap si s'ha arribat a moure
        }
        access(self)
    }

    /// Fa visible una adreça del bus intern. Retorna on queda dins la funció `BUS`.
    fn move_window(&mut self, address: u32) -> Result<Address, Cause> {
        let window = address & !(WINDOW_SIZE - 1);
        if self.window != Some(window) {
            self.window = None;
            for (register, shift) in (WINDOW_ADDRESS..).zip([8, 16, 24]) {
                self.device
                    .write_byte(BUS, register, (window >> shift) as u8)?;
            }
            self.window = Some(window);
        }
        let offset = (address % WINDOW_SIZE) | WINDOW_32_BITS;
        Ok(Address::Increasing(offset))
    }
}

/// Deixa la configuració com la vol el firmware: sense comentaris, amb cada línia acabada
/// en zero, un altre zero al final, i farcida fins a un múltiple de 4.
fn condense(settings: &[u8]) -> alloc::vec::Vec<u8> {
    let mut result = vec![];
    for line in settings.split(|&byte| byte == b'\n') {
        let line = line.trim_ascii();
        if !line.is_empty() && !line.starts_with(b"#") {
            result.extend(line);
            result.push(0);
        }
    }
    result.push(0);
    result.resize(result.len().next_multiple_of(4), 0);
    result
}
