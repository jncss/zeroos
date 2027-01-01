//! Name of the board on the local network, such as `zeroos.local`: multicast DNS (RFC 6762).
//!
//! There is no server: whoever looks for a name asks everybody, and the device that has it
//! answers. Before using a name, the board asks whether somebody already has it. If so, it adds a
//! number: `zeroos-2.local`. The programs can ask for other names, which do not change: if somebody has
//! one, the board waits for it.
//!
//! It does not send or receive anything: the caller provides the time and the messages.

use crate::net::{Reply, Request};
use alloc::{format, string::String, vec::Vec};
use core::{mem, net::Ipv4Addr};

pub const PORT: u16 = 5353;
/// Everybody who takes part in this.
pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
pub const DEFAULT_NAME: &str = "zeroos";
/// What the names end in.
pub const DOMAIN: &str = ".local";

/// Times it asks whether somebody has the name, and wait after each one.
const PROBES: u32 = 3;
const PROBE_WAIT_MS: u64 = 250;
/// If somebody else is asking for the same name at the same time, and goes first.
const TIE_WAIT_MS: u64 = 1_000;
/// After so many names already taken, it stops trying them in a hurry.
const HURRIED_NAMES: u32 = 10;
const TAKEN_WAIT_MS: u64 = 5_000;
/// Until it tries again one that cannot be changed.
const RETRY_WAIT_MS: u64 = 60_000;
/// Times it tells everybody that it has the name.
const ANNOUNCEMENTS: u32 = 2;
const ANNOUNCEMENT_WAIT_MS: u64 = 1_000;
/// Everybody hears the answers: there is no need to repeat them sooner.
const REPEAT_WAIT_MS: u64 = 1_000;
/// Until then, everybody remembers the last answer, and whoever wants it can have it alone.
const FRESH_MS: u64 = LIFETIME_S as u64 * 1000 / 4;

/// How long the others may remember the address.
const LIFETIME_S: u32 = 120;
/// The same, for the programs that do not know that this is not the usual DNS.
const PLAIN_LIFETIME_S: u32 = 10;

const MAX_LABEL: usize = 63;
const HEADER: usize = 12;
const FLAG_RESPONSE: u8 = 1 << 7;
const FLAG_AUTHORITY: u8 = 1 << 2;
/// Kind of query, which normally is 0.
const OPERATION: u8 = 0b0111_1000;

const KIND_ADDRESS: u16 = 1;
/// Tells which other kinds of records there are for a name.
const KIND_KNOWN: u16 = 47;
const KIND_ANY: u16 = 255;
const CLASS_INTERNET: u16 = 1;
const CLASS_ANY: u16 = 255;
/// With the class: in a question, that the answer can be for whoever asks alone; in a record,
/// that it replaces the ones known.
const UNICAST: u16 = 1 << 15;
pub const REPLACE: u16 = 1 << 15;

