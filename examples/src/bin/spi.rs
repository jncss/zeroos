//! Checks the SPI bus without any device: with a wire between GPIO 10 and GPIO 9 (pins 19 and 21 of
//! the connector), everything that is sent comes back.

#![no_std]
#![no_main]

use programs::{Error, println, spi::Device};

programs::program!(main);

fn main() -> Result<(), Error> {
    // Device 0, the one that is chosen with GPIO 8, at 1 MHz and in mode 0.
    let mut device = Device::open(0, 1_000_000, 0)?;
    let mut data = [0; 200];
    for (number, byte) in data.iter_mut().enumerate() {
        *byte = number as u8;
    }
    let sent = data;
    // With SPI, something is always received for each byte that is sent.
    device.transfer(&mut data)?;
    if data == sent {
        println!("Everything has come back");
    } else {
        println!("It has not come back: is there a wire between GPIO 10 and 9?");
    }
    // With a sensor, "write_read" asks it for the value of a register:
    //     let mut value = [0; 2];
    //     device.write_read(&[register], &mut value)?;
    Ok(())
}
