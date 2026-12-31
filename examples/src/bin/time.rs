//! Shows the date and time, and measures how long something takes.

#![no_std]
#![no_main]

use programs::{Error, println, sleep_ms, time::Time, uptime_ms};

programs::program!(main);

fn main() -> Result<(), Error> {
    // The board has no clock of its own: it asks the internet a few seconds after it starts. This
    // waits for a minute at most, and gives an error if the time is still not known.
    let time = Time::wait(60_000)?;

    // In the time zone of the settings.
    let date = time.local();
    println!("time: it is {date}");
    println!("time: there are {} hours left today", 23 - date.hour);

    // To measure, better the time since the board started: it never jumps.
    let start = uptime_ms();
    sleep_ms(500);
    println!("time: I have slept for {} ms", uptime_ms() - start);
    Ok(())
}
