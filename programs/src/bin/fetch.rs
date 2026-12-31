//! Asks an internet server for a web page, and shows the title. With another program, it can
//! be started with the name of the server and the path as arguments.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{Error, net, println, process, uptime_ms};

programs::program!(main);

fn main() {
    let arguments = process::arguments();
    let mut words = arguments.split_whitespace();
    let server = words.next().unwrap_or("example.com");
    let path = words.next().unwrap_or("/");
    if let Err(error) = fetch(server, path) {
        println!("fetch: {server}: {error}");
        programs::exit(1);
    }
}

fn fetch(server: &str, path: &str) -> Result<(), Error> {
    let own = net::wait(60_000)?;
    let start = uptime_ms();
    let mut connection = net::Connection::open(server, 80)?;
    // With this version of the protocol, the server finishes after the page.
    let request = format!("GET {path} HTTP/1.0\r\nHost: {server}\r\n\r\n");
    connection.send(request.as_bytes())?;
    let answer = connection.receive_to_end()?;
    let elapsed = uptime_ms() - start;

    let answer = String::from_utf8_lossy(&answer);
    let status = answer.lines().next().unwrap_or_default();
    let title = answer
        .split_once("<title>")
        .and_then(|(_, rest)| rest.split_once("</title>"))
        .map_or("no title", |(title, _)| title.trim());
    println!("fetch: from {own} to {server}{path}: {status}");
    println!("fetch: \"{title}\", {} bytes in {elapsed} ms", answer.len());
    Ok(())
}
