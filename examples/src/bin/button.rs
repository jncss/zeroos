//! Tells when a button is pressed. The button goes between GPIO 27 (pin 13 of the connector) and GND
//! (pin 14).

#![no_std]
#![no_main]

use programs::{
    Error,
    pin::{Input, Pull},
    println, sleep_ms,
};

programs::program!(main);

fn main() -> Result<(), Error> {
    // "Pull::Up" keeps the pin high. The button, when it is pressed, connects it to GND: low.
    let button = Input::open(27, Pull::Up)?;
    println!("button: waiting for the button on GPIO 27");
    let mut was_pressed = false;
    loop {
        let is_pressed = !button.is_high();
        if is_pressed && !was_pressed {
            println!("button: pressed");
        }
        was_pressed = is_pressed;
        // The level goes up and down for a moment when the button moves: this skips it.
        sleep_ms(30);
    }
}
