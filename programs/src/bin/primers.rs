//! Compta nombres primers amb quatre còpies d'ell mateix, una per nucli. Cada còpia
//! calcula sense parar ni cridar el kernel: el timer li ha de treure el torn perquè la
//! resta continuï funcionant.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, vec::Vec};
use programs::{
    Error, println,
    process::{self, Exit},
    uptime_ms,
};

programs::program!(main);

const LIMIT: u32 = 3_000_000;
const EXPECTED: i32 = 216_816;
const COPIES: u32 = 4;

fn main() {
    // El kernel l'engega sense arguments; ell engega les còpies amb el seu número.
    if let Ok(copy) = process::arguments().parse() {
        programs::exit(count_primes(copy));
    }
    let start = uptime_ms();
    match count_with_copies() {
        Ok(count) => {
            let elapsed = uptime_ms() - start;
            println!("primers: n'hi ha {count} fins a {LIMIT}, calculats en {elapsed} ms");
            assert_eq!(count, EXPECTED);
        }
        Err(error) => {
            println!("primers: {error}");
            programs::exit(1);
        }
    }
}

fn count_with_copies() -> Result<i32, Error> {
    let copies = (0..COPIES)
        .map(|copy| process::start("/programs/primers.elf", &format!("{copy}")))
        .collect::<Result<Vec<_>, _>>()?;
    let mut total = 1; // el 2, que és l'únic parell
    for copy in copies {
        match copy.wait()? {
            Exit::Code(count) => total += count,
            Exit::Fault => println!("primers: una copia ha fallat"),
        }
    }
    Ok(total)
}

/// Compta els primers entre els nombres senars que toquen a una còpia.
fn count_primes(copy: u32) -> i32 {
    (3 + 2 * copy..LIMIT)
        .step_by(2 * COPIES as usize)
        .filter(|&number| is_prime(number))
        .count() as i32
}

fn is_prime(number: u32) -> bool {
    (3..)
        .step_by(2)
        .take_while(|divisor| divisor * divisor <= number)
        .all(|divisor| !number.is_multiple_of(divisor))
}
