//! Prova de llegir la memòria del kernel, cosa que no pot fer: el kernel l'ha
//! d'aturar, i la resta ha de continuar com si res.

#![no_std]
#![no_main]

use programs::println;

programs::program!(main);

const KERNEL: *const u32 = 0x8_0000 as *const u32;

fn main() {
    println!("intrus: provo de llegir la memoria del kernel...");
    // SAFETY: no n'hi ha cap: és justament el que es vol provar.
    let word = unsafe { KERNEL.read_volatile() };
    println!("intrus: ERROR, he pogut llegir {word:#x}");
}
