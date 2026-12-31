//! Uses dynamic memory: lists and texts that grow while the program runs.

#![no_std]
#![no_main]

// Everything that needs dynamic memory is in this crate, which comes with Rust.
extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use programs::println;

programs::program!(main);

fn main() {
    let mut squares = Vec::new();
    for number in 1..=5 {
        squares.push(number * number);
    }
    println!("memory: {squares:?}");

    let mut text = String::from("the sum");
    text += &format!(" is {}", squares.iter().sum::<u32>());
    println!("memory: {text}");

    // If there is not enough memory, the program stops with an error. When asking for a lot, it
    // can be checked first.
    let mut large: Vec<u8> = Vec::new();
    match large.try_reserve_exact(16 << 20) {
        Ok(()) => println!("memory: there is room for 16 MiB more"),
        Err(_) => println!("memory: there is no room for 16 MiB more"),
    }
    // Here all of it is freed, by itself.
}
