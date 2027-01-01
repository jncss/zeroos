//! Tests of the parts of the library of the programs that do not need the board, on the computer:
//! "make test".
//!
//! They are its files, as they are. The connections are those of the computer, to servers that are
//! made up here, and the clock can be moved forward.

#![allow(dead_code)]

extern crate alloc;

#[path = "../programs/src/abi.rs"]
mod abi;
#[path = "../programs/src/base64.rs"]
mod base64;
#[path = "../programs/src/calendar.rs"]
mod calendar;
#[allow(unused_imports)]
#[path = "../programs/src/crypto/mod.rs"]
mod crypto;
#[path = "library/crypto.rs"]
mod crypto_tests;
#[path = "../programs/src/db/mod.rs"]
mod db;
#[path = "library/db.rs"]
mod db_tests;
#[path = "../programs/src/http.rs"]
mod http;
#[path = "library/manage.rs"]
mod manage_tests;
#[path = "../programs/src/mqtt.rs"]
mod mqtt;
#[path = "../programs/src/server.rs"]
mod server;
#[path = "library/servers.rs"]
mod server_tests;
#[path = "library/structure.rs"]
mod structure_tests;
#[path = "library/tables.rs"]
mod table_tests;
#[path = "../programs/src/tls/mod.rs"]
mod tls;
#[path = "library/tls_server.rs"]
mod tls_server_tests;
#[path = "library/tls.rs"]
mod tls_tests;
#[path = "../programs/src/web.rs"]
mod web;
#[path = "library/web.rs"]
mod web_tests;

use abi::Error;
use db_tests::file;
use mqtt::{Client, Message, Options};
use std::{
    cell::Cell,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::OnceLock,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

thread_local! {
    static SKIPPED: Cell<u64> = const { Cell::new(0) };
}

fn uptime_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + SKIPPED.get()
}

/// As if the program had been doing something else.
fn skip(ms: u64) {
    SKIPPED.set(SKIPPED.get() + ms);
}

mod time {
    #[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
    pub struct Time {
        pub unix_ms: u64,
    }

    impl Time {
        pub fn wait(_timeout_ms: u32) -> Result<Self, super::Error> {
            let unix_ms = super::tls_tests::NOW * 1000;
            Ok(Self { unix_ms })
        }
    }
}

mod random {
    /// The tests choose theirs.
    pub fn bytes<const N: usize>() -> Result<[u8; N], super::Error> {
        Err(super::Error::Timeout)
    }
}

/// The network of the library, with that of the computer.
mod net {
    use super::*;
    pub use std::net::Ipv4Addr;
    use std::{net::SocketAddr, os::fd::AsRawFd};

