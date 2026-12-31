//! Looks for the devices connected through I2C, such as sensors: SDA goes to GPIO 2 (pin 3 of the
//! connector) and SCL to GPIO 3 (pin 5).

#![no_std]
#![no_main]

use programs::{
    Error,
    i2c::{ADDRESSES, Device},
    println,
};

programs::program!(main);

fn main() -> Result<(), Error> {
    println!("i2c: looking for devices");
    for address in ADDRESSES {
        // Each device has an address. If one byte can be read from it, there is somebody there.
        let mut device = Device::open(address)?;
        match device.read(&mut [0]) {
            Ok(()) => println!("i2c: there is a device at {address:#04x}"),
            Err(Error::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    // Once the address is known, "write_read" asks a device for the value of a register:
    //     let mut value = [0; 2];
    //     device.write_read(&[register], &mut value)?;
    println!("i2c: done");
    Ok(())
}
