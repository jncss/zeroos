//! Wi-Fi chip of the board (Broadcom 43430 family): identification, firmware loading and
//! startup.
//!
//! The chip has its own processor and memory, which are reached through an internal bus.
//! Each part of the chip (a "core") has some registers there, and others to reset it.
//! This follows the drivers from Linux (`brcmfmac`) and Circle (`ether4330.c`).

use crate::{
    gpio::{self, Function, Pull},
    sched,
    sdio::{Address, Device},
    timer,
    wifi::{Cause, Error, Step},
};
use alloc::{format, string::String, vec};
use core::fmt;

/// Pins of the chip: power and slow clock, which the GPU firmware sets up.
const POWER_PIN: u32 = 41;
/// Power of the Bluetooth half, which is not used.
const BLUETOOTH_POWER_PIN: u32 = 42;
const SLOW_CLOCK_PIN: u32 = 43;

/// SDIO functions: access to the internal bus and packet queue.
const BUS: u32 = 1;
const PACKETS: u32 = 2;
const BUS_BLOCK: usize = 64;
const PACKETS_BLOCK: usize = 512;

// Registers of function 1.
/// Words that there must be in the packet queue before the chip tells that it has any.
const PACKET_LEVEL: u32 = 0x1_0008;
const PACKET_LEVEL_USUAL: u8 = 8;
/// Three bytes: high part of the internal bus address seen through the window.
const WINDOW_ADDRESS: u32 = 0x1_000A;
const PACKET_CONTROL: u32 = 0x1_000D;
const CLOCK_CONTROL: u32 = 0x1_000E;
const PULL_UPS: u32 = 0x1_000F;
/// Two bytes: what is left to read of the current packet.
const PACKET_REST: u32 = 0x1_001B;

const SLEEP_CONTROL: u32 = 0x1_001F;
const SLEEP_FORBIDDEN: u8 = 1 << 0;

const PACKET_DISCARD: u8 = 1 << 0;

const CLOCK_FORCE_BASIC: u8 = 1 << 0;
const CLOCK_FORCE_FAST: u8 = 1 << 1;
const CLOCK_REQUEST_BASIC: u8 = 1 << 3;
const CLOCK_REQUEST_FAST: u8 = 1 << 4;
const CLOCK_MANUAL: u8 = 1 << 5;
const CLOCK_BASIC_READY: u8 = 1 << 6;
const CLOCK_FAST_READY: u8 = 1 << 7;

/// The window is 32 KiB. Bit 15 requests 32-bit accesses.
const WINDOW_SIZE: u32 = 0x8000;
const WINDOW_32_BITS: u32 = 0x8000;

// Fixed addresses of the internal bus: identification, and where the core list starts.
const CHIP_ID: u32 = 0x1800_0000;
const CORE_LIST_POINTER: u32 = 0x1800_00FC;

// Registers of the common core.
const COMMON_PULL_UPS: u32 = 0x58;
const COMMON_PULL_DOWNS: u32 = 0x5C;

// Registers of the memory core.
const RAM_INFO: u32 = 0x00;
const RAM_BANK: u32 = 0x10;
const RAM_BANK_INFO: u32 = 0x40;
const RAM_BANK_REMAP: u32 = 0x44;

// Registers of the SDIO core.
const EVENTS: u32 = 0x20;
const EVENTS_MASK: u32 = 0x24;
const TO_CHIP: u32 = 0x40;
const TO_CHIP_DATA: u32 = 0x48;
const FROM_CHIP_DATA: u32 = 0x4C;

const EVENT_FLOW_CHANGE: u32 = 1 << 5;
const EVENT_PACKET: u32 = 1 << 6;
const EVENT_MESSAGE: u32 = 1 << 7;
const EVENTS_FOR_HOST: u32 = EVENT_FLOW_CHANGE | EVENT_PACKET | EVENT_MESSAGE;
const MESSAGE_ACKNOWLEDGE: u32 = 1 << 1;
const MESSAGE_HALTED: u32 = 1 << 4;
const PROTOCOL_VERSION: u32 = 4 << 16;

// Registers to reset a core.
const CORE_CONTROL: u32 = 0x408;
const CORE_RESET: u32 = 0x800;
const CORE_CLOCK: u32 = 1 << 0;
const CORE_FORCE_CLOCK: u32 = 1 << 1;
const RADIO_CLOCK: u32 = 1 << 2;
const RADIO_RESET: u32 = 1 << 3;

