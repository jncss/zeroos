#![no_std]
#![no_main]

use programs::println;

programs::program!(main);

fn main() {
    println!("Hello, world!");
}
