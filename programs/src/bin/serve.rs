//! Web server: anyone on the network can see its page, on port 8080 or on the one given as an
//! argument.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{
    Error, file, println, process, uptime_ms,
    web::{Answer, Server},
};

programs::program!(main);

fn main() {
    let port = process::arguments().trim().parse().unwrap_or(8080);
    if let Err(error) = serve(port) {
        println!("serve: port {port}: {error}");
        programs::exit(1);
    }
}

fn serve(port: u16) -> Result<(), Error> {
    let mut server = Server::open(port)?;
    println!("serve: waiting for visits on port {port}");
    let mut visits = 0;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => {
                visits += 1;
                // Only the first one: otherwise, anyone could fill the log.
                if visits == 1 {
                    println!("serve: first visit, from {}", request.visitor);
                }
                Answer::page(page(visits))
            }
            _ => Answer::not_found(),
        })?;
    }
}

fn page(visits: u32) -> String {
    let mut programs = String::new();
    for entry in file::list("/programs").unwrap_or_default() {
        programs += &format!("<li>{} ({} KiB)\n", entry.name, (entry.size + 512) >> 10);
    }
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <meta charset=\"utf-8\">\n\
         <title>A program of ZeroOS</title>\n\
         <h1>Hello from a program</h1>\n\
         <p>Visit {visits}. The board has been running for {} seconds.\n\
         <p>Programs on the card:\n\
         <ul>\n{programs}</ul>\n\
         </html>\n",
        uptime_ms() / 1000
    )
}
