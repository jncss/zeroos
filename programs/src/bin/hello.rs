//! Minimal example: prints, waits and ends.

#![no_std]
#![no_main]

use programs::{println, sleep_ms, uptime_ms};

programs::program!(main);

fn main() {
    println!("hello: good morning from a user mode program!");
    let start = uptime_ms();
    for number in 1..=3 {
        sleep_ms(500);
        println!("hello: {number}, started {} ms ago", uptime_ms() - start);
    }
}
