//! Connects to an internet server and asks it for a web page.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use programs::{
    Error,
    net::{self, Connection},
    println,
};

programs::program!(main);

const SERVER: &str = "example.com";

fn main() -> Result<(), Error> {
    // Just after the board starts, there is no network yet. This waits for a minute at most.
    let address = net::wait(60_000)?;
    println!("client: the address of the board is {address}");

    // 80 is the port of the web. Nothing is encrypted, so "https" pages cannot be read.
    let mut connection = Connection::open(SERVER, 80)?;
    connection.send(b"GET / HTTP/1.0\r\nHost: ")?;
    connection.send(SERVER.as_bytes())?;
    connection.send(b"\r\n\r\n")?;

    // The server ends the connection after the page.
    let answer = connection.receive_to_end()?;
    let text = String::from_utf8_lossy(&answer);
    let status = text.lines().next().unwrap_or("nothing");
    println!("client: {SERVER} says {status}, {} bytes", answer.len());
    Ok(())
}
