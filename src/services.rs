//! What the devices of the local network say that they offer, such as printers, televisions or shared
//! folders (DNS-SD, RFC 6763). Everybody is asked at once, over multicast DNS, and answers little by
//! little: first which kinds of services there are, then which ones of each kind, and then where
//! each one is.
//!
//! It does not send or receive anything: the caller provides the time and the messages.

use crate::{
    dns::{
        CLASS_INTERNET, FLAG_RESPONSE, HEADER, KIND_ADDRESS, KIND_POINTER, KIND_SERVICE, KIND_TEXT,
        read_labels, skip_name,
    },
    mdns,
    net::Request,
};
use alloc::{string::String, vec::Vec};
use core::net::Ipv4Addr;

/// Parts of a name. They can have anything inside, also dots.
type Name = Vec<Vec<u8>>;

/// The answer to this name are the kinds that there are.
const KINDS: [&str; 4] = ["_services", "_dns-sd", "_udp", "local"];
/// Not everybody answers to that: the usual ones are also asked for by themselves.
const USUAL: [&str; 20] = [
    "_http",
    "_https",
    "_ipp",
    "_ipps",
    "_printer",
    "_pdl-datastream",
    "_uscan",
    "_airplay",
    "_raop",
    "_googlecast",
    "_spotify-connect",
    "_smb",
    "_afpovertcp",
    "_ssh",
    "_sftp-ssh",
    "_rfb",
    "_hap",
    "_mqtt",
    "_workstation",
    "_companion-link",
];

/// How long it waits for the answers each time that it asks.
const WAITS_MS: [u64; 5] = [700, 1_000, 1_000, 1_500, 1_500];
/// Somebody could make up as many as they wanted.
const MAX_KINDS: usize = 100;
const MAX_SERVICES: usize = 500;
const MAX_HOSTS: usize = 250;
/// It must fit in a frame.
const MAX_MESSAGE: usize = 1_400;
const MAX_MESSAGES: usize = 16;
/// The answer can be for whoever asks alone.
const UNICAST: u16 = 1 << 15;

/// A service, as its device tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    pub name: String,
    /// Such as `_ipp._tcp`.
    pub kind: String,
    /// Name of the device and port, if they are known.
    pub host: String,
    pub port: Option<u16>,
    pub address: Option<Ipv4Addr>,
    /// Details, such as `path=/index.html`.
    pub text: Vec<String>,
}

struct Found {
    name: Name,
    /// Device and port.
    place: Option<(Name, u16)>,
    text: Option<Vec<String>>,
}

pub struct Browser {
    pub ended_at: Option<u64>,
    /// Times that it has asked.
    round: usize,
    next: u64,
    kinds: Vec<Name>,
    found: Vec<Found>,
    hosts: Vec<(Name, Ipv4Addr)>,
}

