//! Starts two copies of itself, which run at the same time, and waits for their results.

#![no_std]
#![no_main]

use programs::{Error, println, process};

programs::program!(main);

const PATH: &str = "/programs/processes.elf";

fn main() -> Result<(), Error> {
    // The kernel starts it without arguments. The copies do have them, and only do the sum.
    if let Ok(last) = process::arguments().parse() {
        let sum: i32 = (1..=last).sum();
        // The code a program ends with is its result. Without this, it is 0.
        programs::exit(sum);
    }

    // "start" does not wait: there are four cores, and each copy can use one.
    let first = process::start(PATH, "100")?;
    let second = process::start(PATH, "200")?;

    // "wait" does. It gives Exit::Code(5050), or Exit::Fault if the kernel had to stop the copy.
    println!("processes: up to 100, {:?}", first.wait()?);
    println!("processes: up to 200, {:?}", second.wait()?);
    Ok(())
}
