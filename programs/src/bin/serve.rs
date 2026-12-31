//! Web server: anyone on the network can see its page, on port 8080 or on the one given as an
//! argument.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use programs::{
    Error, file,
    net::{Connection, Listener},
    println, process, sleep_ms, uptime_ms,
};

programs::program!(main);

/// Visitors attended to at the same time, so that a slow one does not hold up the others.
const MAX_VISITORS: usize = 8;
const MAX_VISIT_MS: u64 = 10_000;
const MAX_REQUEST: usize = 4 << 10;

struct Visitor {
    connection: Connection,
    request: Vec<u8>,
    since: u64,
}

fn main() {
    let port = process::arguments().trim().parse().unwrap_or(8080);
    if let Err(error) = serve(port) {
        println!("serve: port {port}: {error}");
        programs::exit(1);
    }
}

fn serve(port: u16) -> Result<(), Error> {
    let listener = Listener::open(port)?;
    println!("serve: waiting for visits on port {port}");
    let mut visitors = Vec::new();
    let mut visits = 0;
    loop {
        // The more there is to do, the less it waits for somebody else.
        let wait_ms = if visitors.is_empty() { 1000 } else { 10 };
        if visitors.len() == MAX_VISITORS {
            sleep_ms(wait_ms);
        } else if let Some(mut connection) = listener.accept_within(wait_ms)? {
            connection.timeout_ms = 0;
            visitors.push(Visitor {
                connection,
                request: Vec::new(),
                since: uptime_ms(),
            });
        }
        visitors.retain_mut(|visitor| visitor.attend(&mut visits));
    }
}

impl Visitor {
    /// Returns `false` if the visit is over.
    fn attend(&mut self, visits: &mut u32) -> bool {
        let mut buffer = [0; 1024];
        match self.connection.receive(&mut buffer) {
            Ok(count) if count > 0 => self.request.extend(&buffer[..count]),
            Err(Error::Timeout) => return uptime_ms() - self.since < MAX_VISIT_MS,
            _ => return false,
        }
        if !self.request.windows(4).any(|end| end == b"\r\n\r\n") {
            return self.request.len() < MAX_REQUEST;
        }
        let answer = match self.request.starts_with(b"GET / ") {
            true => {
                *visits += 1;
                // Only the first one: otherwise, anyone could fill the log.
                if *visits == 1
                    && let Ok((address, _)) = self.connection.remote()
                {
                    println!("serve: first visit, from {address}");
                }
                answer("200 OK", "html", &page(*visits))
            }
            false => answer("404 Not Found", "plain", "not found\n"),
        };
        // If it is lost, so be it.
        let _ = self.connection.send(answer.as_bytes());
        false
    }
}

fn answer(status: &str, kind: &str, content: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/{kind}; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {content}",
        content.len()
    )
}

fn page(visits: u32) -> String {
    let mut programs = String::new();
    for entry in file::list("/programs").unwrap_or_default() {
        programs += &format!("<li>{} ({} KB)\n", entry.name, entry.size >> 10);
    }
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <meta charset=\"utf-8\">\n\
         <title>A program of zeroos</title>\n\
         <h1>Hello from a program</h1>\n\
         <p>Visit {visits}. The board has been running for {} seconds.\n\
         <p>Programs on the card:\n\
         <ul>\n{programs}</ul>\n\
         </html>\n",
        uptime_ms() / 1000
    )
}
