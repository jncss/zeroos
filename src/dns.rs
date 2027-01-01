//! Internet names: asks for the address of a name, or for anything else that is known about it
//! (RFC 1035).

use crate::{
    mdns,
    net::{self, Reply, Request},
};
use alloc::{format, string::String, vec::Vec};
use core::net::{Ipv4Addr, Ipv6Addr};

pub const PORT: u16 = 53;

const MAX_ATTEMPTS: u32 = 4;
const ANSWER_WAIT_MS: u64 = 3_000;
/// The same for the devices of the local network: they answer at once, or not at all.
const MAX_LOCAL_ATTEMPTS: u32 = 3;
const LOCAL_WAIT_MS: u64 = 1_000;

pub const HEADER: usize = 12;
pub const FLAG_RESPONSE: u8 = 1 << 7;
/// Ask the server to find the answer if it does not know it.
const FLAG_RECURSE: u8 = 1 << 0;
/// The answer did not fit.
const FLAG_PARTIAL: u8 = 1 << 1;
const NAME_NOT_FOUND: u8 = 3;
pub const CLASS_INTERNET: u16 = 1;

pub const KIND_ADDRESS: u16 = 1;
const KIND_SERVER: u16 = 2;
const KIND_ALIAS: u16 = 5;
const KIND_AUTHORITY: u16 = 6;
/// Name of an address: see `reverse_name`.
pub const KIND_POINTER: u16 = 12;
const KIND_MAIL: u16 = 15;
pub const KIND_TEXT: u16 = 16;
const KIND_ADDRESS_6: u16 = 28;
pub const KIND_SERVICE: u16 = 33;
/// What can be asked for, as everybody calls it.
const KINDS: [(&str, u16); 9] = [
    ("A", KIND_ADDRESS),
    ("AAAA", KIND_ADDRESS_6),
    ("CNAME", KIND_ALIAS),
    ("MX", KIND_MAIL),
    ("NS", KIND_SERVER),
    ("PTR", KIND_POINTER),
    ("SOA", KIND_AUTHORITY),
    ("SRV", KIND_SERVICE),
    ("TXT", KIND_TEXT),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    /// The name does not exist, or has no IPv4 address.
    NotFound,
    /// The server cannot answer, with this code.
    Refused(u8),
    /// The server does not answer.
    Silent,
}

/// Whether it can be the name of a server.
pub fn is_name(name: &str) -> bool {
    const MAX_NAME: usize = 253;
    let is_label = |label: &str| {
        (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    };
    // If it ends in a number, it is a wrong address.
    let is_number = |label: &str| label.bytes().all(|c| c.is_ascii_digit());
    name.len() <= MAX_NAME
        && name.split('.').all(is_label)
        && !name.rsplit('.').next().is_some_and(is_number)
}

/// Whether something can be asked about it. It is not always the name of a server: there are also
/// those such as `_dmarc.example.com`.
pub fn can_ask(name: &str) -> bool {
    const MAX_NAME: usize = 253;
    let is_label = |label: &str| {
        (1..=63).contains(&label.len()) && label.bytes().all(|c| c.is_ascii_graphic())
    };
    name.len() <= MAX_NAME && name.split('.').all(is_label)
}

/// Number of a kind of record, such as `MX`.
pub fn kind(name: &str) -> Option<u16> {
    let mut kinds = KINDS.iter();
    let found = kinds.find(|(other, _)| other.eq_ignore_ascii_case(name));
    found.map(|&(_, kind)| kind)
}

/// Where the name of an address is.
pub fn reverse_name(address: Ipv4Addr) -> String {
    let [a, b, c, d] = address.octets();
    format!("{d}.{c}.{b}.{a}.in-addr.arpa")
}

pub struct Question {
    /// `can_ask` must be true.
    pub name: String,
    pub kind: u16,
    /// Who it is asked to. With `mdns::PORT`, it is a device of the local network, or all of them if it
    /// is `mdns::GROUP`.
    pub server: (Ipv4Addr, u16),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub name: String,
    pub kind: &'static str,
    /// How many seconds it can be remembered for.
    pub lifetime: u32,
    pub value: String,
}

/// What a server knows about a name.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The first one.
    address: Option<Ipv4Addr>,
    /// Those of the kinds that are known.
    pub records: Vec<Record>,
    /// Whether there are more, which did not fit.
    pub is_partial: bool,
}

impl Answer {
    pub fn address(&self) -> Result<Ipv4Addr, Error> {
        let address = self.address.filter(|&address| net::is_host(address));
        address.ok_or(Error::NotFound)
    }
}

/// Asks a server about a name, as many times as needed.
pub struct Lookup {
    query: Query,
    server: (Ipv4Addr, u16),
    port: u16,
    /// Messages sent, and when the next one is due.
    attempts: u32,
    next: u64,
}

