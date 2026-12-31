//! Internet time: finds a server and asks it for the time (SNTP, RFC 4330).
//!
//! It does not send or receive anything: the caller provides the time and the messages.

use crate::{
    dns::{self, Query},
    net,
};
use alloc::{string::String, vec, vec::Vec};
use core::{fmt, net::Ipv4Addr};

/// Used if no other one is chosen. They are volunteer servers from all over the world: the
/// name resolves to a few nearby ones.
pub const DEFAULT_SERVER: &str = "pool.ntp.org";
const PORT: u16 = 123;
const MESSAGE: usize = 48;
/// Version 4, from a client.
const REQUEST: u8 = 4 << 3 | 3;
const MODE_SERVER: u8 = 4;

const MAX_ATTEMPTS: u32 = 4;
const ANSWER_WAIT_MS: u64 = 3_000;
/// Wait between adjustments. The board's clock drifts a few seconds a day.
const ADJUST_WAIT_MS: u64 = 6 * 3_600_000;
const MIN_RETRY_MS: u64 = 60_000;
const MAX_RETRY_MS: u64 = 3_600_000;

/// Seconds between 1900, where this protocol starts counting, and 1970.
const FROM_1900_TO_1970: u64 = 2_208_988_800;

/// Datagram to send.
pub struct Request {
    pub source_port: u16,
    pub destination: (Ipv4Addr, u16),
    pub content: Vec<u8>,
}

/// Received datagram.
pub struct Reply<'a> {
    pub source: (Ipv4Addr, u16),
    pub destination_port: u16,
    pub content: &'a [u8],
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The address of the server with this name has been found.
    Server(String, Ipv4Addr),
    /// Milliseconds from 1970 until the board was started.
    BootTime(u64),
    Failed(Failure),
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// There is nobody to ask for names.
    NoNameServer,
    NamesSilent(Ipv4Addr),
    NameNotFound(String),
    NamesRefused(Ipv4Addr, u8),
    TimeSilent(Ipv4Addr),
    TimeRefused(Ipv4Addr),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failure::NoNameServer => write!(f, "there is no name server (DNS)"),
            Failure::NamesSilent(server) => {
                write!(f, "name server {server} does not answer")
            }
            Failure::NameNotFound(name) => write!(f, "{name} was not found"),
            Failure::NamesRefused(server, code) => {
                write!(f, "name server {server} cannot tell (code {code})")
            }
            Failure::TimeSilent(server) => {
                write!(f, "time server {server} does not answer")
            }
            Failure::TimeRefused(server) => {
                write!(f, "time server {server} cannot give it now")
            }
        }
    }
}

enum State {
    Idle,
    /// Looking up the address of the server.
    Naming {
        name_server: Ipv4Addr,
        port: u16,
        query: Query,
    },
    /// Asking it for the time.
    Asking {
        server: Ipv4Addr,
        port: u16,
        /// Random number that the reply must return.
        nonce: [u8; 8],
        sent_at: u64,
    },
}

impl State {
    fn asking(server: Ipv4Addr) -> Self {
        State::Asking {
            server,
            port: 0,
            nonce: [0; 8],
            sent_at: 0,
        }
    }
}

pub struct Client {
    /// Name or address of the time server.
    server: String,
    name_server: Option<Ipv4Addr>,
    random: fn() -> u64,
    state: State,
    /// Messages sent in this state, and when the next one is due.
    attempts: u32,
    next: u64,
    /// Wait after the next failure.
    retry_wait: u64,
}

impl Client {
    pub fn new(server: String, name_server: Option<Ipv4Addr>, random: fn() -> u64) -> Self {
        Self {
            server,
            name_server,
            random,
            state: State::Idle,
            attempts: 0,
            next: 0,
            retry_wait: MIN_RETRY_MS,
        }
    }

    /// When `poll` must be called again.
    pub fn deadline(&self) -> u64 {
        self.next
    }

