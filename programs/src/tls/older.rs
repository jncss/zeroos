//! Connections with servers that only have the previous version, TLS 1.2. It has to be asked for: nobody
//! on the way can make a connection use it.
//!
//! Of all that it allows (RFC 5246), this only has what is still good: keys that are new each time, with the
//! curve P-256 (RFC 8422), AES-128-GCM (RFC 5288), and keys that depend on the whole conversation (RFC 7627).
//! A server that does not have all that is refused.

use super::{
    ALERT, ALL_SCHEMES, CERTIFICATE, CHANGE, CLIENT_HELLO, DATA, FINISHED, GROUPS, HANDSHAKE,
    HEADER_SIZE, MAX_MESSAGE, MAX_RECORD, MAX_RECORDS, P256, Parts, SCHEMES, SERVER_HELLO,
    SERVER_NAME, Start, TICKET, TIME_TIMEOUT_MS, TLS_1_2, authorities, certificate,
    certificate::Name,
    cipher::{Cipher, TAG_SIZE},
    content,
    crypto::{hmac_sha256, is_equal, sha256},
    message,
    p256::PrivateKey,
    plain_record, record_header,
    signature::PublicKey,
    sized, take_message,
};
use crate::{Error, net, random, time::Time};
use alloc::{vec, vec::Vec};

/// Kinds of messages that the new version does not have.
const SERVER_KEY: u8 = 12;
const SERVER_DONE: u8 = 14;
const CLIENT_KEY: u8 = 16;

const POINT_FORMATS: u16 = 11;
/// The keys depend on the whole conversation: without it, somebody in the middle could join two.
const WHOLE_CONVERSATION: u16 = 23;
const RENEGOTIATION: u16 = 0xFF01;

const ECDHE_RSA_AES_128_GCM: u16 = 0xC02F;
const ECDHE_ECDSA_AES_128_GCM: u16 = 0xC02B;

/// Part of the nonce that goes in each record.
const NONCE_SIZE: usize = 8;

/// It is used like `tls::Connection`.
pub struct Connection {
    connection: net::Connection,
    /// How long `receive` waits before failing with `Error::Timeout`.
    pub timeout_ms: u32,
    arrived: Vec<u8>,
    messages: Vec<u8>,
    data: Vec<u8>,
    taken: usize,
    reading: Option<Keys>,
    writing: Option<Keys>,
    is_ended: bool,
}

/// To encrypt in one direction.
struct Keys {
    key: [u8; 16],
    salt: [u8; 4],
    /// Records so far.
    count: u64,
}

impl Keys {
    fn nonce(&self, count: [u8; NONCE_SIZE]) -> [u8; 12] {
        let mut nonce = [0; 12];
        nonce[..4].copy_from_slice(&self.salt);
        nonce[4..].copy_from_slice(&count);
        nonce
    }

    /// What is checked besides the content: also the place of the record among the others.
    fn header(&self, kind: u8, size: usize) -> Vec<u8> {
        [&self.count.to_be_bytes(), &record_header(kind, size)[..]].concat()
    }

    fn seal(&mut self, kind: u8, content: &[u8]) -> Vec<u8> {
        let count = self.count.to_be_bytes();
        let header = self.header(kind, content.len());
        let mut data = content.to_vec();
        Cipher::Aes128Gcm.seal(&self.key, &self.nonce(count), &header, &mut data);
        self.count += 1;
        plain_record(kind, &[&count[..], &data].concat())
    }

    /// `None` if somebody has changed it.
    fn open(&mut self, kind: u8, content: &[u8]) -> Option<Vec<u8>> {
        let (count, data) = content.split_first_chunk()?;
        let header = self.header(kind, data.len().checked_sub(TAG_SIZE)?);
        let mut data = data.to_vec();
        let is_right = Cipher::Aes128Gcm.open(&self.key, &self.nonce(*count), &header, &mut data);
        self.count += 1;
        is_right.then_some(data)
    }
}

/// As many bytes as are needed, from a secret and something that is not.
fn expand(secret: &[u8], label: &str, parts: &[&[u8]], size: usize) -> Vec<u8> {
    let seed = [label.as_bytes(), &parts.concat()].concat();
    let (mut step, mut result) = (hmac_sha256(secret, &[&seed]), Vec::new());
    while result.len() < size {
        result.extend(hmac_sha256(secret, &[&step, &seed]));
        step = hmac_sha256(secret, &[&step]);
    }
    result.truncate(size);
    result
}

