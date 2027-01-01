//! Saves files on the microSD card, and counts how many times it has been started, even if the
//! board is unplugged in between.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{Error, file, println, uptime_ms};

programs::program!(main);

fn main() -> Result<(), Error> {
    // Paths without "/" at the start are in the directory of the program, /data/storage, where
    // the others cannot look. This adds a line to a file, or creates it.
    file::append("starts.txt", "started\n")?;

    let content = file::read("starts.txt")?;
    let count = String::from_utf8_lossy(&content).lines().count();
    println!("I have been started {count} times");

    // Files should not grow forever.
    if count == 1000 {
        file::remove("starts.txt")?;
    }

    // This one has the last start only: "write" replaces the whole file.
    file::write("last.txt", format!("{} ms after the board\n", uptime_ms()))?;

    // What does not have to be kept goes in /tmp, which is emptied when the board starts. The other
    // programs can read it, and change it. The settings can take this away from a program.
    if let Err(error) = file::write("/tmp/storage.txt", format!("{count} starts\n")) {
        println!("/tmp: {error}");
    }

    // The files of the system can be read, but not changed, with their whole path: "/config.txt".
    for entry in file::list("")? {
        println!("{} has {} bytes", entry.name, entry.size);
    }
    Ok(())
}