impl Lookup {
    /// For the address of a name. `is_name(&name)` must be true, and `number` random.
    pub fn new(name: String, server: Ipv4Addr, number: u64) -> Self {
        let question = Question {
            name,
            kind: KIND_ADDRESS,
            server: (server, PORT),
        };
        Self::ask(question, number)
    }

    pub fn ask(question: Question, number: u64) -> Self {
        Self {
            server: question.server,
            query: Query {
                // It is for the usual servers, which may have a lot to say about the rest.
                is_long: question.server.1 == PORT && question.kind != KIND_ADDRESS,
                name: question.name,
                kind: question.kind,
                id: (number >> 32) as u16,
            },
            port: net::random_port(number),
            attempts: 0,
            next: 0,
        }
    }

    pub fn server(&self) -> Ipv4Addr {
        self.server.0
    }

    fn is_local(&self) -> bool {
        self.server.1 == mdns::PORT
    }

    /// When `poll` must be called again.
    pub fn deadline(&self) -> u64 {
        self.next
    }

    /// Message due at time `now`, or `Error::Silent` if there are no attempts left.
    pub fn poll(&mut self, now: u64) -> Option<Result<Request, Error>> {
        if now < self.next {
            return None;
        }
        let (max_attempts, wait) = match self.is_local() {
            true => (MAX_LOCAL_ATTEMPTS, LOCAL_WAIT_MS),
            false => (MAX_ATTEMPTS, ANSWER_WAIT_MS),
        };
        if self.attempts == max_attempts {
            return Some(Err(Error::Silent));
        }
        self.attempts += 1;
        self.next = now + wait;
        Some(Ok(Request {
            source_port: self.port,
            destination: self.server,
            content: self.query.message(),
        }))
    }

    /// Handles a datagram, if it was asked for an address. Returns `None` if it is not the
    /// expected reply.
    pub fn receive(&self, reply: &Reply) -> Option<Result<Ipv4Addr, Error>> {
        let answer = self.answer(reply)?;
        Some(answer.and_then(|answer| answer.address()))
    }

    /// The same, with everything that the answer has.
    pub fn answer(&self, reply: &Reply) -> Option<Result<Answer, Error>> {
        let (server, port) = self.server;
        let is_expected = (reply.source.0 == server || server == mdns::GROUP)
            && reply.source.1 == port
            && reply.destination_port == self.port;
        if !is_expected {
            return None;
        }
        self.query.answer(reply.content)
    }
}

struct Query {
    name: String,
    kind: u16,
    /// Whether the answer can have more than 512 bytes.
    is_long: bool,
    /// It must be a random number: this makes it harder to forge the answer.
    id: u16,
}

impl Query {
    /// Message to send to the server.
    fn message(&self) -> Vec<u8> {
        /// What fits in a frame (RFC 6891): no name, kind 41, 1232 bytes and nothing else.
        const LONG_ANSWER: [u8; 11] = [0, 0, 41, 0x04, 0xD0, 0, 0, 0, 0, 0, 0];
        let mut message = Vec::new();
        message.extend(self.id.to_be_bytes());
        message.extend([FLAG_RECURSE, 0]);
        message.extend([0, 1, 0, 0, 0, 0, 0, self.is_long.into()]); // one question
        message.extend(self.question());
        if self.is_long {
            message.extend(LONG_ANSWER);
        }
        message
    }

    fn question(&self) -> Vec<u8> {
        let mut question = Vec::new();
        for label in self.name.split('.') {
            question.push(label.len() as u8);
            question.extend(label.as_bytes());
        }
        question.push(0);
        question.extend(self.kind.to_be_bytes());
        question.extend(CLASS_INTERNET.to_be_bytes());
        question
    }

    /// Parses an answer. Returns `None` if it is not for this query or is malformed.
    fn answer(&self, message: &[u8]) -> Option<Result<Answer, Error>> {
        let header = message.first_chunk::<HEADER>()?;
        let question = self.question();
        // The server repeats the question. Names are not case-sensitive.
        let repeated = message.get(HEADER..HEADER + question.len())?;
        let is_answer = header[..2] == self.id.to_be_bytes()
            && header[2] & FLAG_RESPONSE != 0
            && header[4..6] == [0, 1]
            && repeated.eq_ignore_ascii_case(&question);
        if !is_answer {
            return None;
        }
        match header[3] & 0xF {
            0 => {}
            NAME_NOT_FOUND => return Some(Err(Error::NotFound)),
            code => return Some(Err(Error::Refused(code))),
        }

        // If the name is an alias, the alias comes first and the addresses follow.
        let mut answer = Answer {
            address: None,
            records: Vec::new(),
            is_partial: header[2] & FLAG_PARTIAL != 0,
        };
        let mut rest = &message[HEADER + question.len()..];
        for _ in 0..u16::from_be_bytes([header[6], header[7]]) {
            let Some(next) = answer.add(message, rest) else {
                // What came before is good.
                if answer.address.is_none() && !answer.is_partial {
                    return None;
                }
                answer.is_partial = true;
                break;
            };
            rest = next;
        }
        Some(Ok(answer))
    }
}

