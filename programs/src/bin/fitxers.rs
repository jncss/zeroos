//! Mostra què hi ha a la carpeta dels programes i les opcions de `config.txt`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use programs::{Error, file, println};

programs::program!(main);

fn main() {
    if let Err(error) = show_files() {
        println!("fitxers: {error}");
        programs::exit(1);
    }
}

fn show_files() -> Result<(), Error> {
    let mut entries = file::list("/programs")?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in entries {
        println!("fitxers: {:>8}  {}", entry.size, entry.name);
    }

    let config = String::from_utf8_lossy(&file::read("/config.txt")?).into_owned();
    let options = config
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    println!("fitxers: config.txt te {} opcions", options.count());
    Ok(())
}
