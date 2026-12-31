//! I2C bus of the 40-pin connector, for the programs: GPIO 2 (SDA) and GPIO 3 (SCL).
//!
//! Each device is used by a single program, but they all share the bus, one transfer after
//! another. The pins are only taken while some device is open.

use crate::{
    abi::{self, Error},
    gpio::Function,
    irq,
    lock::Mutex,
    mmio,
    pins::Pin,
    sched, timer,
};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

const SDA: usize = 2;
const SCL: usize = 3;

const CONTROL: usize = mmio::I2C;
const STATUS: usize = mmio::I2C + 0x04;
const SIZE: usize = mmio::I2C + 0x08;
const ADDRESS: usize = mmio::I2C + 0x0C;
const DATA: usize = mmio::I2C + 0x10;
const DIVIDER: usize = mmio::I2C + 0x14;
const DELAY: usize = mmio::I2C + 0x18;
const STRETCH_TIMEOUT: usize = mmio::I2C + 0x1C;

const CONTROL_ENABLE: u32 = 1 << 15;
const CONTROL_START: u32 = 1 << 7;
const CONTROL_CLEAR: u32 = 1 << 4;
const CONTROL_READ: u32 = 1;

const STATUS_TIMEOUT: u32 = 1 << 9;
/// The device has not acknowledged its address or a byte.
const STATUS_REFUSED: u32 = 1 << 8;
const STATUS_IS_FULL: u32 = 1 << 7;
const STATUS_HAS_DATA: u32 = 1 << 5;
const STATUS_HAS_ROOM: u32 = 1 << 4;
const STATUS_DONE: u32 = 1 << 1;
const STATUS_ACTIVE: u32 = 1;

/// Bytes that the controller keeps, whether they are to be sent or have been received.
const QUEUE: usize = 16;

/// What is sent before reading must not fill the queue: see `receive`.
const _: () = assert!(abi::MAX_REQUEST < QUEUE);

/// Longest time without any progress. Some devices hold the clock while they work.
const TIMEOUT_MS: u64 = 200;

/// How long the controller has to finish after an error. It needs much less, but the one of QEMU
/// never does.
const REFUSED_MS: u64 = 10;

static BUS: Mutex<Bus> = Mutex::new(Bus {
    addresses: Vec::new(),
    pins: None,
    is_stuck: false,
});

/// Highest frequency, in Hz, of the clock that the one of the bus comes from.
static CLOCK: AtomicU32 = AtomicU32::new(0);

struct Bus {
    /// Devices in use.
    addresses: Vec<u32>,
    pins: Option<[Pin; 2]>,
    /// The last transfer was given up halfway.
    is_stuck: bool,
}

/// `clock` is the main one of the GPU: see `mailbox::sd_clock`.
pub fn init(clock: Option<u32>) {
    CLOCK.store(clock.unwrap_or(0), Relaxed);
}

/// Device in use by a program, until it is dropped.
pub struct Device {
    address: u32,
    frequency: u32,
}

impl Drop for Device {
    fn drop(&mut self) {
        BUS.with(|bus| {
            bus.addresses.retain(|&address| address != self.address);
            if bus.addresses.is_empty() {
                bus.pins = None;
            }
        });
    }
}

impl Device {
    /// The arguments are those of `abi::OPEN_I2C`.
    pub fn open(address: usize, speed: usize) -> Result<Self, Error> {
        let frequency = match speed {
            abi::I2C_STANDARD => 100_000,
            abi::I2C_FAST => 400_000,
            _ => return Err(Error::Invalid),
        };
        if !(0x08..=0x77).contains(&address) || CLOCK.load(Relaxed) == 0 {
            return Err(Error::Invalid);
        }
        let address = address as u32;
        BUS.with(|bus| {
            if bus.addresses.contains(&address) {
                return Err(Error::InUse);
            }
            if bus.pins.is_none() {
                let open = |number| Pin::open_function(number, Function::Alt0);
                bus.pins = Some([open(SDA)?, open(SCL)?]);
            }
            bus.addresses.push(address);
            Ok(Self { address, frequency })
        })
    }

    /// Sends `data` and then receives `size` bytes, in a single operation.
    pub fn transfer(&self, data: &[u8], size: usize) -> Result<Vec<u8>, Error> {
        let is_both = !data.is_empty() && size > 0;
        if (data.is_empty() && size == 0) || (is_both && data.len() > abi::MAX_REQUEST) {
            return Err(Error::Invalid);
        }
        BUS.with(|bus| {
            // It must be even, and the bus must never go faster than asked.
            let divider = CLOCK.load(Relaxed).div_ceil(self.frequency);
            let divider = divider.next_multiple_of(2).min(0xFFFE);
            mmio::write(DIVIDER, divider);
            // When the data changes and when it is read, after each change of the clock.
            mmio::write(DELAY, (divider / 16).max(1) << 16 | (divider / 4).max(1));
            mmio::write(STRETCH_TIMEOUT, 0); // there is `TIMEOUT_MS` instead
            mmio::write(CONTROL, CONTROL_ENABLE | CONTROL_CLEAR);
            if bus.is_stuck {
                finish()?;
            }
            mmio::write(STATUS, STATUS_TIMEOUT | STATUS_REFUSED | STATUS_DONE);
            mmio::write(ADDRESS, self.address);

            let result = if is_both {
                begin_both(data, size);
                receive(size, false)
            } else if size > 0 {
                begin(size, CONTROL_READ);
                receive(size, true)
            } else {
                begin(data.len(), 0);
                send(data).map(|()| Vec::new())
            };
            bus.is_stuck = result == Err(Error::Timeout);
            // If it has not ended well, this leaves the wires free.
            mmio::write(CONTROL, CONTROL_CLEAR);
            result
        })
    }
}