const TIMEOUT_MS: u64 = 500;
/// The firmware starts the fast clock once it has booted.
const START_TIMEOUT_MS: u64 = 5000;
const ATTEMPTS: usize = 3;

pub struct Chip {
    device: Device,
    /// Part of the internal bus currently seen through the window.
    window: Option<u32>,
    cores: Cores,
    /// There may be packets in the queue.
    has_packets: bool,
    /// Last message from the firmware.
    message: u32,
    pub id: u16,
    pub revision: u8,
    /// Manufacturer and model, according to SDIO.
    pub vendor: u16,
    pub model: u16,
}

/// Addresses of the needed cores: registers, or registers to reset them.
#[derive(Default)]
struct Cores {
    common: u32,
    sdio: u32,
    sdio_revision: u8,
    ram: u32,
    ram_revision: u8,
    ram_reset: u32,
    processor_reset: u32,
    radio_reset: u32,
}

/// State of the pins of the chip, to find out what is wrong if it does not answer.
pub struct Pins;

impl fmt::Display for Pins {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for pin in [POWER_PIN, SLOW_CLOCK_PIN] {
            let function = gpio::function(pin);
            write!(
                f,
                "GPIO{pin}: function {function}, level {}; ",
                gpio::level(pin) as u8
            )?;
        }
        write!(f, "SDIO:")?;
        (34..=39).try_for_each(|pin| write!(f, " {}", gpio::level(pin) as u8))
    }
}

/// Turns the chip off for `off_ms` and on again. Must be called from a task.
fn power_cycle(off_ms: u64) {
    // Its regulators stay on as long as one of its two halves is.
    for pin in [POWER_PIN, BLUETOOTH_POWER_PIN] {
        gpio::set_level(pin, false);
        gpio::set_function(pin, Function::Output);
    }
    sched::sleep_ms(off_ms);
    gpio::set_level(POWER_PIN, true);
    sched::sleep_ms(150);
}

impl Chip {
    /// Starts the chip, after having it turned off for `off_ms`, and identifies it. `base_hz`
    /// is the result of `mailbox::wifi_clock`. Must be called from a task.
    pub fn identify(base_hz: u32, off_ms: u64) -> Result<Self, Error> {
        for pin in 34..=39 {
            let pull = if pin == 34 { Pull::None } else { Pull::Up }; // 34: clock
            gpio::set_pull(pin, pull);
            gpio::set_function(pin, Function::Alt3);
        }
        // It does not lose power when the board restarts, nor all of it when the board is
        // unplugged for a moment: without this, it would not start from scratch.
        power_cycle(off_ms);
        Self::try_identify(base_hz)
    }

    fn try_identify(base_hz: u32) -> Result<Self, Error> {
        let mut device = Device::connect(base_hz).step("connection")?;
        let (vendor, model) = device.description().step("description")?;
        let mut chip = Self {
            device,
            window: None,
            cores: Cores::default(),
            has_packets: true,
            message: 0,
            id: 0,
            revision: 0,
            vendor,
            model,
        };
        chip.device
            .enable(BUS, BUS_BLOCK as u16, TIMEOUT_MS)
            .step("access to the chip")?;
        chip.start_basic_clock().step("clock")?;
        let word = chip.read_register(CHIP_ID).step("identification")?;
        chip.id = word as u16;
        chip.revision = (word >> 16 & 0xF) as u8;
        Ok(chip)
    }

    /// Until the basic clock is running, its memory cannot be read.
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

    /// Copies the firmware to the memory of the chip and starts it. `settings` is the
    /// file with the configuration of the board.
    pub fn start(&mut self, firmware: &[u8], settings: &[u8]) -> Result<(), Error> {
        // If the queue were already open, it would seem ready before the firmware attends to
        // it, and the first command would be lost.
        self.device.disable(PACKETS).step("packet queue")?;
        self.find_cores().step("parts of the chip")?;
        self.forbid_sleep().step("sleep")?;
        let ram_size = self.prepare_memory().step("memory of the chip")?;
        self.load(firmware, settings, ram_size)
            .step("firmware copy")?;
        self.write_register(self.cores.sdio + EVENTS, u32::MAX)
            .and_then(|()| self.reset_core(self.cores.processor_reset, 0, 0))
            .step("firmware start")?;
        self.connect_firmware().step("firmware boot")
    }

