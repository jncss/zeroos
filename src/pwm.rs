//! Pins whose level goes up and down by itself (PWM), for the programs. The chip has two channels,
//! and each one can come out through two pins of the 40-pin connector.

use crate::{
    abi::{self, Error},
    gpio::Function,
    lock::Mutex,
    mmio,
    pins::Pin,
    timer,
};

const CONTROL: usize = mmio::PWM;
/// Ticks of each period, and how many of them are high. There is another pair for each channel.
const RANGE: usize = mmio::PWM + 0x10;
const DATA: usize = mmio::PWM + 0x14;
const CHANNEL_SIZE: usize = 0x10;

/// Each channel has 8 bits. With `ONE_PULSE`, the whole time that it is high goes together.
const CONTROL_ENABLE: u32 = 1 << 0;
const CONTROL_ONE_PULSE: u32 = 1 << 7;
const CONTROL_MASK: u32 = 0xFF;

const CLOCK_CONTROL: usize = mmio::CLOCKS + 0xA0;
const CLOCK_DIVIDER: usize = mmio::CLOCKS + 0xA4;
/// Without it, the chip takes no notice.
const CLOCK_PASSWORD: u32 = 0x5A << 24;
const CLOCK_OSCILLATOR: u32 = 1;
const CLOCK_ENABLE: u32 = 1 << 4;
const CLOCK_BUSY: u32 = 1 << 7;
const CLOCK_TIMEOUT_MS: u64 = 10;

/// That of the crystal, which never changes, in Hz.
const OSCILLATOR_HZ: u32 = 19_200_000;
const DIVIDER: u32 = 2;
const TICKS_HZ: u32 = OSCILLATOR_HZ / DIVIDER;

static CHANNELS: Mutex<Channels> = Mutex::new(Channels {
    pins: [None, None],
    has_clock: false,
});

struct Channels {
    /// The one that each channel uses.
    pins: [Option<Pin>; 2],
    has_clock: bool,
}

/// Channel in use by a program, until it is dropped.
pub struct Channel {
    number: usize,
    /// Ticks of each period.
    range: u32,
}

impl Drop for Channel {
    fn drop(&mut self) {
        CHANNELS.with(|channels| {
            set_control(self.number, 0);
            channels.pins[self.number] = None;
        });
    }
}

impl Channel {
    /// The arguments are those of `abi::OPEN_PWM`.
    pub fn open(pin: usize, frequency: usize) -> Result<Self, Error> {
        let (number, function) = match pin {
            12 => (0, Function::Alt0),
            13 => (1, Function::Alt0),
            18 => (0, Function::Alt5),
            19 => (1, Function::Alt5),
            _ => return Err(Error::Forbidden),
        };
        if !(1..=abi::MAX_PWM_FREQUENCY).contains(&frequency) {
            return Err(Error::Invalid);
        }
        let range = TICKS_HZ / frequency as u32;
        CHANNELS.with(|channels| {
            if channels.pins[number].is_some() {
                return Err(Error::InUse);
            }
            if !channels.has_clock {
                start_clock()?;
                channels.has_clock = true;
            }
            set_control(number, 0);
            mmio::write(RANGE + number * CHANNEL_SIZE, range);
            mmio::write(DATA + number * CHANNEL_SIZE, 0);
            // They go to another clock, and take a while.
            timer::delay_us(10);
            // The pin comes last: not even for a moment must it have another level.
            set_control(number, CONTROL_ENABLE | CONTROL_ONE_PULSE);
            match Pin::open_function(pin, function) {
                Ok(pin) => channels.pins[number] = Some(pin),
                Err(error) => {
                    set_control(number, 0);
                    return Err(error);
                }
            }
            Ok(Self { number, range })
        })
    }

    /// Makes it high for `part` of every `whole`, from the next period on.
    pub fn set(&self, part: usize, whole: usize) -> Result<(), Error> {
        if part > whole || whole == 0 {
            return Err(Error::Invalid);
        }
        let ticks = u128::from(self.range) * part as u128 / whole as u128;
        mmio::write(DATA + self.number * CHANNEL_SIZE, ticks as u32);
        Ok(())
    }
}

/// Only with `CHANNELS`, as both share the register.
fn set_control(number: usize, value: u32) {
    let shift = number * 8;
    let others = mmio::read(CONTROL) & !(CONTROL_MASK << shift);
    mmio::write(CONTROL, others | value << shift);
}

fn start_clock() -> Result<(), Error> {
    let is_busy = || mmio::read(CLOCK_CONTROL) & CLOCK_BUSY != 0;
    // It can only be changed while it is stopped.
    mmio::write(CLOCK_CONTROL, CLOCK_PASSWORD | CLOCK_OSCILLATOR);
    if !timer::wait_until(CLOCK_TIMEOUT_MS, || !is_busy()) {
        return Err(Error::Timeout);
    }
    mmio::write(CLOCK_DIVIDER, CLOCK_PASSWORD | DIVIDER << 12);
    let running = CLOCK_PASSWORD | CLOCK_ENABLE | CLOCK_OSCILLATOR;
    mmio::write(CLOCK_CONTROL, running);
    match timer::wait_until(CLOCK_TIMEOUT_MS, is_busy) {
        true => Ok(()),
        false => Err(Error::Timeout),
    }
}
