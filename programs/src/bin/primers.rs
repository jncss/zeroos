//! Calcula sense parar ni cridar el kernel: el timer li ha de treure el torn perquè
//! la resta continuï funcionant.

#![no_std]
#![no_main]

use programs::{println, uptime_ms};

programs::program!(main);

const LIMIT: u32 = 3_000_000;
const EXPECTED: usize = 216_816;

fn main() {
    let start = uptime_ms();
    let count = (2..LIMIT).filter(|&number| is_prime(number)).count();
    println!(
        "primers: n'hi ha {count} fins a {LIMIT}, calculats en {} ms",
        uptime_ms() - start
    );
    assert_eq!(count, EXPECTED);
}

fn is_prime(number: u32) -> bool {
    number == 2
        || !number.is_multiple_of(2)
            && (3..)
                .step_by(2)
                .take_while(|divisor| divisor * divisor <= number)
                .all(|divisor| !number.is_multiple_of(divisor))
}