    /// Reads the core list. Each one has a description followed by its addresses.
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
            // Type of each word. In addresses, bit 3 means that another one follows with
            // the high part.
            match word & 0xF {
                0xF => break,
                0x1 => {
                    if let Some(second) = words.next_if(|second| second & 0xF == 1) {
                        core = word >> 8 & 0xFFF;
                        revision = (second >> 24) as u8;
                        // Cores that can initiate accesses are reset through side 3.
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
                        // The size is in another word.
                        if words.next().is_some_and(|size| size & 1 << 3 != 0) {
                            words.next();
                        }
                    }
                    if size > 1 {
                        continue; // registers take 4 or 8 KiB: this is memory
                    }
                    let kind = word >> 6 & 0b11;
                    let is_reset = match kind {
                        0 => false,
                        kind if kind == reset_kind => true,
                        _ => continue,
                    };
                    let slot = match (core, is_reset) {
                        (COMMON, false) => &mut found.common,
                        (SDIO, false) => {
                            found.sdio_revision = revision;
                            &mut found.sdio
                        }
                        (RAM, false) => {
                            found.ram_revision = revision;
                            &mut found.ram
                        }
                        (RAM, true) => &mut found.ram_reset,
                        (PROCESSOR, true) => &mut found.processor_reset,
                        (RADIO, true) => &mut found.radio_reset,
                        _ => continue,
                    };
                    // If there is more than one, the first is the right one.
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
        // Revisions 0-7 and 12 of the memory are measured in a different way.
        if needed.contains(&0) || matches!(found.ram_revision, 0..=7 | 12) {
            return Err(Cause::Unsupported);
        }
        self.cores = found;
        Ok(())
    }

    /// Stops the processor and gets the memory ready. Returns its size.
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
        // This family has bank 3 remapped.
        self.write_register(ram + RAM_BANK, 3)?;
        self.write_register(ram + RAM_BANK_REMAP, 0)?;

        self.write_register(self.cores.common + COMMON_PULL_UPS, 0)?;
        self.write_register(self.cores.common + COMMON_PULL_DOWNS, 0)?;
        Ok(size)
    }