/// What the server has sent to agree on a key.
struct ServerKey<'a> {
    point: [u8; 65],
    /// What is signed, besides the random numbers of both.
    signed: &'a [u8],
    scheme: u16,
    signature: &'a [u8],
}

impl Connection {
    /// Connects to a server. The errors are those of `tls::Connection::open`.
    pub fn open(server: &str, port: u16) -> Result<Self, Error> {
        if Name::new(server).is_none() {
            return Err(Error::Invalid);
        }
        let connection = net::Connection::open(server, port)?;
        let start = Start {
            random: [random::bytes()?, random::bytes()?, [0; 32]],
            now: Time::wait(TIME_TIMEOUT_MS)?.unix_ms / 1000,
            authorities: authorities::ALL,
        };
        Self::start(connection, server, start)
    }

    pub(crate) fn start(
        connection: net::Connection,
        server: &str,
        start: Start,
    ) -> Result<Self, Error> {
        let name = Name::new(server).ok_or(Error::Invalid)?;
        let mut connection = Self {
            timeout_ms: connection.timeout_ms,
            connection,
            arrived: Vec::new(),
            messages: Vec::new(),
            data: Vec::new(),
            taken: 0,
            reading: None,
            writing: None,
            is_ended: false,
        };
        connection.agree(&name, &start)?;
        Ok(connection)
    }

    fn agree(&mut self, name: &Name, start: &Start) -> Result<(), Error> {
        let [secret, random, _] = &start.random;
        let secret = PrivateKey::from_bytes(secret).ok_or(Error::Invalid)?;
        let mut log = hello(name, random);
        self.send_record(HANDSHAKE, &log)?;

        let message_of_server = self.expect_message(SERVER_HELLO)?;
        let server_random = read_hello(content(&message_of_server))?;
        log.extend(&message_of_server);
        let certificates = self.expect_message(CERTIFICATE)?;
        log.extend(&certificates);
        let chain = read_certificates(content(&certificates)).ok_or(Error::Lost)?;
        let key = certificate::check(&chain, name, start.now, start.authorities);
        let key = key.ok_or(Error::Untrusted)?;
        let server_key = self.expect_message(SERVER_KEY)?;
        log.extend(&server_key);
        let server_key = read_server_key(content(&server_key)).ok_or(Error::Lost)?;
        // The certificate can be seen by anybody: with this, the server proves that it is its own.
        if !is_proved(&key, &server_key, [random, &server_random]) {
            return Err(Error::Untrusted);
        }
        let done = self.expect_message(SERVER_DONE)?;
        log.extend(&done);
        if !content(&done).is_empty() || !self.messages.is_empty() {
            return Err(Error::Lost);
        }

        let shared = secret.shared_key(&server_key.point).ok_or(Error::Lost)?;
        let own_key = message(CLIENT_KEY, &sized(1, &secret.public_key()));
        log.extend(&own_key);
        self.send_record(HANDSHAKE, &own_key)?;
        let now = sha256(&[&log]);
        let master = expand(&shared, "extended master secret", &[&now], 48);
        let keys = expand(&master, "key expansion", &[&server_random, random], 40);
        let mut parts = Parts(&keys);
        let mut take = |size| parts.take(size).unwrap_or_default();
        let (own, other, own_salt, other_salt) = (take(16), take(16), take(4), take(4));
        let make = |key: &[u8], salt: &[u8]| Keys {
            key: core::array::from_fn(|i| key[i]),
            salt: core::array::from_fn(|i| salt[i]),
            count: 0,
        };
        self.send_record(CHANGE, &[1])?;
        self.writing = Some(make(own, own_salt));
        let finish = |label, log: &[u8]| expand(&master, label, &[&sha256(&[log])], 12);
        let finished = message(FINISHED, &finish("client finished", &log));
        log.extend(&finished);
        self.send_record(HANDSHAKE, &finished)?;

        // Before changing to the keys, it may give something to agree sooner the next time. It is not used.
        loop {
            match self.record()? {
                (HANDSHAKE, data) => {
                    self.add_message(&data)?;
                    while let Some((kind, message)) = take_message(&mut self.messages) {
                        if kind != TICKET {
                            return Err(Error::Lost);
                        }
                        log.extend(&message);
                    }
                }
                (CHANGE, data) if data == [1] && self.messages.is_empty() => break,
                (ALERT, _) => return Err(Error::Refused),
                _ => return Err(Error::Lost),
            }
        }
        self.reading = Some(make(other, other_salt));
        let finished = self.expect_message(FINISHED)?;
        if !is_equal(content(&finished), &finish("server finished", &log)) {
            return Err(Error::Untrusted);
        }
        self.messages.is_empty().then_some(()).ok_or(Error::Lost)
    }

