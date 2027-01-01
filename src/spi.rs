//! SPI bus of the 40-pin connector, for the programs: GPIO 9 (MISO), GPIO 10 (MOSI) and GPIO 11
//! (SCLK), and GPIO 8 or GPIO 7 (CE0 and CE1) to choose the device.
//!
//! As in `i2c`, each device is used by a single program, they all share the bus, and the pins are
//! only taken while they are needed.

use crate::{
    abi::{self, Error},
    gpio::Function,
    lock::Mutex,
    mmio,
    pins::Pin,
    sched, timer,
};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

const WIRES: [usize; 3] = [9, 10, 11];
/// The pin that chooses each device.
const SELECTORS: [usize; 2] = [8, 7];

const CONTROL: usize = mmio::SPI;
const DATA: usize = mmio::SPI + 0x04;
const DIVIDER: usize = mmio::SPI + 0x08;

// The two low bits are the device, and the two after them, the mode.
const CONTROL_MODE_SHIFT: usize = 2;
const CONTROL_CLEAR: u32 = 0b11 << 4;
/// The device is chosen while it is set.
const CONTROL_ACTIVE: u32 = 1 << 7;
const STATUS_DONE: u32 = 1 << 16;
const STATUS_HAS_DATA: u32 = 1 << 17;
const STATUS_HAS_ROOM: u32 = 1 << 18;

/// Bytes that the controller keeps in each direction.
const QUEUE: usize = 64;

/// The controller never has to wait for the device: if it takes this long, it does not work.
const TIMEOUT_MS: u64 = 200;
/// Times that the state is looked at, without any change, before letting other tasks run. It is
/// more than what a byte takes at high speeds: otherwise, each one could cost a whole turn.
const PATIENCE: u32 = 100;

static BUS: Mutex<Bus> = Mutex::new(Bus {
    wires: None,
    selectors: [None, None],
});

/// Highest frequency, in Hz, of the clock that the one of the bus comes from.
static CLOCK: AtomicU32 = AtomicU32::new(0);

struct Bus {
    wires: Option<[Pin; 3]>,
    /// Those of the devices in use.
    selectors: [Option<Pin>; 2],
}

/// `clock` is the main one of the GPU: see `mailbox::sd_clock`.
pub fn init(clock: Option<u32>) {
    CLOCK.store(clock.unwrap_or(0), Relaxed);
}

/// Device in use by a program, until it is dropped.
pub struct Device {
    number: usize,
    /// Device and mode, as they go in `CONTROL`.
    setup: u32,
    divider: u32,
}

impl Drop for Device {
    fn drop(&mut self) {
        BUS.with(|bus| {
            bus.selectors[self.number] = None;
            if bus.selectors.iter().all(Option::is_none) {
                bus.wires = None;
            }
        });
    }
}

impl Device {
    /// The arguments are those of `abi::OPEN_SPI`.
    pub fn open(number: usize, frequency: usize, mode: usize) -> Result<Self, Error> {
        let clock = CLOCK.load(Relaxed);
        let is_valid = number < SELECTORS.len()
            && (abi::MIN_SPI_FREQUENCY..=abi::MAX_SPI_FREQUENCY).contains(&frequency)
            && mode <= 3
            && clock != 0;
        if !is_valid {
            return Err(Error::Invalid);
        }
        let setup = (mode << CONTROL_MODE_SHIFT | number) as u32;
        // It must be even, and the bus must never go faster than asked.
        let divider = clock.div_ceil(frequency as u32);
        let divider = divider.next_multiple_of(2).min(0xFFFE);
        BUS.with(|bus| {
            if bus.selectors[number].is_some() {
                return Err(Error::InUse);
            }
            let open = |number| Pin::open_function(number, Function::Alt0);
            if bus.wires.is_none() {
                // Before the pins are connected to it, with no device chosen.
                mmio::write(CONTROL, CONTROL_CLEAR | setup);
            }
            // First this one: if the others cannot be taken, it is free again by itself.
            let selector = open(SELECTORS[number])?;
            if bus.wires.is_none() {
                let [miso, mosi, clock] = WIRES;
                bus.wires = Some([open(miso)?, open(mosi)?, open(clock)?]);
            }
            bus.selectors[number] = Some(selector);
            Ok(Self {
                number,
                setup,
                divider,
            })
        })
    }

    /// Sends `data` and replaces it with what the device sends at the same time.
    pub fn transfer(&self, data: &mut [u8]) -> Result<(), Error> {
        BUS.with(|_| {
            mmio::write(DIVIDER, self.divider);
            // The level of the clock has to be right before the device is chosen.
            mmio::write(CONTROL, CONTROL_CLEAR | self.setup);
            mmio::write(CONTROL, CONTROL_ACTIVE | self.setup);
            let result = exchange(data);
            mmio::write(CONTROL, CONTROL_CLEAR | self.setup);
            result
        })
    }
}

fn exchange(data: &mut [u8]) -> Result<(), Error> {
    let (mut sent, mut received) = (0, 0);
    let mut deadline = timer::uptime_ms() + TIMEOUT_MS;
    let mut idle = 0;
    loop {
        let now = timer::uptime_ms(); // before the state, as the task may stop in between
        let status = mmio::read(CONTROL);
        let has_data = status & STATUS_HAS_DATA != 0 && received < sent;
        // What is on its way must fit in the queue when it comes back.
        let has_room =
            status & STATUS_HAS_ROOM != 0 && sent < data.len() && sent - received < QUEUE;
        if has_data {
            data[received] = mmio::read(DATA) as u8;
            received += 1;
        }
        if has_room {
            mmio::write(DATA, data[sent].into());
            sent += 1;
        }
        if received == data.len() && status & STATUS_DONE != 0 {
            return Ok(());
        }
        if has_data || has_room {
            deadline = now + TIMEOUT_MS;
            idle = 0;
        } else if now >= deadline {
            return Err(Error::Timeout);
        } else if idle < PATIENCE {
            idle += 1;
        } else {
            // The clock of the bus stops while there is nothing to send.
            sched::yield_now();
        }
    }
}
