//! Web page with a button that counts, on port 8080. To see it, open "http://192.168.1.42:8080" in
//! a browser, with the address of the board. Anyone on the network can use it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use programs::{
    Error, println,
    web::{Answer, Server},
};

programs::program!(main);

fn main() -> Result<(), Error> {
    let mut server = Server::open(8080)?;
    println!("web: waiting for visits on port 8080");
    let mut count = 0;
    loop {
        // It attends to the visits, for a second at most. After it, the program could do something
        // else, such as reading a sensor.
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page(format!(
                "<!DOCTYPE html>\
                <title>ZeroOS</title>\
                <h1>The count is {count}</h1>\
                <form method=post action=/add><button>Add one</button></form>"
            )),
            // The button. Then the browser goes back to the page.
            ("POST", "/add") => {
                count += 1;
                Answer::see("/")
            }
            _ => Answer::not_found(),
        })?;
    }
}
