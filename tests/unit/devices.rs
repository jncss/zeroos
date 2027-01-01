//! Pins, SPI and PWM, with a made-up chip that does with the registers what the real one would.

use crate::{
    abi::{self, Error},
    mmio,
    pins::Pin,
    pwm::Channel,
    spi::{self, Device},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Mutex, MutexGuard},
};

pub static CHIP: Mutex<Chip> = Mutex::new(Chip::new());

/// There is only one chip: the tests that use it go one after another.
static TURN: Mutex<()> = Mutex::new(());

pub struct Chip {
    registers: BTreeMap<usize, u32>,
    /// What the SPI device has received, and the control register with each byte.
    received: Vec<(u8, u32)>,
    to_send: VecDeque<u32>,
    /// What the SPI device answers to each byte: nothing if the controller is broken.
    answer: Option<fn(u8) -> u8>,
    /// The most bytes that have waited to be read.
    largest_queue: usize,
    /// Whether the clock of the PWM starts.
    clock_works: bool,
}

const SPI_DATA: usize = mmio::SPI + 4;
const PWM_RANGE: usize = mmio::PWM + 0x10;
const PWM_DATA: usize = mmio::PWM + 0x14;
const CLOCK: usize = mmio::CLOCKS + 0xA0;

impl Chip {
    const fn new() -> Self {
        Self {
            registers: BTreeMap::new(),
            received: Vec::new(),
            to_send: VecDeque::new(),
            answer: None,
            largest_queue: 0,
            clock_works: true,
        }
    }

    fn get(&self, address: usize) -> u32 {
        self.registers.get(&address).copied().unwrap_or(0)
    }

    pub fn read(&mut self, address: usize) -> u32 {
        match address {
            mmio::SPI => {
                let has_data = !self.to_send.is_empty();
                let works = self.answer.is_some();
                self.get(address)
                    | u32::from(works) << 16
                    | u32::from(has_data) << 17
                    | u32::from(works && self.to_send.len() < 64) << 18
            }
            SPI_DATA => self.to_send.pop_front().expect("there was nothing to read"),
            _ => self.get(address),
        }
    }

    pub fn write(&mut self, address: usize, value: u32) {
        match address {
            SPI_DATA => {
                let control = self.get(mmio::SPI);
                assert!(control & 1 << 7 != 0, "no device was chosen");
                self.received.push((value as u8, control));
                let answer = self.answer.unwrap()(value as u8);
                self.to_send.push_back(answer.into());
                self.largest_queue = self.largest_queue.max(self.to_send.len());
            }
            CLOCK => {
                assert_eq!(value >> 24, 0x5A, "without the password");
                let busy = if self.clock_works {
                    value << 3 & 0x80
                } else {
                    0
                };
                self.registers.insert(address, value & 0xFFFF | busy);
            }
            _ => {
                self.registers.insert(address, value);
            }
        }
    }

    /// Function of a pin.
    fn function(&self, pin: usize) -> u32 {
        self.get(mmio::GPIO + pin / 10 * 4) >> (pin % 10 * 3) & 0b111
    }
}

fn chip() -> MutexGuard<'static, Chip> {
    CHIP.lock().unwrap()
}

/// A chip that has just been turned on.
fn start(answer: Option<fn(u8) -> u8>) -> MutexGuard<'static, ()> {
    let turn = TURN.lock().unwrap_or_else(|error| error.into_inner());
    *chip() = Chip {
        answer,
        ..Chip::new()
    };
    spi::init(Some(400_000_000));
    turn
}

const INPUT: u32 = 0b000;
const ALT0: u32 = 0b100;
const ALT5: u32 = 0b010;

#[test]
fn spi_sends_and_receives_at_once() {
    let _turn = start(Some(|byte| !byte));
    let device = Device::open(1, 1_000_000, 3).unwrap();
    for size in [1, 64, 65, abi::MAX_TRANSFER] {
        chip().received.clear();
        let sent: Vec<u8> = (0..size).map(|number| number as u8).collect();
        let mut data = sent.clone();
        device.transfer(&mut data).unwrap();
        assert!(data.iter().zip(&sent).all(|(data, sent)| *data == !sent));
        let chip = chip();
        assert!(chip.received.iter().map(|(byte, _)| byte).eq(&sent));
        // Device 1 and mode 3, all the time.
        assert!(chip.received.iter().all(|&(_, control)| control == 0x8D));
        assert_eq!(chip.get(mmio::SPI) & 1 << 7, 0, "it is still chosen");
        assert_eq!(chip.get(mmio::SPI + 8), 400);
    }
    assert!(chip().largest_queue <= 64);
}

#[test]
fn spi_is_never_faster_than_asked() {
    let _turn = start(Some(|byte| byte));
    for frequency in [100_000, 999_999, 30_000_000, 33_000_000, 50_000_000] {
        let device = Device::open(0, frequency, 0).unwrap();
        device.transfer(&mut [0]).unwrap();
        let divider = chip().get(mmio::SPI + 8) as usize;
        assert!(divider % 2 == 0 && 400_000_000 / divider <= frequency);
        assert!(divider == 2 || 400_000_000 / (divider - 2) > frequency);
    }
    for (number, frequency, mode) in [
        (2, 1_000_000, 0),
        (0, 99_999, 0),
        (0, 50_000_001, 0),
        (0, 1_000_000, 4),
        (usize::MAX, usize::MAX, usize::MAX),
    ] {
        let result = Device::open(number, frequency, mode);
        assert_eq!(result.err(), Some(Error::Invalid));
    }
}

