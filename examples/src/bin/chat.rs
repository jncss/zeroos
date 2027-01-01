//! Chat, on port 8082: what one writes, all the others get. To try it, several people can run
//! `nc zeroos.local 8082`, on other computers or in other windows.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{collections::BTreeMap, format, vec::Vec};
use programs::{
    Error, println,
    server::{Client, Event, Server},
};

programs::program!(main);

const MAX_LINE: usize = 1000;

fn main() -> Result<(), Error> {
    let mut server = Server::open(8082)?;
    println!("Waiting for people on port 8082");
    // What each one has written since the last whole line.
    let mut lines: BTreeMap<Client, Vec<u8>> = BTreeMap::new();
    loop {
        // It waits until somebody arrives, writes or leaves. Nobody has to wait for the others.
        let Some(event) = server.next(60_000)? else {
            continue;
        };
        match event {
            Event::Connected(client) => {
                lines.insert(client, Vec::new());
                server.send(client, "Hello! What you write goes to the others.\n");
                println!("{} here now", lines.len());
            }
            Event::Received(client, data) => {
                let Some(line) = lines.get_mut(&client) else {
                    continue;
                };
                // It may be a part of a line, or several of them.
                line.extend(data);
                while let Some(end) = line.iter().position(|&byte| byte == b'\n') {
                    let text: Vec<u8> = line.drain(..=end).collect();
                    for other in server.clients() {
                        if other != client {
                            server.send(other, &text);
                        }
                    }
                }
                if line.len() > MAX_LINE {
                    server.send(client, format!("No more than {MAX_LINE} letters\n"));
                    server.disconnect(client);
                    lines.remove(&client);
                }
            }
            Event::Left(client) => {
                lines.remove(&client);
                println!("{} here now", lines.len());
            }
        }
    }
}
