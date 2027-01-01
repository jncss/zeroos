//! Pins of the chip.

use crate::{lock::Lock, mmio, timer};

const GPFSEL0: usize = mmio::GPIO;
const GPSET0: usize = mmio::GPIO + 0x1C;
const GPCLR0: usize = mmio::GPIO + 0x28;
const GPLEV0: usize = mmio::GPIO + 0x34;
const GPPUD: usize = mmio::GPIO + 0x94;
const GPPUDCLK0: usize = mmio::GPIO + 0x98;

/// Green LED of the board: active low (on the Zero 2 W).
const LED: u32 = crate::abi::BOARD_LED;

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Function {
    Input = 0b000,
    Output = 0b001,
    Alt0 = 0b100,
    Alt3 = 0b111,
    Alt5 = 0b010,
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Pull {
    None = 0b00,
    Down = 0b01,
    Up = 0b10,
}

/// Several pins share the registers of `set_function` and `set_pull`.
static LOCK: Lock = Lock::new();

pub fn set_function(pin: u32, function: Function) {
    let reg = GPFSEL0 + (pin / 10) as usize * 4;
    let shift = (pin % 10) * 3;
    LOCK.with(|| {
        let value = mmio::read(reg) & !(0b111 << shift);
        mmio::write(reg, value | (function as u32) << shift);
    });
}

/// Function of a pin, with the values of `Function`.
pub fn function(pin: u32) -> u32 {
    mmio::read(GPFSEL0 + (pin / 10) as usize * 4) >> ((pin % 10) * 3) & 0b111
}

/// Enables or disables the internal resistor of a pin.
pub fn set_pull(pin: u32, pull: Pull) {
    let clock = GPPUDCLK0 + (pin / 32) as usize * 4;
    // Sequence from the manual: 150 cycles must pass between steps.
    LOCK.with(|| {
        mmio::write(GPPUD, pull as u32);
        timer::delay_us(5);
        mmio::write(clock, 1 << (pin % 32));
        timer::delay_us(5);
        mmio::write(GPPUD, 0);
        mmio::write(clock, 0);
    });
}

/// Sets the level of an output pin.
pub fn set_level(pin: u32, high: bool) {
    let register = if high { GPSET0 } else { GPCLR0 };
    mmio::write(register + (pin / 32) as usize * 4, 1 << (pin % 32));
}

pub fn level(pin: u32) -> bool {
    mmio::read(GPLEV0 + (pin / 32) as usize * 4) >> (pin % 32) & 1 != 0
}

/// It is the only light of the board: it tells that the kernel has started.
pub fn turn_on_led() {
    set_led(true);
    set_function(LED, Function::Output);
}

pub fn set_led(on: bool) {
    set_level(LED, !on);
}

pub fn is_led_on() -> bool {
    !level(LED)
}
