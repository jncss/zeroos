//! Switch with a web page, on port 8081. It turns on and off a LED between GPIO 17 (pin 11) and
//! GND (pin 9), with a resistor of 330 ohms or more. A button between GPIO 27 (pin 13) and GND
//! (pin 14) does it too. Without the button or the LED it works just the same.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{
    Error,
    pin::{Input, Output, Pull},
    println,
    web::{Answer, Server},
};

programs::program!(main);

const PORT: u16 = 8081;
const LED: u32 = 17;
const BUTTON: u32 = 27;

/// Checks in a row, one every 10 ms or more, before believing the button: when it is pressed or
/// released, its level goes up and down for a moment.
const CHECKS: u32 = 3;

fn main() {
    if let Err(error) = run() {
        println!("switch: {error}");
        programs::exit(1);
    }
}

fn run() -> Result<(), Error> {
    // It only uses the pin while the LED is on: there might be something else connected to it.
    let mut led = None;
    let button = Input::open(BUTTON, Pull::Up)?;
    let mut server = Server::open(PORT)?;
    println!("switch: LED on GPIO {LED}, button on GPIO {BUTTON}, page on port {PORT}");

    let mut is_on = false;
    // If it already is, it does not count.
    let mut is_pressed = !button.is_high();
    let mut checks = 0;
    loop {
        server.attend(10, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page(page(is_on, is_pressed)),
            ("POST", "/on" | "/off") => {
                is_on = request.path == "/on";
                Answer::see("/")
            }
            _ => Answer::not_found(),
        })?;

        checks = if button.is_high() == is_pressed {
            checks + 1
        } else {
            0
        };
        if checks == CHECKS {
            (is_pressed, checks) = (!is_pressed, 0);
            is_on ^= is_pressed;
        }
        if is_on && led.is_none() {
            led = Some(Output::open(LED, true)?);
        } else if !is_on {
            led = None;
        }
    }
}

fn page(is_on: bool, is_pressed: bool) -> String {
    let (state, path, action) = match is_on {
        true => ("on", "/off", "Turn it off"),
        false => ("off", "/on", "Turn it on"),
    };
    let button = if is_pressed { "pressed" } else { "released" };
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>Switch</title>\n\
         <h1>The LED is {state}</h1>\n\
         <form method=\"post\" action=\"{path}\"><button>{action}</button></form>\n\
         <p>The button is {button}.\n\
         </html>\n"
    )
}
