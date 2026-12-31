//! Tries to read the kernel's memory, which it is not allowed to: the kernel must stop it,
//! and everything else must go on as if nothing had happened.

#![no_std]
#![no_main]

use programs::println;

programs::program!(main);

const KERNEL: *const u32 = 0x8_0000 as *const u32;

fn main() {
    println!("intruder: trying to read the kernel's memory...");
    // SAFETY: there is none: that is precisely what is being tested.
    let word = unsafe { KERNEL.read_volatile() };
    println!("intruder: ERROR, I was able to read {word:#x}");
}
