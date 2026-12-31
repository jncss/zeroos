//! Tries to do what programs are not allowed to. The kernel must not let it read the
//! settings, which have the password of the Wi-Fi network, or write outside its directory, and
//! must stop the copy of itself that reads the kernel's memory. Everything else must go on as if nothing had happened.

#![no_std]
#![no_main]

use programs::{
    Error, exit, file, println,
    process::{self, Exit},
};

programs::program!(main);

const KERNEL: *const u32 = 0x8_0000 as *const u32;
const READ_KERNEL: &str = "read the kernel";

fn main() {
    if process::arguments() == READ_KERNEL {
        println!("intruder: trying to read the kernel's memory...");
        // SAFETY: there is none: that is precisely what is being tested.
        let word = unsafe { KERNEL.read_volatile() };
        return println!("intruder: ERROR, I was able to read {word:#x}");
    }

    match file::read("/settings.txt") {
        Err(Error::Forbidden) => println!("intruder: I cannot read the settings"),
        Err(error) => fail(format_args!("settings: {error}")),
        Ok(_) => fail(format_args!("I was able to read the settings")),
    }
    match file::write("/programs/intruder.txt", "I was here") {
        Err(Error::Forbidden) => println!("intruder: I cannot write outside my directory"),
        Err(error) => fail(format_args!("writing: {error}")),
        Ok(()) => fail(format_args!("I was able to write outside my directory")),
    }
    let copy = process::start("/programs/intruder.elf", READ_KERNEL);
    match copy.and_then(|copy| copy.wait()) {
        Ok(Exit::Fault) => println!("intruder: the kernel has stopped my copy"),
        Ok(Exit::Code(_)) => fail(format_args!("the kernel has not stopped my copy")),
        Err(error) => fail(format_args!("my copy: {error}")),
    }
}

fn fail(reason: core::fmt::Arguments) {
    println!("intruder: ERROR, {reason}");
    exit(1);
}
