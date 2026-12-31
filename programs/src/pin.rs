//! Pins of the 40-pin connector, by GPIO number: from 2 to 13 and from 16 to 27. Each one can
//! only be used by one program at a time, and it is an input again when it is dropped. GPIO 2 and
//! 3 are always pulled up, by resistors on the board.
//!
//! They work at 3.3 V: 5 V damage the board. Each output can give 16 mA at most, so a LED needs
//! a resistor.

use crate::{Error, Handle, abi, call};

/// The green LED of the board, to use it as an `Output`: high turns it on. It is not in the
/// connector, and it is lit while no program uses it.
pub use abi::BOARD_LED;

/// What an input is connected to, inside the chip, when nothing else sets its level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    None,
    /// High. For a button between the pin and GND: pressed, it is low.
    Up,
    Down,
}

pub struct Input(Handle);

impl Input {
    pub fn open(gpio: u32, pull: Pull) -> Result<Self, Error> {
        let mode = match pull {
            Pull::None => abi::PIN_INPUT,
            Pull::Up => abi::PIN_PULL_UP,
            Pull::Down => abi::PIN_PULL_DOWN,
        };
        open(gpio, mode).map(Self)
    }

    pub fn is_high(&self) -> bool {
        is_high(&self.0)
    }
}

pub struct Output(Handle);

impl Output {
    pub fn open(gpio: u32, high: bool) -> Result<Self, Error> {
        open(gpio, if high { abi::PIN_HIGH } else { abi::PIN_LOW }).map(Self)
    }

    pub fn set(&mut self, high: bool) {
        // It cannot fail: it is an output.
        let _ = call(abi::WRITE_PIN, [self.0.0, high.into(), 0, 0]);
    }

    /// The level that the pin really has.
    pub fn is_high(&self) -> bool {
        is_high(&self.0)
    }
}

fn open(gpio: u32, mode: usize) -> Result<Handle, Error> {
    call(abi::OPEN_PIN, [gpio as usize, mode, 0, 0]).map(Handle)
}

fn is_high(pin: &Handle) -> bool {
    call(abi::READ_PIN, [pin.0, 0, 0, 0]) == Ok(1)
}
