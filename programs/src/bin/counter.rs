//! Counts how many times it has been started, even if the board is unplugged in between, and notes
//! when. What it saves is in `/data/counter`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{Error, file, println, time::Time};

programs::program!(main);

const COUNT: &str = "count.txt";
const HISTORY: &str = "history.txt";
/// When the history is larger than this, it starts again.
const MAX_HISTORY: usize = 10_000;
const TIME_LIMIT_MS: u32 = 30_000;

fn main() {
    match count() {
        Ok(1) => println!("counter: this is the first time I am started"),
        Ok(count) => println!("counter: I have been started {count} times"),
        Err(error) => {
            println!("counter: {error}");
            programs::exit(1);
        }
    }
}

fn count() -> Result<u32, Error> {
    let before = match file::read(COUNT) {
        Ok(text) => String::from_utf8_lossy(&text).trim().parse().unwrap_or(0),
        Err(Error::NotFound) => 0,
        Err(error) => return Err(error),
    };
    let count = before + 1;
    file::write(COUNT, format!("{count}\n"))?;

    let mut files = file::list("")?.into_iter();
    if files.any(|file| file.name == HISTORY && file.size > MAX_HISTORY) {
        file::remove(HISTORY)?;
    }
    // Just after the start, the board does not know the time yet.
    let date = match Time::wait(TIME_LIMIT_MS) {
        Ok(time) => format!("{}", time.local()),
        Err(_) => String::from("unknown date"),
    };
    file::append(HISTORY, format!("{count}: {date}\n"))?;
    Ok(count)
}
