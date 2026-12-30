//! Exemple mínim: escriu, espera i acaba.

#![no_std]
#![no_main]

use programs::{println, sleep_ms, uptime_ms};

programs::program!(main);

fn main() {
    println!("hola: bon dia des d'un programa en mode usuari!");
    let start = uptime_ms();
    for number in 1..=3 {
        sleep_ms(500);
        println!(
            "hola: {number}, fa {} ms que he començat",
            uptime_ms() - start
        );
    }
}