impl Answer {
    /// Takes the record that `data` starts with, which is a part of `message`. Returns what comes
    /// after it, or `None` if it is malformed.
    fn add<'a>(&mut self, message: &[u8], data: &'a [u8]) -> Option<&'a [u8]> {
        let rest = skip_name(data)?;
        // Type, class, lifetime and size.
        let (record, content) = rest.split_first_chunk::<10>()?;
        let number = |at: usize| u16::from_be_bytes([record[at], record[at + 1]]);
        let (content, next) = content.split_at_checked(number(8).into())?;
        let kind = number(0);
        if number(2) & !mdns::REPLACE != CLASS_INTERNET {
            return Some(next);
        }
        if kind == KIND_ADDRESS
            && self.address.is_none()
            && let Ok(address) = <[u8; 4]>::try_from(content)
        {
            self.address = Some(address.into());
        }
        let known = KINDS.iter().find(|&&(_, other)| other == kind);
        if let Some(&(name, _)) = known
            && let Some(value) = describe(kind, message, content)
        {
            self.records.push(Record {
                name: read_name(message, data)?,
                kind: name,
                lifetime: u32::from_be_bytes([record[4], record[5], record[6], record[7]]),
                value,
            });
        }
        Some(next)
    }
}

/// Writes the content of a record, as the usual tools do.
fn describe(kind: u16, message: &[u8], content: &[u8]) -> Option<String> {
    let number = |at: usize| {
        Some(u16::from_be_bytes([
            *content.get(at)?,
            *content.get(at + 1)?,
        ]))
    };
    let name = |at: usize| read_name(message, content.get(at..)?);
    Some(match kind {
        KIND_ADDRESS => format!("{}", Ipv4Addr::from(<[u8; 4]>::try_from(content).ok()?)),
        KIND_ADDRESS_6 => format!("{}", Ipv6Addr::from(<[u8; 16]>::try_from(content).ok()?)),
        KIND_MAIL => format!("{} {}", number(0)?, name(2)?),
        KIND_SERVICE => {
            let (priority, weight, port) = (number(0)?, number(2)?, number(4)?);
            format!("{priority} {weight} {port} {}", name(6)?)
        }
        KIND_TEXT => {
            let mut text = Vec::new();
            let mut rest = content;
            while let Some((&size, data)) = rest.split_first() {
                let (part, next) = data.split_at_checked(size.into())?;
                text.extend(part);
                rest = next;
            }
            String::from_utf8_lossy(&text).into_owned()
        }
        KIND_AUTHORITY => {
            let rest = skip_name(skip_name(content)?)?;
            let person = read_name(message, skip_name(content)?)?;
            let serial = u32::from_be_bytes(*rest.first_chunk()?);
            format!("{} {person} {serial}", name(0)?)
        }
        _ => name(0)?,
    })
}

/// Reads the name that `data` starts with, which is a part of `message`.
fn read_name(message: &[u8], data: &[u8]) -> Option<String> {
    let labels = read_labels(message, data)?;
    let labels = labels.iter().map(|label| String::from_utf8_lossy(label));
    Some(labels.collect::<Vec<_>>().join("."))
}

/// The same, with its parts.
pub fn read_labels<'a>(message: &'a [u8], mut data: &'a [u8]) -> Option<Vec<Vec<u8>>> {
    const MAX_LABELS: usize = 128;
    let mut labels = Vec::new();
    // Those that lead to themselves would never end.
    for _ in 0..MAX_LABELS {
        let (&size, rest) = data.split_first()?;
        match size {
            0 => return Some(labels),
            POINTER.. => {
                let place = u16::from_be_bytes([size & !POINTER, *rest.first()?]);
                data = message.get(place.into()..)?;
            }
            size => {
                let (label, next) = rest.split_at_checked(size.into())?;
                labels.push(label.to_vec());
                data = next;
            }
        }
    }
    None
}

/// The two high bits mean that the rest of the name is elsewhere in the message.
const POINTER: u8 = 0b1100_0000;

/// Returns what comes after a name.
pub fn skip_name(mut data: &[u8]) -> Option<&[u8]> {
    loop {
        let (&size, rest) = data.split_first()?;
        match size {
            0 => return Some(rest),
            POINTER.. => return rest.get(1..),
            size => data = rest.get(size.into()..)?,
        }
    }
}