    /// The firmware goes at the beginning of the memory and the settings, at the end.
    fn load(&mut self, firmware: &[u8], settings: &[u8], ram_size: u32) -> Result<(), Cause> {
        self.set_clock(CLOCK_REQUEST_BASIC)?;
        self.device
            .wait_for(BUS, CLOCK_CONTROL, CLOCK_BASIC_READY, TIMEOUT_MS)?;

        let mut firmware = firmware.to_vec();
        firmware.resize(firmware.len().next_multiple_of(4), 0);

        let mut settings = condense(settings);
        // The last word tells the size, and repeats it inverted.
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

    /// Waits for the firmware to boot, and opens the packet queue.
    fn connect_firmware(&mut self) -> Result<(), Cause> {
        self.set_clock(0)?;
        sched::sleep_ms(1);
        self.set_clock(CLOCK_REQUEST_FAST)?;
        self.device
            .wait_for(BUS, CLOCK_CONTROL, CLOCK_FAST_READY, START_TIMEOUT_MS)?;
        // If the clock were allowed to stop, the chip would sleep and have to be woken up.
        self.set_clock(CLOCK_REQUEST_FAST | CLOCK_FORCE_FAST)?;
        sched::sleep_ms(10);

        let sdio = self.cores.sdio;
        self.write_register(sdio + TO_CHIP_DATA, PROTOCOL_VERSION)?;
        self.write_register(sdio + EVENTS_MASK, EVENTS_FOR_HOST)?;
        self.device
            .enable(PACKETS, PACKETS_BLOCK as u16, START_TIMEOUT_MS)?;
        self.device
            .write_byte(BUS, PACKET_LEVEL, PACKET_LEVEL_USUAL)?;
        self.device.enable_interrupts(&[BUS, PACKETS])
    }

    /// Asks the chip not to sleep, because it would stop telling when packets arrive.
    fn forbid_sleep(&mut self) -> Result<(), Cause> {
        const FIRST_REVISION: u8 = 12; // the previous ones do not sleep
        if self.cores.sdio_revision < FIRST_REVISION {
            return Ok(());
        }
        self.device.write_byte(BUS, SLEEP_CONTROL, SLEEP_FORBIDDEN)
    }

    /// Handles the notifications from the firmware. Fails if it says it halted on an error.
    fn check_firmware(&mut self) -> Result<(), Cause> {
        let sdio = self.cores.sdio;
        // The rest are for the firmware: among them, the one that tells it that a packet has
        // been sent to it. If they were cleared before it saw them, it would not notice.
        let events = self.read_register(sdio + EVENTS)? & EVENTS_FOR_HOST;
        if events == 0 {
            return Ok(());
        }
        // It clears them. Those of the packets, before reading the queue until it is empty:
        // this way, none can be missed.
        self.write_register(sdio + EVENTS, events)?;
        self.has_packets |= events & EVENT_PACKET != 0;
        if events & EVENT_MESSAGE != 0 {
            let message = self.read_register(sdio + FROM_CHIP_DATA)?;
            self.write_register(sdio + TO_CHIP, MESSAGE_ACKNOWLEDGE)?;
            self.message = message;
            if message & MESSAGE_HALTED != 0 {
                return Err(Cause::Halted);
            }
        }
        Ok(())
    }

    /// Tells whether to read the packet queue. It must not be read all the time while it is
    /// empty, because the firmware may be writing to it.
    pub fn has_packets(&mut self) -> Result<bool, Cause> {
        if !self.has_packets {
            self.check_firmware()?;
        }
        Ok(self.has_packets)
    }

    /// The packet queue has turned out to be empty.
    pub fn set_empty(&mut self) {
        self.has_packets = false;
    }

    /// Registers that tell how the firmware is, to find out what is wrong if it does not
    /// answer.
    pub fn state(&mut self) -> Result<String, Cause> {
        const FUNCTION_REGISTERS: core::ops::RangeInclusive<u32> = 2..=5;
        let events = self.read_register(self.cores.sdio + EVENTS)?;
        let clock = self.device.read_byte(BUS, CLOCK_CONTROL)?;
        let rest =
            [PACKET_REST, PACKET_REST + 1].map(|address| self.device.read_byte(BUS, address));
        let [low, high] = rest;
        let rest = u16::from_le_bytes([low?, high?]);
        let mut text = format!(
            "events {events:#x}, message {:#x}, clock {clock:#x}, rest {rest}, functions",
            self.message
        );
        for address in FUNCTION_REGISTERS {
            text += &format!(" {:x}", self.device.read_byte(0, address)?);
        }
        Ok(text)
    }

    /// Reads from the packet queue. The size must be a multiple of 4.
    pub fn read_packet(&mut self, buffer: &mut [u8]) -> Result<(), Cause> {
        self.device
            .read(PACKETS, Address::Fixed(0), PACKETS_BLOCK, buffer)
    }

    /// Writes to the packet queue. The size must be a multiple of 4.
    pub fn write_packet(&mut self, data: &[u8]) -> Result<(), Cause> {
        self.device
            .write(PACKETS, Address::Fixed(0), PACKETS_BLOCK, data)
    }

    /// Discards what is left of the packet being read.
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

    /// Stops a core. `before` and `during` are bits specific to the core, for before
    /// stopping it and for while it is stopped.
    fn stop_core(&mut self, core: u32, before: u32, during: u32) -> Result<(), Cause> {
        const CLOCKS: u32 = CORE_CLOCK | CORE_FORCE_CLOCK;
        if self.read_register(core + CORE_RESET)? & 1 == 0 {
            self.write_register(core + CORE_CONTROL, CLOCKS | before)?;
            self.read_register(core + CORE_CONTROL)?; // wait for it to arrive
            self.write_register(core + CORE_RESET, 1)?;
            self.wait_reset(core, 1)?;
        }
        self.write_register(core + CORE_CONTROL, CLOCKS | during)?;
        self.read_register(core + CORE_CONTROL)?;
        Ok(())
    }

    /// Stops a core and starts it again.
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

    /// Reads from the internal bus. The address and the size must be multiples of 4.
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

    /// Writes to the internal bus. The address and the size must be multiples of 4.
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
            self.window = None; // unknown whether it has actually moved
        }
        access(self)
    }

    /// Makes an internal bus address visible. Returns where it is within the `BUS`
    /// function.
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

/// Turns the settings into what the firmware expects: no comments, each line ending in
/// zero, another zero at the end, and padded to a multiple of 4.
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
