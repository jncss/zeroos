//! Makes a LED brighter and dimmer, little by little. The LED goes between GPIO 18 (pin 12 of the
//! connector) and GND (pin 14), with a resistor of 330 ohms.

#![no_std]
#![no_main]

use programs::{Error, pin::Pwm, println, sleep_ms};

programs::program!(main);

fn main() -> Result<(), Error> {
    // It is turned on and off 1000 times per second: the eye only sees how long it is on. It starts
    // turned off.
    let mut led = Pwm::open(18, 1000)?;
    println!("Dimming on GPIO 18");
    for _ in 0..5 {
        for percent in (0..=100).chain((0..100).rev()) {
            led.set_percent(percent)?;
            sleep_ms(10);
        }
    }
    // A servo wants a pulse 50 times per second, and how long it is tells where to go:
    //     let mut servo = Pwm::open(18, 50)?;
    //     servo.set_pulse_us(1500)?; // the middle
    Ok(())
}
