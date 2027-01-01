//! MQTT client (version 3.1.1), to send measurements to Home Assistant and similar systems and to
//! receive orders from them, through a server such as Mosquitto. Nothing is encrypted, not even the
//! password: it is only for a trusted network.
//!
//! Each message is sent once, without confirmation (QoS 0): those that were on their way when the
//! connection was lost may not arrive.

use crate::{Error, net::Connection, uptime_ms};
use alloc::{collections::VecDeque, string::String, vec::Vec};

/// The usual port of the servers.
const PORT: u16 = 1883;

/// The server closes the connection if it hears nothing for one and a half times this long.
const KEEP_ALIVE_S: u16 = 60;
/// How often the server is asked whether it is still there.
const PING_MS: u64 = 30_000;
/// How long the server can take to answer.
const ANSWER_MS: u64 = 10_000;

/// Largest message that is accepted.
const MAX_PACKET: usize = 1 << 20;

// First byte of each kind of packet.
const CONNECT: u8 = 0x10;
const CONNECTED: u8 = 0x20;
const PUBLISH: u8 = 0x30;
const RETAIN: u8 = 0x01;
const SUBSCRIBE: u8 = 0x82;
const SUBSCRIBED: u8 = 0x90;
const PING: u8 = 0xC0;
const PING_ANSWER: u8 = 0xD0;
const DISCONNECT: u8 = 0xE0;

/// How to connect: `Options { user: "me", password: "...", ..Options::new(server, name) }`.
#[derive(Clone, Copy)]
pub struct Options<'a> {
    /// Name or address.
    pub server: &'a str,
    pub port: u16,
    /// Different for each program and board: when another one comes with the same name, the server
    /// closes the connection of the first.
    pub name: &'a str,
    /// Empty if the server does not ask for it.
    pub user: &'a str,
    pub password: &'a str,
    /// Topic and content of a message that the server publishes, and keeps, if the program goes
    /// without calling `close`: because it has failed, or the board has been unplugged.
    pub farewell: Option<(&'a str, &'a str)>,
}