/// Whether it can be the name of the board, without `DOMAIN`.
pub fn is_name(name: &str) -> bool {
    crate::dns::is_name(name)
        && !name.contains('.')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// Something that has happened, to be shown.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The board can now be reached by this name.
    Named(String),
    /// This device already has the name. The second name will be tried, which is the same one if it cannot
    /// be changed.
    Taken(String, Ipv4Addr, String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Asking whether somebody has the name. Holds the times it has asked.
    Probing(u32),
    /// The name is ours. Holds the times everybody has been told.
    Owned(u32),
}

/// Answers whoever asks for the name of the board, while it has an address.
pub struct Responder {
    /// The one in the settings, without `DOMAIN`.
    wanted: String,
    can_change: bool,
    /// The first one is `wanted`, the second one ends in 2, and so on.
    number: u32,
    /// The current one, as it is written in the messages.
    encoded: Vec<u8>,
    address: Ipv4Addr,
    state: State,
    next: u64,
    /// When everybody was last told the address.
    told_at: Option<u64>,
    has_shown_name: bool,
    has_told_taken: bool,
    event: Option<Event>,
}

impl Responder {
    /// `is_name(&name)` must be true. With `can_change`, it will be another one if somebody has it.
    pub fn new(name: String, address: Ipv4Addr, can_change: bool) -> Self {
        let mut responder = Self {
            wanted: name,
            can_change,
            number: 1,
            encoded: Vec::new(),
            address,
            state: State::Probing(0),
            next: 0,
            told_at: None,
            has_shown_name: false,
            has_told_taken: false,
            event: None,
        };
        responder.encoded = encode(&responder.label());
        responder
    }

    /// Name of the board, once it is known that nobody else has it.
    pub fn name(&self) -> Option<String> {
        matches!(self.state, State::Owned(_)).then(|| self.full_name())
    }

    /// Message that tells everybody to forget the name, if it was ours.
    pub fn farewell(&self) -> Option<Request> {
        matches!(self.state, State::Owned(1..)).then(|| {
            let mut message = Writer::new(0, FLAG_RESPONSE | FLAG_AUTHORITY);
            message.section(ANSWERS, &[self.address_record(0, REPLACE)]);
            tell(message.content)
        })
    }

    fn full_name(&self) -> String {
        format!("{}{DOMAIN}", self.label())
    }

    /// The name without `DOMAIN`.
    fn label(&self) -> String {
        if self.number == 1 {
            return self.wanted.clone();
        }
        let end = format!("-{}", self.number);
        let size = self.wanted.len().min(MAX_LABEL - end.len());
        format!("{}{end}", &self.wanted[..size])
    }

    pub fn take_event(&mut self) -> Option<Event> {
        self.event.take()
    }

    /// When `poll` must be called again.
    pub fn deadline(&self) -> u64 {
        self.next
    }

    /// Message due at time `now`, if there is any.
    pub fn poll(&mut self, now: u64) -> Option<Request> {
        if now < self.next {
            return None;
        }
        if self.state == State::Probing(PROBES) {
            // Nobody has complained.
            self.state = State::Owned(0);
            self.has_told_taken = false;
            if !mem::replace(&mut self.has_shown_name, true) {
                self.event = Some(Event::Named(self.full_name()));
            }
        }
        match self.state {
            State::Probing(sent) => {
                self.state = State::Probing(sent + 1);
                self.next = now + PROBE_WAIT_MS;
                Some(tell(self.probe()))
            }
            State::Owned(told) if told < ANNOUNCEMENTS => {
                self.state = State::Owned(told + 1);
                self.next = match told + 1 {
                    ANNOUNCEMENTS => u64::MAX,
                    _ => now + ANNOUNCEMENT_WAIT_MS,
                };
                self.told_at = Some(now);
                let mut message = Writer::new(0, FLAG_RESPONSE | FLAG_AUTHORITY);
                message.section(ANSWERS, &[self.address_record(LIFETIME_S, REPLACE)]);
                message.section(ADDITIONAL, &[self.known_record(LIFETIME_S, REPLACE)]);
                Some(tell(message.content))
            }
            State::Owned(_) => {
                self.next = u64::MAX;
                None
            }
        }
    }

    /// Handles a message sent to `PORT` by a device of the same network, and returns the answer.
    pub fn receive(&mut self, message: &Reply, now: u64) -> Option<Request> {
        let parsed = Message::parse(message.content, &self.encoded)?;
        if parsed.is_response {
            // The answers for others come from other ports.
            if message.source.1 == PORT {
                self.receive_response(&parsed, message.source.0, now);
            }
            return None;
        }
        match self.state {
            State::Probing(_) => {
                self.break_tie(&parsed, now);
                None
            }
            State::Owned(_) => self.answer(&parsed, message.source, now),
        }
    }

    /// Checks whether somebody else has the name.
    fn receive_response(&mut self, message: &Message, source: Ipv4Addr, now: u64) {
        let own = self.address.octets();
        let is_known = |record: &&Record| record.kind == KIND_KNOWN;
        let is_own = |record: &&Record| record.kind == KIND_ADDRESS && record.content == own;
        // With no life left, it is no longer theirs.
        let mut others = message
            .records
            .iter()
            .filter(|record| record.lifetime > 0 && !is_known(record) && !is_own(record));
        match self.state {
            State::Probing(_) => {
                if others.next().is_none() {
                    return;
                }
                let taken = self.full_name();
                if !self.can_change {
                    // It is only told once.
                    if !mem::replace(&mut self.has_told_taken, true) {
                        self.event = Some(Event::Taken(taken.clone(), source, taken));
                    }
                    self.has_shown_name = false;
                    self.state = State::Probing(0);
                    self.next = now + RETRY_WAIT_MS;
                    return;
                }
                self.number += 1;
                self.encoded = encode(&self.label());
                self.has_shown_name = false;
                self.state = State::Probing(0);
                self.next = match self.number {
                    ..=HURRIED_NAMES => now,
                    _ => now + TAKEN_WAIT_MS,
                };
                self.event = Some(Event::Taken(taken, source, self.full_name()));
            }
            // Ask again: whoever answers keeps it.
            State::Owned(_) => {
                if others.any(|record| record.kind == KIND_ADDRESS) {
                    self.state = State::Probing(0);
                    self.next = now;
                }
            }
        }
    }

    /// If somebody else is also asking for the name in order to use it, the one with the highest
    /// address goes first.
    fn break_tie(&mut self, message: &Message, now: u64) {
        let theirs = message
            .records
            .iter()
            .filter(|record| record.section == AUTHORITY)
            .map(|record| (record.kind, record.content))
            .min();
        let own = self.address.octets();
        if theirs.is_some_and(|theirs| theirs > (KIND_ADDRESS, own.as_slice())) {
            self.state = State::Probing(0);
            // If it takes the name, by then it will answer.
            self.next = now + TIE_WAIT_MS;
        }
    }

    fn answer(&mut self, message: &Message, source: (Ipv4Addr, u16), now: u64) -> Option<Request> {
        // Programs that do not know that this is not the usual DNS ask from any port.
        let is_plain = source.1 != PORT;
        let own = self.address.octets();
        let is_known = message.records.iter().any(|record| {
            record.section == ANSWERS
                && record.kind == KIND_ADDRESS
                && record.content == own
                && record.lifetime >= LIFETIME_S / 2
        });
        let questions = &message.questions;
        let wants_address = questions.iter().any(Question::is_for_address);
        // There is nothing else: saying so saves the wait to whoever also wants an IPv6 address.
        let wants_other = questions.iter().any(|question| !question.is_for_address());
        let wants_address = wants_address && (!is_known || is_plain);
        if !wants_address && !wants_other {
            return None;
        }

        // Somebody who wants to use the name must be told at once.
        let is_probe = message
            .records
            .iter()
            .any(|record| record.section == AUTHORITY);
        let elapsed = self.told_at.map_or(u64::MAX, |told_at| now - told_at);
        let is_alone = is_plain
            || (elapsed < FRESH_MS
                && questions
                    .iter()
                    .all(|question| question.class & UNICAST != 0));
        if !is_alone && !is_probe && elapsed < REPEAT_WAIT_MS {
            return None;
        }

        let (id, lifetime, replace) = match is_plain {
            true => (message.id, PLAIN_LIFETIME_S, 0),
            false => (0, LIFETIME_S, REPLACE),
        };
        let mut content = Writer::new(id, FLAG_RESPONSE | FLAG_AUTHORITY);
        if is_plain {
            let questions: Vec<_> = questions
                .iter()
                .map(|question| self.question(question.kind, question.class))
                .collect();
            content.section(QUESTIONS, &questions);
        }
        let address = self.address_record(lifetime, replace);
        let known = self.known_record(lifetime, replace);
        let (answer, additional) = match wants_address {
            true => (address, known),
            false => (known, address),
        };
        content.section(ANSWERS, &[answer]);
        content.section(ADDITIONAL, &[additional]);
        if is_alone {
            return Some(Request {
                source_port: PORT,
                destination: source,
                content: content.content,
            });
        }
        self.told_at = Some(now);
        Some(tell(content.content))
    }

    /// Asks whether somebody has the name, and says what it is wanted for.
    fn probe(&self) -> Vec<u8> {
        let mut message = Writer::new(0, 0);
        message.section(
            QUESTIONS,
            &[self.question(KIND_ANY, CLASS_INTERNET | UNICAST)],
        );
        message.section(AUTHORITY, &[self.address_record(LIFETIME_S, 0)]);
        message.content
    }

    fn question(&self, kind: u16, class: u16) -> Vec<u8> {
        let mut question = self.encoded.clone();
        question.extend(kind.to_be_bytes());
        question.extend(class.to_be_bytes());
        question
    }

    fn address_record(&self, lifetime: u32, replace: u16) -> Vec<u8> {
        self.record(KIND_ADDRESS, replace, lifetime, &self.address.octets())
    }

    /// Says that the name has an IPv4 address and nothing else.
    fn known_record(&self, lifetime: u32, replace: u16) -> Vec<u8> {
        let mut content = self.encoded.clone();
        // One byte for the kinds from 0 to 7, starting with the high bit.
        content.extend([0, 1, 0x80 >> KIND_ADDRESS]);
        self.record(KIND_KNOWN, replace, lifetime, &content)
    }

    fn record(&self, kind: u16, replace: u16, lifetime: u32, content: &[u8]) -> Vec<u8> {
        let mut record = self.question(kind, CLASS_INTERNET | replace);
        record.extend(lifetime.to_be_bytes());
        record.extend((content.len() as u16).to_be_bytes());
        record.extend(content);
        record
    }
}

/// Message for everybody.
fn tell(content: Vec<u8>) -> Request {
    Request {
        source_port: PORT,
        destination: (GROUP, PORT),
        content,
    }
}

/// Name as it is written in the messages.
fn encode(label: &str) -> Vec<u8> {
    let mut encoded = Vec::new();
    for part in [label, &DOMAIN[1..]] {
        encoded.push(part.len() as u8);
        encoded.extend(part.as_bytes());
    }
    encoded.push(0);
    encoded
}

/// Parts of a message, in order. Each one has its count in the header.
const QUESTIONS: usize = 0;
const ANSWERS: usize = 1;
const AUTHORITY: usize = 2;
const ADDITIONAL: usize = 3;

struct Writer {
    content: Vec<u8>,
}

impl Writer {
    fn new(id: u16, flags: u8) -> Self {
        let mut content = Vec::from(id.to_be_bytes());
        content.push(flags);
        content.resize(HEADER, 0);
        Self { content }
    }

    /// The parts must be written in order.
    fn section(&mut self, section: usize, records: &[Vec<u8>]) {
        self.content[4 + section * 2 + 1] = records.len() as u8;
        self.content.extend(records.iter().flatten());
    }
}

struct Question {
    kind: u16,
    class: u16,
}

impl Question {
    fn is_for_address(&self) -> bool {
        [KIND_ADDRESS, KIND_ANY].contains(&self.kind)
    }
}

struct Record<'a> {
    section: usize,
    kind: u16,
    /// In seconds.
    lifetime: u32,
    content: &'a [u8],
}