    /// Sends all of `data`.
    pub fn send(&mut self, data: &[u8]) -> Result<(), Error> {
        for part in data.chunks(MAX_RECORD) {
            self.send_record(DATA, part)?;
        }
        Ok(())
    }

    /// Waits until something arrives. Returns how many bytes: 0 means that the other end has said that it will
    /// not send anything else. If it closes without saying it, the error is `Lost`.
    pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        while self.taken == self.data.len() {
            if self.is_ended || buffer.is_empty() {
                return Ok(0);
            }
            match self.record()? {
                (DATA, data) => (self.data, self.taken) = (data, 0),
                // It says goodbye.
                (ALERT, data) if data.get(1) == Some(&0) => self.is_ended = true,
                // Neither agreeing again.
                _ => return Err(Error::Lost),
            }
        }
        let rest = &self.data[self.taken..];
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        self.taken += count;
        Ok(count)
    }

    fn send_record(&mut self, kind: u8, content: &[u8]) -> Result<(), Error> {
        let record = match &mut self.writing {
            Some(keys) if keys.count >= MAX_RECORDS => return Err(Error::Lost),
            Some(keys) => keys.seal(kind, content),
            None => plain_record(kind, content),
        };
        self.connection.send(&record)
    }

    /// Kind and content of the next record.
    fn record(&mut self) -> Result<(u8, Vec<u8>), Error> {
        loop {
            if let Some(record) = self.take_record()? {
                return Ok(record);
            }
            let done = self.arrived.len();
            self.arrived.resize(done + MAX_RECORD, 0);
            self.connection.timeout_ms = self.timeout_ms;
            let result = self.connection.receive(&mut self.arrived[done..]);
            self.arrived.truncate(done + result.unwrap_or(0));
            if result? == 0 {
                return Err(Error::Lost);
            }
        }
    }

    /// `None` if it has not arrived whole.
    fn take_record(&mut self) -> Result<Option<(u8, Vec<u8>)>, Error> {
        let Some((header, rest)) = self.arrived.split_first_chunk::<HEADER_SIZE>() else {
            return Ok(None);
        };
        let &[kind, 3, 3, high, low] = header else {
            // Those that refuse may use the number of an older version.
            return Err(if header[0] == ALERT {
                Error::Refused
            } else {
                Error::Lost
            });
        };
        let size = usize::from(u16::from_be_bytes([high, low]));
        if size > MAX_RECORD + NONCE_SIZE + TAG_SIZE {
            return Err(Error::Lost);
        }
        let Some(content) = rest.get(..size) else {
            return Ok(None);
        };
        let content = match &mut self.reading {
            Some(keys) => keys.open(kind, content).ok_or(Error::Lost)?,
            None => content.to_vec(),
        };
        self.arrived.drain(..HEADER_SIZE + size);
        Ok(Some((kind, content)))
    }

    fn expect_message(&mut self, expected: u8) -> Result<Vec<u8>, Error> {
        loop {
            if let Some((kind, message)) = take_message(&mut self.messages) {
                return (kind == expected).then_some(message).ok_or(Error::Lost);
            }
            match self.record()? {
                (HANDSHAKE, data) => self.add_message(&data)?,
                (ALERT, _) => return Err(Error::Refused),
                _ => return Err(Error::Lost),
            }
        }
    }

    fn add_message(&mut self, data: &[u8]) -> Result<(), Error> {
        if data.is_empty() || self.messages.len() + data.len() > MAX_MESSAGE {
            return Err(Error::Lost);
        }
        self.messages.extend(data);
        Ok(())
    }
}

