//! Pins of the 40-pin connector for the programs, and the LED of the board. Each one is used by a
//! single program, and when it ends, however it does, the pin goes back to how it was when the
//! board started.

use crate::{
    abi::{self, BOARD_LED, Error},
    gpio::{self, Function, Pull},
};
use core::sync::atomic::{
    AtomicU32,
    Ordering::{AcqRel, Relaxed, Release},
};

/// GPIO 0 to 27 are in the connector, except these: 0 and 1 are to identify the boards that are
/// plugged in on top, and 14 and 15 are the serial port. The LED is not in the connector.
const AVAILABLE: u32 = 0x0FFF_FFFF & !(0b11 | 0b11 << 14) | 1 << BOARD_LED;

/// One bit for each pin in use.
static USED: AtomicU32 = AtomicU32::new(0);

pub struct Pin {
    number: u32,
    is_output: bool,
}

impl Pin {
    /// `mode` is one of those of `abi::OPEN_PIN`.
    pub fn open(number: usize, mode: usize) -> Result<Self, Error> {
        let is_output = matches!(mode, abi::PIN_LOW | abi::PIN_HIGH);
        let pull = match mode {
            abi::PIN_INPUT | abi::PIN_LOW | abi::PIN_HIGH => Pull::None,
            abi::PIN_PULL_UP => Pull::Up,
            abi::PIN_PULL_DOWN => Pull::Down,
            _ => return Err(Error::Invalid),
        };
        let mut pin = Self::reserve(number)?;
        if pin.number == BOARD_LED {
            // The kernel has already made it an output.
            pin.is_output = is_output;
            pin.set_level(mode == abi::PIN_HIGH)?;
            return Ok(pin);
        }
        gpio::set_pull(pin.number, pull);
        if is_output {
            pin.is_output = true;
            // The level first: not even for a moment must it have the other one.
            gpio::set_level(pin.number, mode == abi::PIN_HIGH);
            gpio::set_function(pin.number, Function::Output);
        }
        Ok(pin)
    }

    /// For something of the chip that uses the pin, without the internal resistor.
    pub fn open_function(number: usize, function: Function) -> Result<Self, Error> {
        let pin = Self::reserve(number)?;
        gpio::set_pull(pin.number, Pull::None);
        gpio::set_function(pin.number, function);
        Ok(pin)
    }

    fn reserve(number: usize) -> Result<Self, Error> {
        let number = u32::try_from(number).map_err(|_| Error::Invalid)?;
        let bit = 1u32.checked_shl(number).ok_or(Error::Invalid)?;
        if AVAILABLE & bit == 0 {
            return Err(Error::Forbidden);
        }
        if USED.fetch_or(bit, AcqRel) & bit != 0 {
            return Err(Error::InUse);
        }
        Ok(Self {
            number,
            is_output: false,
        })
    }

    pub fn level(&self) -> bool {
        match self.number {
            BOARD_LED => gpio::is_led_on(),
            number => gpio::level(number),
        }
    }

    /// It must be an output.
    pub fn set_level(&self, high: bool) -> Result<(), Error> {
        if !self.is_output {
            return Err(Error::Invalid);
        }
        match self.number {
            BOARD_LED => gpio::set_led(high),
            number => gpio::set_level(number, high),
        }
        Ok(())
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        if self.number == BOARD_LED {
            gpio::set_led(true);
        } else {
            gpio::set_function(self.number, Function::Input);
            gpio::set_pull(self.number, usual_pull(self.number));
        }
        USED.fetch_and(!(1 << self.number), Release);
    }
}

/// The resistor that the chip connects when it is turned on.
fn usual_pull(number: u32) -> Pull {
    if number <= 8 { Pull::Up } else { Pull::Down }
}

/// Makes all the pins inputs, because of a fatal error: whatever the programs had turned on must
/// not stay like that. The LED of the board, instead, is lit.
pub fn stop_all() {
    gpio::set_led(true);
    let used = USED.load(Relaxed) & !(1 << BOARD_LED);
    for number in (0..u32::BITS).filter(|number| used >> number & 1 != 0) {
        gpio::set_function(number, Function::Input);
    }
}
