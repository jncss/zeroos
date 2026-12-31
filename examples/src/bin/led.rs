//! Makes a LED blink ten times. The LED goes between GPIO 17 (pin 11 of the connector) and GND
//! (pin 9), with a resistor of 330 ohms.

#![no_std]
#![no_main]

use programs::{Error, pin::Output, println, sleep_ms};

programs::program!(main);

fn main() -> Result<(), Error> {
    // It starts turned off. No other program can use the pin in the meantime.
    let mut led = Output::open(17, false)?;
    println!("led: blinking on GPIO 17");
    for _ in 0..10 {
        led.set(true);
        sleep_ms(500);
        led.set(false);
        sleep_ms(500);
    }
    // When the program ends, the pin is free again.
    Ok(())
}