    /// As the system wants it: which one, what is wanted and what can be done.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Watch {
        file: i32,
        wanted: i16,
        ready: i16,
    }

    pub struct Ready {
        pub receive: bool,
        pub send: bool,
    }

    const RECEIVE: i16 = 1;
    const SEND: i16 = 4;
    /// Errors, and connections that are over.
    const OVER: i16 = 8 | 16;

    unsafe extern "C" {
        fn poll(list: *mut Watch, count: usize, timeout_ms: i32) -> i32;
    }

    impl Watch {
        fn new(file: &impl AsRawFd, wanted: i16) -> Self {
            let file = file.as_raw_fd();
            Self {
                file,
                wanted,
                ready: 0,
            }
        }

        pub fn accept(listener: &Listener) -> Self {
            Self::new(&listener.0, RECEIVE)
        }

        pub fn receive(connection: &Connection) -> Self {
            Self::new(&connection.stream, RECEIVE)
        }

        pub fn send(connection: &Connection) -> Self {
            Self::new(&connection.stream, SEND)
        }

        pub fn both(connection: &Connection) -> Self {
            Self::new(&connection.stream, RECEIVE | SEND)
        }
    }

    pub fn wait_any(watches: &[Watch], timeout_ms: u32) -> Result<Vec<Ready>, Error> {
        WAITS.set(WAITS.get() + 1);
        let mut list = watches.to_vec();
        // SAFETY: the list is there, with that size, until it returns.
        unsafe { poll(list.as_mut_ptr(), list.len(), timeout_ms as i32) };
        let can =
            |watch: &Watch, what| watch.wanted & what != 0 && watch.ready & (what | OVER) != 0;
        let ready = list.iter().map(|watch| Ready {
            receive: can(watch, RECEIVE),
            send: can(watch, SEND),
        });
        Ok(ready.collect())
    }

    /// Instead of the port that it is asked for, it opens any.
    pub struct Listener(TcpListener);

    thread_local! {
        pub static LAST_PORT: Cell<u16> = const { Cell::new(0) };
        /// How many times this test has called `wait_any`.
        pub static WAITS: Cell<usize> = const { Cell::new(0) };
    }

    impl Listener {
        pub fn open(_port: u16) -> Result<Self, Error> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            LAST_PORT.set(listener.local_addr().unwrap().port());
            Ok(Self(listener))
        }

        pub fn accept_within(&self, timeout_ms: u32) -> Result<Option<Connection>, Error> {
            if !wait_any(&[Watch::accept(self)], timeout_ms)?[0].receive {
                return Ok(None);
            }
            let (stream, _) = self.0.accept().unwrap();
            let timeout_ms = 30_000;
            Ok(Some(Connection { stream, timeout_ms }))
        }
    }

    pub struct Connection {
        stream: TcpStream,
        pub timeout_ms: u32,
    }

    impl Connection {
        pub fn open(server: &str, port: u16) -> Result<Self, Error> {
            let stream = TcpStream::connect((server, port)).map_err(|_| Error::Refused)?;
            Ok(Self {
                stream,
                timeout_ms: 30_000,
            })
        }

        pub fn remote(&self) -> Result<(Ipv4Addr, u16), Error> {
            match self.stream.peer_addr() {
                Ok(SocketAddr::V4(address)) => Ok((*address.ip(), address.port())),
                _ => Err(Error::Lost),
            }
        }

        pub fn send_some(&mut self, data: &[u8]) -> Result<usize, Error> {
            self.stream.set_nonblocking(true).unwrap();
            let result = self.stream.write(data);
            self.stream.set_nonblocking(false).unwrap();
            match result {
                Ok(count) => Ok(count),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
                Err(_) => Err(Error::Lost),
            }
        }

        pub fn send(&mut self, data: &[u8]) -> Result<(), Error> {
            self.stream.write_all(data).map_err(|_| Error::Lost)
        }

        pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
            use std::io::ErrorKind::{TimedOut, WouldBlock};
            // For the computer, 0 would be to wait forever.
            let timeout = Duration::from_millis(self.timeout_ms.max(1).into());
            self.stream.set_read_timeout(Some(timeout)).unwrap();
            self.stream
                .read(buffer)
                .map_err(|error| match error.kind() {
                    TimedOut | WouldBlock => Error::Timeout,
                    _ => Error::Lost,
                })
        }
    }
}

/// The server's end of a connection.
struct Peer(TcpStream);

impl Peer {
    fn port(&self) -> String {
        self.0.local_addr().unwrap().port().to_string()
    }

    fn expect(&mut self, expected: &[u8]) {
        let mut received = vec![0; expected.len()];
        self.0.read_exact(&mut received).unwrap();
        assert_eq!(received, expected);
    }

    fn expect_end(&mut self) {
        assert_eq!(self.0.read(&mut [0]).unwrap(), 0);
    }

    fn send(&mut self, data: &[u8]) {
        self.0.write_all(data).unwrap();
    }
}

/// Starts a server for one connection. Returns its port.
fn serve(script: impl FnOnce(Peer) + Send + 'static) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        script(Peer(stream));
    });
    (port, server)
}

fn options(port: u16) -> Options<'static> {
    Options {
        port,
        ..Options::new("127.0.0.1", "lamp")
    }
}

const HELLO: &[u8] = b"\x10\x10\0\x04MQTT\x04\x02\0\x3C\0\x04lamp";
const WELCOME: &[u8] = b"\x20\x02\0\0";

fn message(topic: &str, content: &str) -> Option<Message> {
    Some(Message {
        topic: topic.into(),
        content: content.into(),
    })
}

#[test]
fn mqtt_sends_what_the_protocol_says() {
    let (port, server) = serve(|mut peer| {
        peer.expect(
            b"\x10\x2D\0\x04MQTT\x04\xE6\0\x3C\0\x04lamp\0\x06status\0\x07offline\0\x02me\0\x06secret",
        );
        peer.send(WELCOME);
        peer.expect(b"\x30\x0B\0\x05t/one21.5");
        peer.expect(b"\x31\x07\0\x05t/two");
        // Sizes of more than one byte.
        peer.expect(b"\x30\xCA\x01\0\x01t");
        peer.expect(&[b'x'; 199]);
        peer.expect(b"\xE0\0");
        peer.expect_end();
    });
    let mut client = Client::open(&Options {
        user: "me",
        password: "secret",
        farewell: Some(("status", "offline")),
        ..options(port)
    })
    .unwrap();
    client.publish("t/one", "21.5").unwrap();
    client.retain("t/two", "").unwrap();
    client.publish("t", [b'x'; 199]).unwrap();
    for topic in ["", "t/#", "+/t"] {
        assert_eq!(client.publish(topic, ""), Err(Error::Invalid));
    }
    client.close().unwrap();
    server.join().unwrap();
}

