//! Makes the green LED of the board blink. Nothing has to be connected.

#![no_std]
#![no_main]

use programs::{
    Error,
    pin::{BOARD_LED, Output},
    println, sleep_ms,
};

programs::program!(main);

fn main() -> Result<(), Error> {
    let mut led = Output::open(BOARD_LED, true)?;
    println!("blink: the green LED of the board is blinking");
    // It goes on until the program is stopped. Then the LED stays lit, as before.
    loop {
        led.set(false);
        sleep_ms(500);
        led.set(true);
        sleep_ms(500);
    }
}