/// What a message says about a name.
struct Message<'a> {
    id: u16,
    is_response: bool,
    questions: Vec<Question>,
    records: Vec<Record<'a>>,
}

impl<'a> Message<'a> {
    /// Returns `None` if it is malformed. `name` is as `encode` returns it.
    fn parse(content: &'a [u8], name: &[u8]) -> Option<Self> {
        /// There are never so many about the same name.
        const MAX_KEPT: usize = 16;
        let header = content.first_chunk::<HEADER>()?;
        // Neither other operations nor errors.
        if header[2] & OPERATION != 0 || header[3] & 0xF != 0 {
            return None;
        }
        let count =
            |section: usize| u16::from_be_bytes([header[4 + section * 2], header[5 + section * 2]]);
        let mut message = Self {
            id: u16::from_be_bytes([header[0], header[1]]),
            is_response: header[2] & FLAG_RESPONSE != 0,
            questions: Vec::new(),
            records: Vec::new(),
        };
        let mut reader = Reader {
            content,
            position: HEADER,
        };
        let is_internet = |class: u16| [CLASS_INTERNET, CLASS_ANY].contains(&(class & !UNICAST));
        for _ in 0..count(QUESTIONS) {
            let is_ours = reader.name(name)?;
            let (kind, class) = (reader.number()?, reader.number()?);
            if is_ours && is_internet(class) && message.questions.len() < MAX_KEPT {
                message.questions.push(Question { kind, class });
            }
        }
        for section in [ANSWERS, AUTHORITY, ADDITIONAL] {
            for _ in 0..count(section) {
                let is_ours = reader.name(name)?;
                let (kind, class) = (reader.number()?, reader.number()?);
                let lifetime = u32::from_be_bytes(*reader.take(4)?.first_chunk()?);
                let size = reader.number()?;
                let content = reader.take(size.into())?;
                if is_ours && is_internet(class) && message.records.len() < MAX_KEPT {
                    message.records.push(Record {
                        section,
                        kind,
                        lifetime,
                        content,
                    });
                }
            }
        }
        Some(message)
    }
}

