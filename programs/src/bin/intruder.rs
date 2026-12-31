//! Tries to do what programs are not allowed to. The kernel must not let it read the
//! settings, which have the password of the Wi-Fi network, and must stop it when it reads the
//! kernel's memory. Everything else must go on as if nothing had happened.

#![no_std]
#![no_main]

use programs::{Error, file, println};

programs::program!(main);

const KERNEL: *const u32 = 0x8_0000 as *const u32;

fn main() {
    match file::read("/settings.txt") {
        Err(Error::Forbidden) => println!("intruder: I cannot read the settings"),
        Err(error) => println!("intruder: ERROR, settings: {error}"),
        Ok(_) => println!("intruder: ERROR, I was able to read the settings"),
    }
    println!("intruder: trying to read the kernel's memory...");
    // SAFETY: there is none: that is precisely what is being tested.
    let word = unsafe { KERNEL.read_volatile() };
    println!("intruder: ERROR, I was able to read {word:#x}");
}
