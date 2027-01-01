//! Changes some records of a file without writing the rest again, and measures how long it takes.
//! Several programs, or several copies of this one, can do it with the same file.

#![no_std]
#![no_main]

use programs::{Error, file::Editable, println, uptime_ms};

programs::program!(main);

const COUNT: usize = 256;
/// A number, and something else. Whole blocks of 512 bytes are the fastest.
const SIZE: usize = 4096;
const CHANGES: usize = 100;

fn main() -> Result<(), Error> {
    // It is created the first time. All the programs can use what is in /shared; without the "/shared/",
    // it would only be for this one, in /data/records.
    let mut file = Editable::open("/shared/records.bin")?;

    let (mut total, mut longest) = (0, 0);
    for change in 0..CHANGES {
        // Here and there.
        let position = change * 37 % COUNT * SIZE;
        let start = uptime_ms();

        // Nobody else that asks for it has the file until this is dropped, at the end of each turn: what
        // is read cannot change before it is written.
        let file = file.lock_to_write(10_000)?;
        if file.size()? < COUNT * SIZE {
            file.set_size(COUNT * SIZE)?; // full of zeros
        }
        let mut record = [0; SIZE];
        file.read_at(position, &mut record)?;
        let number = u64::from_le_bytes(record[..8].try_into().unwrap_or_default());
        record[..8].copy_from_slice(&(number + 1).to_le_bytes());
        // When it returns, it is on the card.
        file.write_at(position, record)?;
        drop(file);

        let elapsed = uptime_ms() - start;
        // The first one may have created the whole file.
        if change > 0 {
            total += elapsed;
            longest = longest.max(elapsed);
        }
    }
    let average = total as f32 / (CHANGES - 1) as f32;
    println!("Each change takes {average:.1} ms, and the longest one, {longest} ms");

    // All of it at once, to compare.
    // It would not fit in the stack, which has 64 KiB.
    static PIECE: [u8; 64 * 1024] = [0; 64 * 1024];
    let start = uptime_ms();
    for position in (0..COUNT * SIZE).step_by(PIECE.len()) {
        file.lock_to_write(10_000)?.write_at(position, &PIECE)?;
    }
    println!("Writing the whole file takes {} ms", uptime_ms() - start);
    Ok(())
}
