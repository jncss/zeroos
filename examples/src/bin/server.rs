//! Waits for connections on port 8081, and sends back whatever arrives. To try it from a computer,
//! with the address of the board: "nc 192.168.1.42 8081".
//!
//! For web pages there is something easier: see "web".

#![no_std]
#![no_main]

use programs::{
    Error,
    net::{Connection, Listener},
    println,
};

programs::program!(main);

fn main() -> Result<(), Error> {
    let listener = Listener::open(8081)?;
    println!("server: waiting for connections on port 8081");
    loop {
        // One at a time: the others wait for their turn.
        let connection = listener.accept()?;
        // If one fails, or says nothing for 30 seconds, the server goes on with the next one.
        let _ = repeat(connection);
    }
}

fn repeat(mut connection: Connection) -> Result<(), Error> {
    connection.send(b"Hello! I repeat everything.\n")?;
    let mut buffer = [0; 512];
    loop {
        // It waits until something arrives. 0 means that the other end has finished.
        let count = connection.receive(&mut buffer)?;
        if count == 0 {
            return Ok(());
        }
        connection.send(&buffer[..count])?;
    }
}
