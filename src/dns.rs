//! Internet names: asks for the address of a name (RFC 1035).

use alloc::{string::String, vec::Vec};
use core::net::Ipv4Addr;

pub const PORT: u16 = 53;

const HEADER: usize = 12;
const FLAG_RESPONSE: u8 = 1 << 7;
/// Ask the server to find the answer if it does not know it.
const FLAG_RECURSE: u8 = 1 << 0;
const NAME_NOT_FOUND: u8 = 3;
const KIND_ADDRESS: u16 = 1;
const CLASS_INTERNET: u16 = 1;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The name does not exist, or has no IPv4 address.
    NotFound,
    /// The server cannot answer, with this code.
    Refused(u8),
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

/// Query in progress.
pub struct Query {
    name: String,
    id: u16,
}

impl Query {
    /// `id` must be a random number: this makes it harder to forge the answer.
    pub fn new(name: String, id: u16) -> Self {
        Self { name, id }
    }

    /// Message to send to the server.
    pub fn message(&self) -> Vec<u8> {
        let mut message = Vec::new();
        message.extend(self.id.to_be_bytes());
        message.extend([FLAG_RECURSE, 0]);
        message.extend([0, 1, 0, 0, 0, 0, 0, 0]); // one question
        for label in self.name.split('.') {
            message.push(label.len() as u8);
            message.extend(label.as_bytes());
        }
        message.push(0);
        message.extend(KIND_ADDRESS.to_be_bytes());
        message.extend(CLASS_INTERNET.to_be_bytes());
        message
    }

    /// Parses an answer. Returns `None` if it is not for this query or is malformed.
    pub fn answer(&self, message: &[u8]) -> Option<Result<Ipv4Addr, Error>> {
        let header = message.first_chunk::<HEADER>()?;
        let question = self.message().split_off(HEADER);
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
        let mut rest = &message[HEADER + question.len()..];
        for _ in 0..u16::from_be_bytes([header[6], header[7]]) {
            rest = skip_name(rest)?;
            // Type, class, lifetime and size.
            let (record, content) = rest.split_first_chunk::<10>()?;
            let size = u16::from_be_bytes([record[8], record[9]]);
            let (content, next) = content.split_at_checked(size.into())?;
            rest = next;
            let is_address = record[..2] == KIND_ADDRESS.to_be_bytes()
                && record[2..4] == CLASS_INTERNET.to_be_bytes();
            if is_address && let Ok(address) = <[u8; 4]>::try_from(content) {
                return Some(Ok(address.into()));
            }
        }
        Some(Err(Error::NotFound))
    }
}

/// Returns what comes after a name.
fn skip_name(mut data: &[u8]) -> Option<&[u8]> {
    /// The two high bits mean that the rest of the name is elsewhere in the message.
    const POINTER: u8 = 0b1100_0000;
    loop {
        let (&size, rest) = data.split_first()?;
        match size {
            0 => return Some(rest),
            POINTER.. => return rest.get(1..),
            size => data = rest.get(size.into()..)?,
        }
    }
}
