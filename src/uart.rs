//! Serial console: PL011 (UART0) on GPIO 14 (TX) and 15 (RX), 115200 8N1.

use crate::{
    gpio::{self, Function},
    mmio,
};

const DR: usize = mmio::UART0;
const FR: usize = mmio::UART0 + 0x18;
const IBRD: usize = mmio::UART0 + 0x24;
const FBRD: usize = mmio::UART0 + 0x28;
const LCRH: usize = mmio::UART0 + 0x2C;
const CR: usize = mmio::UART0 + 0x30;
const IMSC: usize = mmio::UART0 + 0x38;
const ICR: usize = mmio::UART0 + 0x44;

const FR_TXFF: u32 = 1 << 5;

/// Must match init_uart_clock in sd/config.txt.
const CLOCK_HZ: u32 = 48_000_000;
const BAUD: u32 = 115_200;
/// Fixed-point divisor with 6 fractional bits: clock / (16 * baud) * 64.
const DIVISOR: u32 = (CLOCK_HZ * 4 + BAUD / 2) / BAUD;

pub fn init() {
    mmio::write(CR, 0);

    // The PL011 may be connected to the Bluetooth chip (GPIO 32/33): it is disconnected
    // so that its RX does not interfere with that of GPIO 15.
    gpio::set_function(32, Function::Input);
    gpio::set_function(33, Function::Input);
    gpio::set_function(14, Function::Alt0);
    gpio::set_function(15, Function::Alt0);
    gpio::set_pull(15, gpio::Pull::Up); // stable RX even without a cable

    mmio::write(IMSC, 0);
    mmio::write(ICR, 0x7FF);
    mmio::write(IBRD, DIVISOR >> 6);
    mmio::write(FBRD, DIVISOR & 0x3F);
    mmio::write(LCRH, 0b11 << 5 | 1 << 4); // 8 bits, FIFO enabled
    mmio::write(CR, 1 << 9 | 1 << 8 | 1); // RX, TX and UART enabled
}

fn put(byte: u8) {
    while mmio::read(FR) & FR_TXFF != 0 {
        core::hint::spin_loop();
    }
    mmio::write(DR, byte as u32);
}

pub fn write(text: &str) {
    for byte in text.bytes() {
        if byte == b'\n' {
            put(b'\r');
        }
        put(byte);
    }
}
