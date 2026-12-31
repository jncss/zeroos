//! Shows the addresses of the devices connected through I2C, by trying to read from all of them.

#![no_std]
#![no_main]

use programs::{
    Error,
    i2c::{ADDRESSES, Device},
    println,
};

programs::program!(main);

fn main() {
    let mut count = 0;
    for address in ADDRESSES {
        match Device::open(address).and_then(|mut device| device.read(&mut [0])) {
            Ok(()) => {
                println!("i2c: there is a device at {address:#04x}");
                count += 1;
            }
            Err(Error::NotFound) => {}
            // Another program is using that one, so it must be there.
            Err(Error::InUse) => println!("i2c: {address:#04x} is already in use"),
            Err(error) => {
                println!("i2c: {address:#04x}: {error}");
                programs::exit(1);
            }
        }
    }
    if count == 0 {
        println!("i2c: nothing answers");
    }
}