impl Drop for Connection {
    /// Says goodbye.
    fn drop(&mut self) {
        if self.writing.is_some() {
            let _ = self.send_record(ALERT, &[1, 0]);
        }
    }
}

/// The first message.
fn hello(name: &Name, random: &[u8; 32]) -> Vec<u8> {
    let numbers = |list: &[u16]| -> Vec<u8> { list.iter().flat_map(|n| n.to_be_bytes()).collect() };
    let mut extensions = Vec::new();
    let mut add = |kind: u16, content: &[u8]| {
        extensions.extend(kind.to_be_bytes());
        extensions.extend(sized(2, content));
    };
    if let Name::Dns(name) = name {
        add(
            SERVER_NAME,
            &sized(2, &[&[0], &sized(2, name.as_bytes())[..]].concat()),
        );
    }
    add(GROUPS, &sized(2, &numbers(&[P256])));
    add(POINT_FORMATS, &[1, 0]);
    add(
        SCHEMES,
        &sized(2, &numbers(&ALL_SCHEMES.map(|(number, _)| number))),
    );
    add(WHOLE_CONVERSATION, &[]);
    add(RENEGOTIATION, &[0]);
    let ciphers = numbers(&[ECDHE_ECDSA_AES_128_GCM, ECDHE_RSA_AES_128_GCM]);
    let content = [
        &TLS_1_2.to_be_bytes(),
        &random[..],
        &[0], // no session before
        &sized(2, &ciphers),
        &[1, 0], // without compression
        &sized(2, &extensions),
    ]
    .concat();
    message(CLIENT_HELLO, &content)
}

/// The random number of the server, if it accepts what it has been asked for.
fn read_hello(content: &[u8]) -> Result<[u8; 32], Error> {
    let mut parts = Parts(content);
    let mut read = || {
        let version = parts.number16()?;
        let random = parts.take(32)?.try_into().ok()?;
        let _session = parts.sized(1)?;
        let cipher = parts.number16()?;
        let compression = parts.number(1)?;
        let mut list = match parts.0.is_empty() {
            true => Parts(&[]),
            false => Parts(parts.sized(2)?),
        };
        let mut is_whole = false;
        while !list.0.is_empty() {
            let kind = list.number16()?;
            let content = list.sized(2)?;
            is_whole |= kind == WHOLE_CONVERSATION && content.is_empty();
        }
        let is_accepted = version == TLS_1_2
            && is_whole
            && [ECDHE_ECDSA_AES_128_GCM, ECDHE_RSA_AES_128_GCM].contains(&cipher);
        (compression == 0 && parts.0.is_empty()).then_some((random, is_accepted))
    };
    match read() {
        Some((random, true)) => Ok(random),
        Some((_, false)) => Err(Error::Refused),
        None => Err(Error::Lost),
    }
}

fn read_certificates(content: &[u8]) -> Option<Vec<&[u8]>> {
    let mut parts = Parts(content);
    let mut list = Parts(parts.sized(3)?);
    let mut all = vec![];
    while !list.0.is_empty() {
        all.push(list.sized(3)?);
    }
    parts.0.is_empty().then_some(all)
}

fn read_server_key(content: &[u8]) -> Option<ServerKey<'_>> {
    /// Of those that have a number.
    const NAMED: usize = 3;
    let mut parts = Parts(content);
    let (kind, group) = (parts.number(1)?, parts.number16()?);
    let point = parts.sized(1)?.try_into().ok()?;
    let signed = &content[..content.len() - parts.0.len()];
    let (scheme, signature) = (parts.number16()?, parts.sized(2)?);
    let is_right = kind == NAMED && group == P256 && parts.0.is_empty();
    is_right.then_some(ServerKey {
        point,
        signed,
        scheme,
        signature,
    })
}

fn is_proved(key: &PublicKey, server_key: &ServerKey, randoms: [&[u8; 32]; 2]) -> bool {
    let mut schemes = ALL_SCHEMES.iter();
    let scheme = schemes.find(|(number, _)| *number == server_key.scheme);
    let signed: [&[u8]; 3] = [randoms[0], randoms[1], server_key.signed];
    scheme.is_some_and(|&(_, scheme)| key.verify(scheme, &signed, server_key.signature))
}
