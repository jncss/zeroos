//! Writes the list of authorities that the programs trust, from the certificates of this computer:
//! "make authorities". Each system keeps them up to date, and they are usually those of Mozilla.

#![allow(dead_code)]

extern crate alloc;

#[path = "../programs/src/calendar.rs"]
mod calendar;
#[path = "../programs/src/tls"]
mod tls {
    pub mod authorities;
    pub mod certificate;
    #[path = "../../../src/crypto.rs"]
    pub mod crypto;
    pub mod der;
    pub mod hash;
    pub mod number;
    pub mod signature;
}

use std::{collections::BTreeSet, env, fs, time::SystemTime};
use tls::{
    authorities::decode,
    certificate::Certificate,
    der::{IDENTIFIER, Reader, SEQUENCE},
    signature::PublicKey,
};

fn encode(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for part in data.chunks(3) {
        let mut bytes = [0; 4];
        bytes[1..=part.len()].copy_from_slice(part);
        let bits = u32::from_be_bytes(bytes);
        for i in 0..=part.len() {
            text.push(DIGITS[(bits >> (18 - 6 * i) & 63) as usize].into());
        }
    }
    text
}

/// What people call it: its common name, or else its unit or its organization.
fn title(subject: &[u8]) -> Option<String> {
    let mut best = None;
    let mut parts = Reader(subject).enter(SEQUENCE)?;
    while !parts.is_empty() {
        let mut part = parts.enter(0x31)?.enter(SEQUENCE)?;
        let place = match part.read(IDENTIFIER)? {
            b"\x55\x04\x03" => 3,
            b"\x55\x04\x0B" => 2,
            b"\x55\x04\x0A" => 1,
            _ => continue,
        };
        let text = String::from_utf8_lossy(part.next()?.1).into_owned();
        best = best.max(Some((place, text)));
    }
    Some(best?.1)
}

fn main() {
    let path = env::args()
        .nth(1)
        .expect("which file has the certificates?");
    let text = fs::read_to_string(&path).expect("the certificates cannot be read");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut list = BTreeSet::new();
    for block in text.split("-----BEGIN CERTIFICATE-----").skip(1) {
        let block = block.split("-----END").next().unwrap();
        let data = decode(&block.split_whitespace().collect::<String>()).expect("wrong Base64");
        let Some(certificate) = Certificate::read(&data) else {
            eprintln!("one is skipped: it cannot be read");
            continue;
        };
        let title = title(certificate.subject).unwrap_or_default();
        if certificate.valid[1] < now {
            eprintln!("{title} is skipped: it has expired");
        } else if PublicKey::read(certificate.key).is_none() {
            eprintln!("{title} is skipped: its key is of another kind");
        } else {
            let line = format!(
                "{} {}",
                encode(certificate.subject),
                encode(certificate.key)
            );
            list.insert((title.replace(char::is_control, " "), line));
        }
    }
    assert!(!list.is_empty(), "there are no certificates in {path}");
    println!("# Made by \"make authorities\": do not change it by hand.");
    for (title, line) in list {
        println!("# {title}\n{line}");
    }
}