impl<'a> Options<'a> {
    pub fn new(server: &'a str, name: &'a str) -> Self {
        Self {
            server,
            port: PORT,
            name,
            user: "",
            password: "",
            farewell: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub topic: String,
    pub content: Vec<u8>,
}

impl Message {
    /// The content, or nothing if it is not text.
    pub fn text(&self) -> &str {
        str::from_utf8(&self.content).unwrap_or_default()
    }
}

/// Connection to a server. After any error, a new one has to be opened.
pub struct Client {
    connection: Connection,
    /// What has arrived and has not been looked at yet.
    received: Vec<u8>,
    /// Messages that arrived while waiting for something else.
    messages: VecDeque<Message>,
    /// When to ask the server if it is there or, if it has been asked, when to stop waiting.
    deadline: u64,
    is_asked: bool,
    last_number: u16,
}

struct Packet {
    /// With its flags.
    kind: u8,
    content: Vec<u8>,
}

impl Client {
    /// Gives `Error::Refused` if the server does not accept the user or the password.
    pub fn open(options: &Options) -> Result<Self, Error> {
        let request = connect(options)?;
        let mut client = Self {
            connection: Connection::open(options.server, options.port)?,
            received: Vec::new(),
            messages: VecDeque::new(),
            deadline: uptime_ms() + PING_MS,
            is_asked: false,
            last_number: 0,
        };
        client.connection.send(&request)?;
        let answer = client.next(uptime_ms() + ANSWER_MS)?;
        let answer = answer.ok_or(Error::Timeout)?;
        match (answer.kind, answer.content.as_slice()) {
            (CONNECTED, [_, 0]) => Ok(client),
            (CONNECTED, [_, _]) => Err(Error::Refused),
            _ => Err(Error::Lost),
        }
    }

    /// Sends a message to whoever is subscribed to `topic` now. It does not wait until it arrives.
    pub fn publish(&mut self, topic: &str, content: impl AsRef<[u8]>) -> Result<(), Error> {
        self.send_message(PUBLISH, topic, content.as_ref())
    }

    /// The same, and the server keeps it for those that subscribe later, until there is another one.
    /// An empty one removes it.
    pub fn retain(&mut self, topic: &str, content: impl AsRef<[u8]>) -> Result<(), Error> {
        self.send_message(PUBLISH | RETAIN, topic, content.as_ref())
    }

    /// Asks for the messages of a topic, which `receive` then gives. In it, `+` stands for any name
    /// between two bars, and a `#` at the end for all that is left: `home/+/temperature`, `home/#`.
    pub fn subscribe(&mut self, topic: &str) -> Result<(), Error> {
        // It cannot be 0.
        self.last_number = self.last_number.checked_add(1).unwrap_or(1);
        let number = self.last_number.to_be_bytes();
        let mut content = number.to_vec();
        put_text(&mut content, topic)?;
        content.push(0); // highest QoS
        self.connection.send(&packet(SUBSCRIBE, &content)?)?;

        let end = uptime_ms() + ANSWER_MS;
        loop {
            let packet = self.next(end)?.ok_or(Error::Timeout)?;
            match packet.content.as_slice() {
                [high, low, result] if packet.kind == SUBSCRIBED && [*high, *low] == number => {
                    // From 0x80 on, it is an error.
                    return if *result < 0x80 {
                        Ok(())
                    } else {
                        Err(Error::Refused)
                    };
                }
                _ => self.messages.extend(packet.message()?),
            }
        }
    }

    /// Waits for a message, for `wait_ms` at most. Use it also instead of `sleep_ms`: it is what
    /// tells the server that the program is still there, at least once a minute.
    pub fn receive(&mut self, wait_ms: u32) -> Result<Option<Message>, Error> {
        if let Some(message) = self.messages.pop_front() {
            return Ok(Some(message));
        }
        let end = uptime_ms() + u64::from(wait_ms);
        while let Some(packet) = self.next(end)? {
            if let Some(message) = packet.message()? {
                return Ok(Some(message));
            }
        }
        Ok(None)
    }

    /// Ends the connection without the farewell.
    pub fn close(mut self) -> Result<(), Error> {
        self.connection.send(&packet(DISCONNECT, &[])?)
    }

    fn send_message(&mut self, kind: u8, topic: &str, content: &[u8]) -> Result<(), Error> {
        // The server would close the connection.
        if topic.is_empty() || topic.contains(['+', '#']) {
            return Err(Error::Invalid);
        }
        let mut whole = Vec::new();
        put_text(&mut whole, topic)?;
        whole.extend(content);
        self.connection.send(&packet(kind, &whole)?)
    }

    /// Waits for a packet until `end`, and takes care that the connection stays alive.
    fn next(&mut self, end: u64) -> Result<Option<Packet>, Error> {
        loop {
            let now = uptime_ms();
            if !self.is_asked && now >= self.deadline {
                self.connection.send(&packet(PING, &[])?)?;
                self.is_asked = true;
                self.deadline = now + ANSWER_MS;
            }
            match Packet::take(&mut self.received)? {
                Some(packet) if packet.kind == PING_ANSWER => {
                    self.is_asked = false;
                    self.deadline = now + PING_MS;
                    continue;
                }
                Some(packet) => return Ok(Some(packet)),
                None => {}
            }
            let wait = end.min(self.deadline).saturating_sub(now);
            self.connection.timeout_ms = wait.try_into().unwrap_or(u32::MAX);
            let mut buffer = [0; 2048];
            match self.connection.receive(&mut buffer) {
                Ok(0) => return Err(Error::Lost),
                Ok(count) => self.received.extend(&buffer[..count]),
                Err(Error::Timeout) => {
                    let now = uptime_ms();
                    // Only when there is nothing left to read: the answer could be there.
                    if self.is_asked && now >= self.deadline {
                        return Err(Error::Lost);
                    }
                    if now >= end {
                        return Ok(None);
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Packet {
    /// Takes the first packet out of `received`, if it is whole.
    fn take(received: &mut Vec<u8>) -> Result<Option<Self>, Error> {
        // The size takes up to 4 bytes, of 7 bits each, the lowest ones first. All but the last
        // have the highest bit set.
        let mut size = 0;
        let mut start = 1;
        loop {
            let Some(&byte) = received.get(start) else {
                return Ok(None);
            };
            size |= usize::from(byte & 0x7F) << (7 * (start - 1));
            start += 1;
            match byte & 0x80 {
                0 => break,
                _ if start > 4 => return Err(Error::Lost),
                _ => {}
            }
        }
        if size > MAX_PACKET {
            return Err(Error::NoMemory);
        }
        let Some(content) = received.get(start..start + size) else {
            return Ok(None);
        };
        let packet = Self {
            kind: received[0],
            content: content.to_vec(),
        };
        received.drain(..start + size);
        Ok(Some(packet))
    }

    /// `None` if it is something else.
    fn message(self) -> Result<Option<Message>, Error> {
        if self.kind & 0xF0 != PUBLISH {
            return Ok(None);
        }
        // With confirmation, which has not been asked for, it would be different.
        if self.kind & 0x06 != 0 {
            return Err(Error::Lost);
        }
        let (size, rest) = self.content.split_first_chunk().ok_or(Error::Lost)?;
        let size = usize::from(u16::from_be_bytes(*size));
        let (topic, content) = rest.split_at_checked(size).ok_or(Error::Lost)?;
        Ok(Some(Message {
            topic: String::from_utf8_lossy(topic).into_owned(),
            content: content.to_vec(),
        }))
    }
}

fn connect(options: &Options) -> Result<Vec<u8>, Error> {
    // The protocol does not allow a password alone.
    if options.user.is_empty() && !options.password.is_empty() {
        return Err(Error::Invalid);
    }
    let mut flags = 0x02; // nothing is kept from the previous connection
    let mut fields = Vec::new();
    put_text(&mut fields, options.name)?;
    if let Some((topic, content)) = options.farewell {
        flags |= 0x24; // there is a farewell, and it is kept
        put_text(&mut fields, topic)?;
        put_text(&mut fields, content)?;
    }
    if !options.user.is_empty() {
        flags |= 0x80;
        put_text(&mut fields, options.user)?;
    }
    if !options.password.is_empty() {
        flags |= 0x40;
        put_text(&mut fields, options.password)?;
    }
    let mut content = Vec::new();
    put_text(&mut content, "MQTT")?;
    content.extend([4, flags]); // 4 is version 3.1.1
    content.extend(KEEP_ALIVE_S.to_be_bytes());
    content.extend(fields);
    packet(CONNECT, &content)
}

/// Adds a text with its size before it.
fn put_text(packet: &mut Vec<u8>, text: &str) -> Result<(), Error> {
    let size = u16::try_from(text.len()).map_err(|_| Error::Invalid)?;
    packet.extend(size.to_be_bytes());
    packet.extend(text.as_bytes());
    Ok(())
}

fn packet(kind: u8, content: &[u8]) -> Result<Vec<u8>, Error> {
    if content.len() > MAX_PACKET {
        return Err(Error::Invalid);
    }
    let mut packet = Vec::with_capacity(content.len() + 5);
    packet.push(kind);
    // See `Packet::take`.
    let mut size = content.len();
    while size >= 0x80 {
        packet.push(size as u8 | 0x80);
        size >>= 7;
    }
    packet.push(size as u8);
    packet.extend(content);
    Ok(packet)
}
