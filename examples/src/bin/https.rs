//! Asks a server on the internet for some data, through an encrypted connection: the name of the last
//! version of the Linux kernel.

#![no_std]
#![no_main]

use programs::{Error, http::Request, net, println};

programs::program!(main);

const ADDRESS: &str = "https://www.kernel.org/finger_banner";

fn main() -> Result<(), Error> {
    // Just after the board starts, there is no network yet. This waits for a minute at most.
    net::wait(60_000)?;

    // If the server cannot prove who it is, this is an error. `Request::post` sends something.
    let answer = Request::get(ADDRESS)
        .header("User-Agent", "ZeroOS")
        .send()?;

    let text = answer.text();
    let first = text.lines().next().unwrap_or("nothing");
    println!("{ADDRESS} says {}: {first}", answer.status);
    Ok(())
}
