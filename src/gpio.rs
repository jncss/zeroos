use crate::{mmio, timer};

const GPFSEL0: usize = mmio::GPIO;
const GPSET0: usize = mmio::GPIO + 0x1C;
const GPCLR0: usize = mmio::GPIO + 0x28;
const GPLEV0: usize = mmio::GPIO + 0x34;
const GPPUD: usize = mmio::GPIO + 0x94;
const GPPUDCLK0: usize = mmio::GPIO + 0x98;

/// LED verd de la placa: GPIO 29, actiu a nivell baix (a la Zero 2 W).
const LED: u32 = 29;

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Function {
    Input = 0b000,
    Output = 0b001,
    Alt0 = 0b100,
    Alt3 = 0b111,
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Pull {
    None = 0b00,
    Up = 0b10,
}

pub fn set_function(pin: u32, function: Function) {
    let reg = GPFSEL0 + (pin / 10) as usize * 4;
    let shift = (pin % 10) * 3;
    let value = mmio::read(reg) & !(0b111 << shift);
    mmio::write(reg, value | (function as u32) << shift);
}

/// Funció d'un pin, amb els valors de `Function`.
pub fn function(pin: u32) -> u32 {
    mmio::read(GPFSEL0 + (pin / 10) as usize * 4) >> ((pin % 10) * 3) & 0b111
}

/// Activa o desactiva la resistència interna d'un pin.
pub fn set_pull(pin: u32, pull: Pull) {
    let clock = GPPUDCLK0 + (pin / 32) as usize * 4;
    // Seqüència del manual: cal esperar 150 cicles entre passos.
    mmio::write(GPPUD, pull as u32);
    timer::delay_us(5);
    mmio::write(clock, 1 << (pin % 32));
    timer::delay_us(5);
    mmio::write(GPPUD, 0);
    mmio::write(clock, 0);
}

/// Posa el nivell d'un pin de sortida.
pub fn set_level(pin: u32, high: bool) {
    let register = if high { GPSET0 } else { GPCLR0 };
    mmio::write(register + (pin / 32) as usize * 4, 1 << (pin % 32));
}

pub fn level(pin: u32) -> bool {
    mmio::read(GPLEV0 + (pin / 32) as usize * 4) >> (pin % 32) & 1 != 0
}

pub fn led_init() {
    led_set(false);
    set_function(LED, Function::Output);
}

pub fn led_set(on: bool) {
    set_level(LED, !on);
}
