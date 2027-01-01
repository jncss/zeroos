//! Access to the peripheral registers of the BCM2710A1 (RP3A0).

use core::ptr::{read_volatile, write_volatile};

/// Physical address of the peripherals as seen by the ARM cores.
pub const PERIPHERAL_BASE: usize = 0x3F00_0000;

pub const IRQ: usize = PERIPHERAL_BASE + 0xB200;
pub const MAILBOX: usize = PERIPHERAL_BASE + 0xB880;
pub const GPIO: usize = PERIPHERAL_BASE + 0x20_0000;
pub const UART0: usize = PERIPHERAL_BASE + 0x20_1000;
pub const POWER: usize = PERIPHERAL_BASE + 0x10_0000;
pub const CLOCKS: usize = PERIPHERAL_BASE + 0x10_1000;
pub const RANDOM: usize = PERIPHERAL_BASE + 0x10_4000;
pub const SDHOST: usize = PERIPHERAL_BASE + 0x20_2000;
pub const SPI: usize = PERIPHERAL_BASE + 0x20_4000;
pub const AUX: usize = PERIPHERAL_BASE + 0x21_5000;
pub const PWM: usize = PERIPHERAL_BASE + 0x20_C000;
pub const I2C: usize = PERIPHERAL_BASE + 0x80_4000;
pub const EMMC: usize = PERIPHERAL_BASE + 0x30_0000;

/// Local controller of the ARM cores (outside the peripheral block).
pub const LOCAL: usize = 0x4000_0000;

pub fn read(addr: usize) -> u32 {
    // SAFETY: it is only called with register addresses from this module.
    unsafe { read_volatile(addr as *const u32) }
}

pub fn write(addr: usize, value: u32) {
    // SAFETY: it is only called with register addresses from this module.
    unsafe { write_volatile(addr as *mut u32, value) }
}