#[test]
fn spi_takes_only_the_pins_that_it_needs() {
    let _turn = start(Some(|byte| byte));
    let functions = || [7, 8, 9, 10, 11].map(|pin| chip().function(pin));
    let first = Device::open(0, 1_000_000, 0).unwrap();
    assert_eq!(functions(), [INPUT, ALT0, ALT0, ALT0, ALT0]);
    assert_eq!(
        Device::open(0, 1_000_000, 0).err(),
        Some(Error::InUse),
        "the same one"
    );
    // The first one still has its pins.
    assert_eq!(Pin::open(8, abi::PIN_LOW).err(), Some(Error::InUse));
    let pin = Pin::open(7, abi::PIN_INPUT).unwrap();
    assert_eq!(Device::open(1, 1_000_000, 0).err(), Some(Error::InUse));
    drop(pin);
    let second = Device::open(1, 1_000_000, 0).unwrap();
    drop(first);
    assert_eq!(functions(), [ALT0, INPUT, ALT0, ALT0, ALT0]);
    drop(second);
    assert_eq!(functions(), [INPUT; 5]);

    // If one of the shared ones is in use, nothing else stays taken.
    let pin = Pin::open(11, abi::PIN_INPUT).unwrap();
    assert_eq!(Device::open(0, 1_000_000, 0).err(), Some(Error::InUse));
    drop(pin);
    assert_eq!(functions(), [INPUT; 5]);
    drop(Device::open(0, 1_000_000, 0).unwrap());
}

#[test]
fn spi_that_does_not_work_gives_an_error() {
    let _turn = start(None);
    let device = Device::open(0, 1_000_000, 0).unwrap();
    assert_eq!(device.transfer(&mut [1, 2]), Err(Error::Timeout));
    assert_eq!(chip().get(mmio::SPI) & 1 << 7, 0);
}

/// Ticks of a period of a channel, and how many of them are high.
fn ticks(channel: usize) -> (u32, u32) {
    let chip = chip();
    let offset = channel * 0x10;
    (chip.get(PWM_RANGE + offset), chip.get(PWM_DATA + offset))
}

// They use the same clock, which is only started once: a single test.
#[test]
fn pwm_gives_the_time_that_is_asked_for() {
    let _turn = start(None);
    chip().clock_works = false;
    assert_eq!(Channel::open(18, 50).err(), Some(Error::Timeout));
    assert_eq!(chip().function(18), INPUT);
    chip().clock_works = true;

    // A servo in the middle: 1.5 ms of every 20, with a clock of 9.6 MHz.
    let servo = Channel::open(18, 50).unwrap();
    assert_eq!(chip().get(CLOCK + 4) & 0xFF_FFFF, 2 << 12);
    assert_eq!(chip().get(CLOCK) & 0x9F, 0x91);
    assert_eq!(ticks(0), (192_000, 0));
    servo.set(1500 * 50, 1_000_000).unwrap();
    assert_eq!(ticks(0), (192_000, 14_400));
    assert_eq!(chip().get(mmio::PWM), 0x81);
    assert_eq!(chip().function(18), ALT5);

    let led = Channel::open(13, 1000).unwrap();
    assert_eq!(chip().get(mmio::PWM), 0x8181);
    assert_eq!(chip().function(13), ALT0);
    for (part, high) in [(0, 0), (25, 2400), (100, 9600)] {
        led.set(part, 100).unwrap();
        assert_eq!(ticks(1), (9600, high));
    }
    led.set(usize::MAX, usize::MAX).unwrap();
    assert_eq!(ticks(1), (9600, 9600));
    for (part, whole) in [(101, 100), (0, 0)] {
        assert_eq!(led.set(part, whole), Err(Error::Invalid));
    }
    assert_eq!(ticks(0), (192_000, 14_400), "the other one has changed");

    // 12 is the other pin of the channel of 18.
    assert_eq!(Channel::open(12, 50).err(), Some(Error::InUse));
    assert_eq!(Channel::open(17, 50).err(), Some(Error::Forbidden));
    drop(servo);
    assert_eq!(chip().function(18), INPUT);
    assert_eq!(chip().get(mmio::PWM), 0x8100);
    for frequency in [0, 100_001, usize::MAX] {
        let result = Channel::open(12, frequency);
        assert_eq!(result.err(), Some(Error::Invalid));
    }
    // The channel is free, but not the pin.
    let pin = Pin::open(12, abi::PIN_INPUT).unwrap();
    assert_eq!(Channel::open(12, 50).err(), Some(Error::InUse));
    assert_eq!(chip().get(mmio::PWM), 0x8100);
    drop(pin);
    drop(Channel::open(12, 100_000).unwrap());
    assert_eq!(ticks(0), (96, 0));
}