/// Waits until nothing is left of a transfer that was given up, normally because the device was
/// holding the clock: with two at once, the data of one would end up in the other.
fn finish() -> Result<(), Error> {
    let limit = timer::uptime_ms() + TIMEOUT_MS;
    loop {
        let now = timer::uptime_ms();
        let status = mmio::read(STATUS);
        if status & STATUS_ACTIVE == 0 {
            return Ok(());
        }
        if now >= limit {
            return Err(Error::Timeout);
        }
        if status & STATUS_HAS_DATA != 0 {
            mmio::read(DATA);
        }
        sched::yield_now();
    }
}

fn begin(size: usize, direction: u32) {
    mmio::write(SIZE, size as u32);
    mmio::write(CONTROL, CONTROL_ENABLE | CONTROL_START | direction);
}

/// Begins to send `data`, and leaves the reading asked for. The controller only joins both, without
/// leaving the bus in between, if the second one is asked for while the first one is still going on:
/// that is why it cannot be interrupted.
fn begin_both(data: &[u8], size: usize) {
    const START_MS: u64 = 1;
    irq::without(|| {
        begin(data.len(), 0);
        let limit = timer::now() + timer::from_ms(START_MS);
        let has_begun = STATUS_ACTIVE | STATUS_REFUSED | STATUS_DONE;
        while mmio::read(STATUS) & has_begun == 0 && timer::now() < limit {
            core::hint::spin_loop();
        }
        for &byte in data {
            mmio::write(DATA, byte.into());
        }
        begin(size, CONTROL_READ);
    });
}

fn send(data: &[u8]) -> Result<(), Error> {
    let mut rest = data.iter();
    let mut next = rest.next();
    wait(|status| {
        if let Some(&byte) = next {
            let has_room = status & STATUS_HAS_ROOM != 0;
            if has_room {
                mmio::write(DATA, byte.into());
                next = rest.next();
            }
            return Step::from(has_room);
        }
        match status & STATUS_DONE {
            0 => Step::Nothing,
            _ => Step::End,
        }
    })
}

/// `has_sent` tells that there was nothing to send before.
fn receive(size: usize, mut has_sent: bool) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    data.try_reserve_exact(size).map_err(|_| Error::NoMemory)?;
    wait(|status| {
        // There is a single queue: what is in it may still have to be sent. That is over when
        // everything is, or when it is full, as what is sent does not fill it.
        if !has_sent {
            has_sent = status & (STATUS_DONE | STATUS_IS_FULL) != 0;
            return Step::from(has_sent);
        }
        if data.len() == size {
            return match status & STATUS_DONE {
                0 => Step::Nothing,
                _ => Step::End,
            };
        }
        let has_data = status & STATUS_HAS_DATA != 0;
        if has_data {
            data.push(mmio::read(DATA) as u8);
        }
        Step::from(has_data)
    })?;
    Ok(data)
}

enum Step {
    Nothing,
    Progress,
    End,
}

impl From<bool> for Step {
    fn from(has_progress: bool) -> Self {
        match has_progress {
            true => Self::Progress,
            false => Self::Nothing,
        }
    }
}

/// Calls `step` with the state of the controller until it ends. Meanwhile, the controller holds the
/// clock if it needs anything, so other tasks can run.
fn wait(mut step: impl FnMut(u32) -> Step) -> Result<(), Error> {
    let mut deadline = timer::uptime_ms() + TIMEOUT_MS;
    let mut is_refused = false;
    loop {
        let now = timer::uptime_ms(); // before the state, as the task may stop in between
        let status = mmio::read(STATUS);
        if status & STATUS_REFUSED != 0 {
            // The controller still has to finish: otherwise, the next transfer would take the end
            // of this one as its own. Nothing in the queue is of any use.
            if !is_refused {
                is_refused = true;
                deadline = now + REFUSED_MS;
            }
            if status & STATUS_ACTIVE != 0 && status & STATUS_HAS_DATA != 0 {
                mmio::read(DATA);
                deadline = now + REFUSED_MS;
            } else if status & STATUS_ACTIVE == 0 || now >= deadline {
                return Err(Error::NotFound);
            } else {
                sched::yield_now();
            }
            continue;
        }
        if status & STATUS_TIMEOUT != 0 {
            return Err(Error::Timeout);
        }
        match step(status) {
            Step::End => return Ok(()),
            Step::Progress => deadline = now + TIMEOUT_MS,
            Step::Nothing if now >= deadline => return Err(Error::Timeout),
            Step::Nothing => sched::yield_now(),
        }
    }
}