struct Reader<'a> {
    content: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let taken = self.content.get(self.position..)?.get(..size)?;
        self.position += size;
        Some(taken)
    }

    fn number(&mut self) -> Option<u16> {
        self.take(2)?
            .first_chunk()
            .map(|bytes| u16::from_be_bytes(*bytes))
    }

    /// Reads a name, and returns whether it is the expected one.
    fn name(&mut self, expected: &[u8]) -> Option<bool> {
        /// The two high bits mean that the rest of the name is elsewhere in the message.
        const POINTER: u8 = 0b1100_0000;
        let mut rest = expected;
        let mut is_equal = true;
        let mut start = self.position;
        // Where to go on, if the end of the name is elsewhere.
        let mut end = None;
        loop {
            let size = *self.content.get(self.position)?;
            if size >= POINTER {
                let target = usize::from(self.number()? & 0x3FFF);
                end.get_or_insert(self.position);
                // Only backwards: otherwise, it might never end.
                if target >= start {
                    return None;
                }
                (start, self.position) = (target, target);
                continue;
            }
            if usize::from(size) > MAX_LABEL {
                return None;
            }
            let label = self.take(1 + usize::from(size))?;
            // The sizes are not letters: they can be compared at the same time.
            match rest.split_at_checked(label.len()) {
                Some((own, next)) if own.eq_ignore_ascii_case(label) => rest = next,
                _ => is_equal = false,
            }
            if size == 0 {
                self.position = end.unwrap_or(self.position);
                return Some(is_equal);
            }
        }
    }
}