    /// Message due at time `now`, or an error if there are no attempts left.
    pub fn poll(&mut self, now: u64) -> Option<Result<Request, Failure>> {
        if now < self.next {
            return None;
        }
        if self.attempts == MAX_ATTEMPTS {
            let failure = match self.state {
                State::Idle => unreachable!(),
                State::Naming { name_server, .. } => Failure::NamesSilent(name_server),
                State::Asking { server, .. } => Failure::TimeSilent(server),
            };
            self.fail(now);
            return Some(Err(failure));
        }
        if let State::Idle = self.state {
            self.state = if let Ok(server) = self.server.parse() {
                State::asking(server)
            } else if let Some(name_server) = self.name_server {
                let number = (self.random)();
                State::Naming {
                    name_server,
                    port: net::random_port(number),
                    query: Query::new(self.server.clone(), (number >> 32) as u16),
                }
            } else {
                self.fail(now);
                return Some(Err(Failure::NoNameServer));
            };
        }
        self.attempts += 1;
        self.next = now + ANSWER_WAIT_MS;
        Some(Ok(match &mut self.state {
            State::Idle => unreachable!(),
            State::Naming {
                name_server,
                port,
                query,
            } => Request {
                source_port: *port,
                destination: (*name_server, dns::PORT),
                content: query.message(),
            },
            State::Asking {
                server,
                port,
                nonce,
                sent_at,
            } => {
                // Every attempt is different, to know how long the reply took.
                *nonce = (self.random)().to_be_bytes();
                *port = net::random_port((self.random)());
                *sent_at = now;
                let mut content = vec![0; MESSAGE];
                content[0] = REQUEST;
                content[40..].copy_from_slice(nonce);
                Request {
                    source_port: *port,
                    destination: (*server, PORT),
                    content,
                }
            }
        }))
    }

    /// Handles a datagram. Those that are not the expected reply are discarded.
    pub fn receive(&mut self, reply: &Reply, now: u64) -> Option<Outcome> {
        match &self.state {
            State::Naming {
                name_server,
                port,
                query,
            } if reply.source == (*name_server, dns::PORT) && reply.destination_port == *port => {
                let failure = match query.answer(reply.content)? {
                    Ok(server) if net::is_host(server) => {
                        self.state = State::asking(server);
                        (self.attempts, self.next) = (0, now);
                        return Some(Outcome::Server(self.server.clone(), server));
                    }
                    Ok(_) | Err(dns::Error::NotFound) => Failure::NameNotFound(self.server.clone()),
                    Err(dns::Error::Refused(code)) => Failure::NamesRefused(*name_server, code),
                };
                self.fail(now);
                Some(Outcome::Failed(failure))
            }
            State::Asking {
                server,
                port,
                nonce,
                sent_at,
            } if self.attempts > 0
                && reply.source == (*server, PORT)
                && reply.destination_port == *port =>
            {
                let server = *server;
                match read_time(reply.content, nonce, now - sent_at)? {
                    Some(time) => {
                        self.state = State::Idle;
                        (self.attempts, self.next) = (0, now + ADJUST_WAIT_MS);
                        self.retry_wait = MIN_RETRY_MS;
                        Some(Outcome::BootTime(time.saturating_sub(now)))
                    }
                    None => {
                        // It asks not to be insisted.
                        self.retry_wait = MAX_RETRY_MS;
                        self.fail(now);
                        Some(Outcome::Failed(Failure::TimeRefused(server)))
                    }
                }
            }
            _ => None,
        }
    }

    /// Gives up for a while, longer each time.
    fn fail(&mut self, now: u64) {
        self.state = State::Idle;
        (self.attempts, self.next) = (0, now + self.retry_wait);
        self.retry_wait = (self.retry_wait * 2).min(MAX_RETRY_MS);
    }
}

/// Milliseconds since 1970, if `message` is the reply to `nonce`, which took `elapsed` in
/// total. Returns `Some(None)` if the server says it does not know the time.
fn read_time(message: &[u8], nonce: &[u8; 8], elapsed: u64) -> Option<Option<u64>> {
    const NOT_SYNCHRONIZED: u8 = 3;
    let message = message.first_chunk::<MESSAGE>()?;
    if message[0] & 0b111 != MODE_SERVER || message[24..32] != *nonce {
        return None;
    }
    let distance = message[1]; // hops to a reference clock
    if message[0] >> 6 == NOT_SYNCHRONIZED || !(1..16).contains(&distance) {
        return Some(None);
    }
    let received = timestamp(message, 32)?;
    let answered = timestamp(message, 40)?;
    // Assume that both directions took the same time.
    let on_the_way = elapsed.saturating_sub(answered.saturating_sub(received));
    Some(Some(answered + on_the_way / 2))
}

/// Time found in `message`, in milliseconds since 1970.
fn timestamp(message: &[u8; MESSAGE], offset: usize) -> Option<u64> {
    let word = |i| u32::from_be_bytes([message[i], message[i + 1], message[i + 2], message[i + 3]]);
    let (seconds, fraction) = (word(offset), word(offset + 4));
    if seconds == 0 {
        return None;
    }
    // The counter wraps around in 2036: small numbers are already after that.
    let turn = if seconds < 1 << 31 { 1 << 32 } else { 0 };
    let seconds = (u64::from(seconds) + turn).checked_sub(FROM_1900_TO_1970)?;
    Some(seconds * 1000 + ((u64::from(fraction) * 1000) >> 32))
}