#[test]
fn mqtt_messages_arrive_whole_and_in_order() {
    let large = "x".repeat(70_000);
    let content = large.clone();
    let (port, server) = serve(move |mut peer| {
        peer.expect(HELLO);
        peer.send(WELCOME);
        peer.expect(b"\x82\x08\0\x01\0\x03t/#\0");
        // One that was kept can come before the answer.
        peer.send(b"\x31\x05\0\x03t/a\x90\x03\0\x01\0\x30\x06\0\x03t/b1");
        for byte in b"\x30\x06\0\x03t/c2" {
            peer.send(&[*byte]);
            thread::sleep(Duration::from_millis(5));
        }
        peer.send(b"\x30\xF5\xA2\x04\0\x03t/d");
        peer.send(content.as_bytes());
        peer.expect(b"\x82\x06\0\x02\0\x01u\0");
        peer.send(b"\x90\x03\0\x02\x80");
        peer.expect_end();
    });
    let mut client = Client::open(&options(port)).unwrap();
    client.subscribe("t/#").unwrap();
    assert_eq!(client.receive(5000), Ok(message("t/a", "")));
    assert_eq!(client.receive(5000), Ok(message("t/b", "1")));
    assert_eq!(client.receive(5000), Ok(message("t/c", "2")));
    assert_eq!(client.receive(5000), Ok(message("t/d", &large)));
    assert_eq!(client.receive(0), Ok(None));
    assert_eq!(client.subscribe("u"), Err(Error::Refused));
    drop(client);
    server.join().unwrap();
}

#[test]
fn mqtt_keeps_the_connection_alive() {
    let (port, server) = serve(|mut peer| {
        peer.expect(HELLO);
        peer.send(WELCOME);
        peer.expect(b"\xC0\0");
        peer.send(b"\xD0\0");
        peer.expect(b"\xC0\0");
        peer.expect_end();
    });
    let mut client = Client::open(&options(port)).unwrap();
    skip(29_000);
    assert_eq!(client.receive(0), Ok(None));
    skip(1_000);
    // Time for the answer to arrive.
    assert_eq!(client.receive(300), Ok(None));
    skip(29_000);
    assert_eq!(client.receive(0), Ok(None));
    skip(1_000);
    assert_eq!(client.receive(0), Ok(None));
    // The second time there is no answer.
    skip(9_000);
    assert_eq!(client.receive(0), Ok(None));
    skip(1_000);
    assert_eq!(client.receive(0), Err(Error::Lost));
    drop(client);
    server.join().unwrap();
}

#[test]
fn mqtt_servers_that_fail_give_an_error() {
    let answers: [(&[u8], Error); 5] = [
        // Wrong user or password.
        (b"\x20\x02\0\x05", Error::Refused),
        // It closes.
        (b"", Error::Lost),
        (b"\x20\x02", Error::Lost),
        // It is something else.
        (b"HTTP/1.1 400 Bad Request\r\n\r\n", Error::Lost),
        (b"\x20\xFF\xFF\xFF\xFF\x01", Error::Lost),
    ];
    for (answer, error) in answers {
        let (port, server) = serve(move |mut peer| {
            peer.expect(HELLO);
            peer.send(answer);
        });
        assert_eq!(
            Client::open(&options(port)).err(),
            Some(error),
            "{answer:?}"
        );
        server.join().unwrap();
    }
    let broken: [(&[u8], Error); 4] = [
        (b"\x30\0", Error::Lost),
        (b"\x30\x03\0\x05t", Error::Lost),
        // With confirmation.
        (b"\x32\x05\0\x01t\0\x01", Error::Lost),
        (b"\x30\xFF\xFF\xFF\x7F", Error::NoMemory),
    ];
    for (data, error) in broken {
        let (port, server) = serve(move |mut peer| {
            peer.expect(HELLO);
            peer.send(WELCOME);
            peer.send(data);
        });
        let mut client = Client::open(&options(port)).unwrap();
        assert_eq!(client.receive(5000), Err(error), "{data:?}");
        server.join().unwrap();
    }
    let alone = Options {
        password: "secret",
        ..options(1)
    };
    assert_eq!(Client::open(&alone).err(), Some(Error::Invalid));
}