impl Browser {
    pub fn new(now: u64) -> Self {
        let usual = USUAL.iter();
        Self {
            ended_at: None,
            round: 0,
            next: now,
            kinds: usual
                .map(|kind| name_of(&[*kind, "_tcp", "local"]))
                .collect(),
            found: Vec::new(),
            hosts: Vec::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.ended_at.is_none()
    }

    /// How much of it is done, from 0 to 100.
    pub fn progress(&self) -> usize {
        match self.is_running() {
            true => self.round.saturating_sub(1) * 100 / WAITS_MS.len(),
            false => 100,
        }
    }

    pub fn deadline(&self) -> u64 {
        match self.is_running() {
            true => self.next,
            false => u64::MAX,
        }
    }

    /// The messages due at time `now`.
    pub fn poll(&mut self, now: u64) -> Vec<Request> {
        if !self.is_running() || now < self.next {
            return Vec::new();
        }
        let Some(wait) = WAITS_MS.get(self.round) else {
            self.ended_at = Some(now);
            return Vec::new();
        };
        // What is sent to everybody gets lost easily on a Wi-Fi network, but not all devices can
        // answer in the other way.
        let class = match self.round % 2 {
            0 => CLASS_INTERNET | UNICAST,
            _ => CLASS_INTERNET,
        };
        self.round += 1;
        self.next = now + wait;
        let messages = self.questions(class);
        let messages = messages.into_iter().map(|content| Request {
            source_port: mdns::PORT,
            destination: (mdns::GROUP, mdns::PORT),
            content,
        });
        messages.collect()
    }

    /// Asks for everything that is not known yet.
    fn questions(&self, class: u16) -> Vec<Vec<u8>> {
        let all_kinds = name_of(&KINDS);
        let mut wanted = Vec::from([(&all_kinds, KIND_POINTER)]);
        wanted.extend(self.kinds.iter().map(|kind| (kind, KIND_POINTER)));
        for found in &self.found {
            match &found.place {
                None => wanted.push((&found.name, KIND_SERVICE)),
                Some((host, _)) if self.address(host).is_none() => {
                    if !wanted.contains(&(host, KIND_ADDRESS)) {
                        wanted.push((host, KIND_ADDRESS));
                    }
                }
                Some(_) => {}
            }
            if found.text.is_none() {
                wanted.push((&found.name, KIND_TEXT));
            }
        }

        let mut messages: Vec<Vec<u8>> = Vec::new();
        for (name, kind) in wanted {
            let mut question = Vec::new();
            for label in name {
                question.push(label.len() as u8);
                question.extend(label);
            }
            question.push(0);
            question.extend(kind.to_be_bytes());
            question.extend(class.to_be_bytes());
            let is_full = |message: &Vec<u8>| {
                message.len() + question.len() > MAX_MESSAGE || message[5] == u8::MAX
            };
            if messages.last().is_none_or(is_full) {
                if messages.len() == MAX_MESSAGES {
                    break;
                }
                messages.push(Vec::from([0; HEADER]));
            }
            if let Some(message) = messages.last_mut() {
                message[5] += 1;
                message.extend(question);
            }
        }
        messages
    }

    /// Handles a message sent by a device of the same network. What comes before something wrong is
    /// taken.
    pub fn receive(&mut self, message: &[u8]) {
        if self.is_running() {
            self.read(message);
        }
    }

    fn read(&mut self, message: &[u8]) -> Option<()> {
        let header = message.first_chunk::<HEADER>()?;
        if header[2] & FLAG_RESPONSE == 0 || header[3] & 0xF != 0 {
            return None;
        }
        let count = |at: usize| usize::from(u16::from_be_bytes([header[at], header[at + 1]]));
        let mut rest = &message[HEADER..];
        for _ in 0..count(4) {
            rest = skip_name(rest)?.get(4..)?;
        }
        for _ in 0..count(6) + count(8) + count(10) {
            let name = read_labels(message, rest)?;
            // Type, class, lifetime and size.
            let (record, content) = skip_name(rest)?.split_first_chunk::<10>()?;
            let number = |at: usize| u16::from_be_bytes([record[at], record[at + 1]]);
            let (content, next) = content.split_at_checked(number(8).into())?;
            rest = next;
            if number(2) & !mdns::REPLACE == CLASS_INTERNET {
                // With no life left, it is not there any more.
                let is_alive = record[4..8] != [0; 4];
                self.add(message, name, number(0), content, is_alive);
            }
        }
        Some(())
    }

    /// Takes a record, whose `content` is a part of `message`.
    fn add(
        &mut self,
        message: &[u8],
        name: Name,
        kind: u16,
        content: &[u8],
        is_alive: bool,
    ) -> Option<()> {
        match kind {
            KIND_POINTER => {
                let target = read_labels(message, content)?;
                if is_kind(&target) && is_alive && is_same(&name, &name_of(&KINDS)) {
                    self.add_kind(&target);
                } else if is_service(&target) {
                    match is_alive {
                        true => _ = self.service(&target)?,
                        false => self.found.retain(|found| !is_same(&found.name, &target)),
                    }
                }
            }
            KIND_SERVICE if is_service(&name) && is_alive => {
                let port = u16::from_be_bytes([*content.get(4)?, *content.get(5)?]);
                let host = read_labels(message, content.get(6..)?)?;
                self.service(&name)?.place = Some((host, port));
            }
            KIND_TEXT if is_service(&name) && is_alive => {
                let mut text = Vec::new();
                let mut rest = content;
                while let Some((&size, data)) = rest.split_first() {
                    let (part, next) = data.split_at_checked(size.into())?;
                    if !part.is_empty() {
                        text.push(String::from_utf8_lossy(part).into_owned());
                    }
                    rest = next;
                }
                self.service(&name)?.text = Some(text);
            }
            KIND_ADDRESS if is_alive => {
                let address = Ipv4Addr::from(<[u8; 4]>::try_from(content).ok()?);
                if self.address(&name).is_none() && self.hosts.len() < MAX_HOSTS {
                    self.hosts.push((name, address));
                }
            }
            _ => {}
        }
        Some(())
    }

    fn add_kind(&mut self, kind: &[Vec<u8>]) {
        let is_known = self.kinds.iter().any(|known| is_same(known, kind));
        if !is_known && self.kinds.len() < MAX_KINDS {
            self.kinds.push(kind.to_vec());
        }
    }

    /// The service with this name, which is added if it was not known. Returns `None` if there are
    /// too many.
    fn service(&mut self, name: &Name) -> Option<&mut Found> {
        let mut found = self.found.iter();
        let index = match found.position(|found| is_same(&found.name, name)) {
            Some(index) => index,
            None if self.found.len() == MAX_SERVICES => return None,
            None => {
                self.add_kind(&name[1..]);
                self.found.push(Found {
                    name: name.clone(),
                    place: None,
                    text: None,
                });
                self.found.len() - 1
            }
        };
        self.found.get_mut(index)
    }

    fn address(&self, host: &[Vec<u8>]) -> Option<Ipv4Addr> {
        let mut hosts = self.hosts.iter();
        let (_, address) = hosts.find(|(name, _)| is_same(name, host))?;
        Some(*address)
    }

    /// Those that have answered until now.
    pub fn services(&self) -> impl Iterator<Item = Service> {
        self.found.iter().map(|found| {
            let place = found.place.as_ref();
            Service {
                name: text_of(&found.name[..1]),
                kind: text_of(&found.name[1..3]),
                host: place.map(|(host, _)| text_of(host)).unwrap_or_default(),
                port: place.map(|&(_, port)| port),
                address: place.and_then(|(host, _)| self.address(host)),
                text: found.text.clone().unwrap_or_default(),
            }
        })
    }
}

fn name_of(labels: &[&str]) -> Name {
    labels.iter().map(|label| Vec::from(*label)).collect()
}

fn text_of(labels: &[Vec<u8>]) -> String {
    let mut text = String::new();
    for label in labels {
        if !text.is_empty() {
            text.push('.');
        }
        text += &String::from_utf8_lossy(label);
    }
    text
}

/// Names are not case-sensitive.
fn is_same(name: &[Vec<u8>], other: &[Vec<u8>]) -> bool {
    name.len() == other.len()
        && name
            .iter()
            .zip(other)
            .all(|(label, other)| label.eq_ignore_ascii_case(other))
}

/// Such as `_ipp._tcp.local`.
fn is_kind(name: &[Vec<u8>]) -> bool {
    let [kind, protocol, domain] = name else {
        return false;
    };
    let is = |label: &Vec<u8>, text: &str| label.eq_ignore_ascii_case(text.as_bytes());
    kind.starts_with(b"_") && (is(protocol, "_tcp") || is(protocol, "_udp")) && is(domain, "local")
}

/// Such as `Office printer._ipp._tcp.local`.
fn is_service(name: &[Vec<u8>]) -> bool {
    name.len() == 4 && is_kind(&name[1..])
}
