//! Consola sèrie: PL011 (UART0) a GPIO 14 (TX) i 15 (RX), 115200 8N1.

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

/// Ha de coincidir amb init_uart_clock de sd/config.txt.
const CLOCK_HZ: u32 = 48_000_000;
const BAUD: u32 = 115_200;
/// Divisor en punt fix amb 6 bits fraccionaris: clock / (16 * baud) * 64.
const DIVISOR: u32 = (CLOCK_HZ * 4 + BAUD / 2) / BAUD;

pub fn init() {
    mmio::write(CR, 0);

    // La PL011 pot estar connectada al xip Bluetooth (GPIO 32/33): la'n desfem
    // perquè el seu RX no interfereixi amb el del GPIO 15.
    gpio::set_function(32, Function::Input);
    gpio::set_function(33, Function::Input);
    gpio::set_function(14, Function::Alt0);
    gpio::set_function(15, Function::Alt0);
    gpio::set_pull(15, gpio::Pull::Up); // RX estable encara que no hi hagi cable

    mmio::write(IMSC, 0);
    mmio::write(ICR, 0x7FF);
    mmio::write(IBRD, DIVISOR >> 6);
    mmio::write(FBRD, DIVISOR & 0x3F);
    mmio::write(LCRH, 0b11 << 5 | 1 << 4); // 8 bits, FIFO activada
    mmio::write(CR, 1 << 9 | 1 << 8 | 1); // RX, TX i UART activades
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
