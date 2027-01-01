//! Encrypted connections (TLS 1.3), like those of `https` pages: nobody on the way can read nor change
//! what goes through them, and the other end has to prove that it is the server that was asked for.
//!
//! Of all that the standard allows (RFC 8446), this has what nearly every server accepts: X25519 to
//! agree on the keys, and ChaCha20-Poly1305 or AES-128-GCM to encrypt. For servers that only have the
//! version before, there is `older`; and for who wants to be a server, `server`.
//! It has been compared with other implementations, but no expert has reviewed it.

// This file is not ../tls.rs so that the tests can use it from another directory.

pub(crate) mod authorities;
pub(crate) mod certificate;
pub(crate) mod cipher;
#[allow(dead_code)] // The kernel uses the rest.
#[path = "../../../src/crypto.rs"]
pub(crate) mod crypto;
mod der;
pub(crate) mod hash;
pub mod issuer;
mod number;
pub mod older;
pub(crate) mod p256;
pub mod server;
pub(crate) mod signature;
pub(crate) mod x25519;

use crate::{Error, net, random, time::Time};
use alloc::{vec, vec::Vec};
use authorities::Authorities;
use certificate::Name;
use cipher::{Cipher, Nonce};
use crypto::{hmac_sha256, is_equal, sha256};
use hash::Hash;
use signature::{PublicKey, Scheme};

/// How long to wait for the board to know the time, which is needed to check certificates.
const TIME_TIMEOUT_MS: u32 = 30_000;

/// What can go in a record, and how much larger it can be when it is encrypted.
const MAX_RECORD: usize = 16 << 10;
const MAX_EXTRA: usize = 256;
const HEADER_SIZE: usize = 5;
/// The messages with the certificates are the largest ones.
const MAX_MESSAGE: usize = 128 << 10;
/// The same key must not be used for too long. This is well below the limit of both ciphers.
const MAX_RECORDS: u64 = 1 << 23;

/// Kinds of records.
const CHANGE: u8 = 20;
const ALERT: u8 = 21;
const HANDSHAKE: u8 = 22;
const DATA: u8 = 23;

/// Kinds of messages in those of `HANDSHAKE`.
const CLIENT_HELLO: u8 = 1;
const SERVER_HELLO: u8 = 2;
const TICKET: u8 = 4;
const SERVER_OPTIONS: u8 = 8;
const CERTIFICATE: u8 = 11;
const CERTIFICATE_REQUEST: u8 = 13;
const PROOF: u8 = 15;
const FINISHED: u8 = 20;
const KEY_UPDATE: u8 = 24;

/// Parts of the first messages.
const SERVER_NAME: u16 = 0;
const GROUPS: u16 = 10;
const SCHEMES: u16 = 13;
const VERSIONS: u16 = 43;
const KEY_SHARE: u16 = 51;

const TLS_1_2: u16 = 0x0303;
const TLS_1_3: u16 = 0x0304;
const X25519: u16 = 0x001D;
const P256: u16 = 0x0017;
const AES_128_GCM: u16 = 0x1301;
const CHACHA20_POLY1305: u16 = 0x1303;

/// Those of the server, and then those that are only for certificates.
const ALL_SCHEMES: [(u16, Scheme); 8] = [
    (0x0403, Scheme::Ecdsa(Hash::Sha256)),
    (0x0503, Scheme::Ecdsa(Hash::Sha384)),
    (0x0804, Scheme::Pss(Hash::Sha256)),
    (0x0805, Scheme::Pss(Hash::Sha384)),
    (0x0806, Scheme::Pss(Hash::Sha512)),
    (0x0401, Scheme::Pkcs1(Hash::Sha256)),
    (0x0501, Scheme::Pkcs1(Hash::Sha384)),
    (0x0601, Scheme::Pkcs1(Hash::Sha512)),
];

type Secret = [u8; 32];

/// Encrypted connection. It is used like that of `net`.
pub struct Connection {
    connection: net::Connection,
    /// How long `receive` waits before failing with `Error::Timeout`. With 0 it does not wait.
    pub timeout_ms: u32,
    /// What has arrived and has not been decrypted yet.
    arrived: Vec<u8>,
    /// Part of a message, or several. It is not data for the program.
    messages: Vec<u8>,
    /// What has been decrypted, and how much of it the program already has.
    data: Vec<u8>,
    taken: usize,
    reading: Option<Keys>,
    writing: Option<Keys>,
    is_ended: bool,
}

/// To encrypt in one direction.
struct Keys {
    cipher: Cipher,
    secret: Secret,
    key: Secret,
    nonce: Nonce,
    /// Records so far.
    count: u64,
}

impl Keys {
    fn new(cipher: Cipher, secret: Secret) -> Self {
        let nonce = expand(&secret, "iv", &[], 12);
        Self {
            cipher,
            secret,
            key: expand(&secret, "key", &[], cipher.key_size()),
            nonce: *nonce.first_chunk().unwrap(),
            count: 0,
        }
    }

    /// Those that come after these.
    fn next(&self) -> Self {
        Self::new(self.cipher, expand(&self.secret, "traffic upd", &[], 32))
    }

    fn key(&self) -> &[u8] {
        &self.key[..self.cipher.key_size()]
    }

    fn take_nonce(&mut self) -> Nonce {
        let mut nonce = self.nonce;
        for (byte, count) in nonce[4..].iter_mut().zip(self.count.to_be_bytes()) {
            *byte ^= count;
        }
        self.count += 1;
        nonce
    }
}

/// Another secret, of `size` bytes, which does not give this one away. The rest are zeros.
fn expand(secret: &Secret, label: &str, context: &[u8], size: usize) -> Secret {
    const PREFIX: &str = "tls13 ";
    let label_size = (PREFIX.len() + label.len()) as u8;
    let mut result = hmac_sha256(
        secret,
        &[
            &(size as u16).to_be_bytes(),
            &[label_size],
            PREFIX.as_bytes(),
            label.as_bytes(),
            &[context.len() as u8],
            context,
            &[1],
        ],
    );
    result[size..].fill(0);
    result
}

/// The next secret, from the one before and something new.
fn extract(salt: &Secret, secret: &Secret) -> Secret {
    hmac_sha256(salt, &[secret])
}

/// What each end says to confirm that it has seen the same messages.
fn finish(secret: &Secret, log: &[u8]) -> Secret {
    let key = expand(secret, "finished", &[], 32);
    hmac_sha256(&key, &[&sha256(&[log])])
}

/// What the server signs to prove who it is, where `log` is the digest of the messages so far.
fn proof(log: &[u8; 32]) -> [&[u8]; 4] {
    [&[b' '; 64], b"TLS 1.3, server CertificateVerify", &[0], log]
}

/// What the connection starts from. It is only chosen in the tests.
pub(crate) struct Start {
    pub random: [[u8; 32]; 3],
    /// Seconds since the start of 1970.
    pub now: u64,
    pub authorities: Authorities,
}

impl Connection {
    /// Connects to a server, and checks that it is the one with this name. The errors can also be:
    ///
    /// - `Untrusted`: it has not proved it. Nothing of the program has been sent.
    /// - `Refused`: it does not accept this kind of encryption, or the connection.
    /// - `Timeout`: it does not answer, or the board does not know the time yet.
    pub fn open(server: &str, port: u16) -> Result<Self, Error> {
        if Name::new(server).is_none() {
            return Err(Error::Invalid);
        }
        let connection = net::Connection::open(server, port)?;
        let start = Start {
            random: [random::bytes()?, random::bytes()?, random::bytes()?],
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
            is_ended: true,
        };
        connection.agree(&name, &start)?;
        connection.is_ended = false;
        Ok(connection)
    }

    /// Agrees on the keys with the server, and checks who it is.
    fn agree(&mut self, name: &Name, start: &Start) -> Result<(), Error> {
        let [secret, random, session] = &start.random;
        // All the messages so far, which both ends sign.
        let mut log = hello(name, &x25519::public_key(secret), random, session);
        self.send_record(HANDSHAKE, &log)?;

        let message = self.expect_message(SERVER_HELLO)?;
        let (cipher, other) = read_hello(content(&message), session)?;
        let shared = x25519::shared_key(secret, &other).ok_or(Error::Lost)?;
        log.extend(&message);
        let nothing = sha256(&[]);
        let first = extract(&[0; 32], &[0; 32]);
        let agreed = extract(&expand(&first, "derived", &nothing, 32), &shared);
        let now = sha256(&[&log]);
        let server_secret = expand(&agreed, "s hs traffic", &now, 32);
        let client_secret = expand(&agreed, "c hs traffic", &now, 32);
        self.change_reading(Keys::new(cipher, server_secret))?;
        self.writing = Some(Keys::new(cipher, client_secret));

        log.extend(self.expect_message(SERVER_OPTIONS)?);
        let (mut kind, mut message) = self.message()?;
        let mut is_asked = false;
        if kind == CERTIFICATE_REQUEST {
            is_asked = true;
            log.extend(&message);
            (kind, message) = self.message()?;
        }
        if kind != CERTIFICATE {
            return Err(Error::Lost);
        }
        log.extend(&message);
        let chain = read_certificates(content(&message)).ok_or(Error::Lost)?;
        let key = certificate::check(&chain, name, start.now, start.authorities);
        let key = key.ok_or(Error::Untrusted)?;

        // The certificate can be seen by anybody: the server has to prove that it is its own.
        let message = self.expect_message(PROOF)?;
        if !is_proved(&key, content(&message), &sha256(&[&log])) {
            return Err(Error::Untrusted);
        }
        log.extend(&message);

        let message = self.expect_message(FINISHED)?;
        if !is_equal(content(&message), &finish(&server_secret, &log)) {
            return Err(Error::Untrusted);
        }
        log.extend(&message);

        let last = extract(&expand(&agreed, "derived", &nothing, 32), &[0; 32]);
        let now = sha256(&[&log]);
        // Some equipment on the way only lets through what looks like the previous version.
        self.send_plain(CHANGE, &[1])?;
        if is_asked {
            // The board has no certificate.
            let message = [CERTIFICATE, 0, 0, 4, 0, 0, 0, 0];
            log.extend(message);
            self.send_record(HANDSHAKE, &message)?;
        }
        let mut message = vec![FINISHED, 0, 0, 32];
        message.extend(finish(&client_secret, &log));
        self.send_record(HANDSHAKE, &message)?;
        self.writing = Some(Keys::new(cipher, expand(&last, "c ap traffic", &now, 32)));
        self.change_reading(Keys::new(cipher, expand(&last, "s ap traffic", &now, 32)))
    }

    /// Sends all of `data`. It does not wait until it arrives.
    pub fn send(&mut self, data: &[u8]) -> Result<(), Error> {
        for part in data.chunks(MAX_RECORD) {
            if self
                .writing
                .as_ref()
                .is_some_and(|keys| keys.count >= MAX_RECORDS)
            {
                self.renew_writing()?;
            }
            self.send_record(DATA, part)?;
        }
        Ok(())
    }

    /// Waits until something arrives. Returns how many bytes, which may be fewer than those that fit in
    /// `buffer`: 0 means that the other end has said that it will not send anything else. If it closes
    /// without saying it, the error is `Lost`: somebody could have cut the connection.
    pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        while self.taken == self.data.len() {
            if self.is_ended || buffer.is_empty() {
                return Ok(0);
            }
            let (kind, data) = self.record()?;
            match kind {
                DATA if self.messages.is_empty() => (self.data, self.taken) = (data, 0),
                HANDSHAKE => {
                    self.add_message(&data)?;
                    while let Some((kind, message)) = take_message(&mut self.messages) {
                        self.attend(kind, content(&message))?;
                    }
                }
                // It says goodbye.
                ALERT if data.get(1) == Some(&0) => self.is_ended = true,
                _ => return Err(Error::Lost),
            }
        }
        let rest = &self.data[self.taken..];
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        self.taken += count;
        Ok(count)
    }

    /// Receives everything until the other end finishes.
    pub fn receive_to_end(&mut self) -> Result<Vec<u8>, Error> {
        let mut all = Vec::new();
        let mut buffer = vec![0; MAX_RECORD];
        loop {
            let count = self.receive(&mut buffer)?;
            if count == 0 {
                return Ok(all);
            }
            all.try_reserve(count).map_err(|_| Error::NoMemory)?;
            all.extend(&buffer[..count]);
        }
    }

    /// Messages that can come once everything is agreed.
    fn attend(&mut self, kind: u8, content: &[u8]) -> Result<(), Error> {
        match (kind, content) {
            // To agree sooner the next time. It is not used.
            (TICKET, _) => Ok(()),
            (KEY_UPDATE, &[is_asked @ 0..=1]) => {
                let keys = self.reading.as_ref().ok_or(Error::Lost)?.next();
                self.change_reading(keys)?;
                if is_asked == 1 {
                    self.renew_writing()?;
                }
                Ok(())
            }
            _ => Err(Error::Lost),
        }
    }

    pub(crate) fn renew_writing(&mut self) -> Result<(), Error> {
        self.send_record(HANDSHAKE, &[KEY_UPDATE, 0, 0, 1, 0])?;
        self.writing = self.writing.as_ref().map(Keys::next);
        Ok(())
    }

    /// The messages with the previous keys must have ended.
    fn change_reading(&mut self, keys: Keys) -> Result<(), Error> {
        if !self.messages.is_empty() {
            return Err(Error::Lost);
        }
        self.reading = Some(keys);
        Ok(())
    }

    fn send_record(&mut self, kind: u8, content: &[u8]) -> Result<(), Error> {
        let Some(keys) = &mut self.writing else {
            return self.send_plain(kind, content);
        };
        let data = seal_record(keys, kind, content);
        self.connection.send(&data)
    }

    fn send_plain(&mut self, kind: u8, content: &[u8]) -> Result<(), Error> {
        self.connection.send(&plain_record(kind, content))
    }

    /// Kind and content of the next record. If it fails with `Timeout`, it can be called again.
    fn record(&mut self) -> Result<(u8, Vec<u8>), Error> {
        loop {
            let record = open_record(&mut self.arrived, &mut self.reading, self.is_ended)?;
            if let Some(record) = record {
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

    /// The next message while agreeing, with its kind.
    fn message(&mut self) -> Result<(u8, Vec<u8>), Error> {
        loop {
            if let Some(message) = take_message(&mut self.messages) {
                return Ok(message);
            }
            match self.record()? {
                (HANDSHAKE, data) => self.add_message(&data)?,
                (ALERT, _) => return Err(Error::Refused),
                _ => return Err(Error::Lost),
            }
        }
    }

    fn expect_message(&mut self, expected: u8) -> Result<Vec<u8>, Error> {
        let (kind, message) = self.message()?;
        (kind == expected).then_some(message).ok_or(Error::Lost)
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
    /// Says goodbye, so that the other end knows that nobody has cut the connection.
    fn drop(&mut self) {
        if self.writing.is_some() {
            let _ = self.send_record(ALERT, &[1, 0]);
        }
    }
}

fn record_header(kind: u8, size: usize) -> [u8; HEADER_SIZE] {
    let [a, b] = TLS_1_2.to_be_bytes();
    let [high, low] = (size as u16).to_be_bytes();
    [kind, a, b, high, low]
}

/// A record without encryption, as it goes through the network.
fn plain_record(kind: u8, content: &[u8]) -> Vec<u8> {
    [&record_header(kind, content.len()), content].concat()
}

/// An encrypted one.
fn seal_record(keys: &mut Keys, kind: u8, content: &[u8]) -> Vec<u8> {
    // The real kind is hidden at the end.
    let mut data = Vec::with_capacity(content.len() + 1 + MAX_EXTRA);
    data.extend(content);
    data.push(kind);
    let size = data.len() + cipher::TAG_SIZE;
    let header = record_header(DATA, size);
    let nonce = keys.take_nonce();
    keys.cipher.seal(keys.key(), &nonce, &header, &mut data);
    data.splice(..0, header);
    data
}

/// Takes the next record, with its kind and its content, from what has arrived. `None` if it is not whole.
/// Without keys, it is not encrypted.
fn open_record(
    arrived: &mut Vec<u8>,
    keys: &mut Option<Keys>,
    is_agreeing: bool,
) -> Result<Option<(u8, Vec<u8>)>, Error> {
    loop {
        let Some((header, rest)) = arrived.split_first_chunk::<HEADER_SIZE>() else {
            return Ok(None);
        };
        let &[kind, 3, _, high, low] = header else {
            return Err(Error::Lost);
        };
        let header = *header;
        let size = usize::from(u16::from_be_bytes([high, low]));
        if size > MAX_RECORD + MAX_EXTRA {
            return Err(Error::Lost);
        }
        let Some(content) = rest.get(..size) else {
            return Ok(None);
        };
        let mut content = content.to_vec();
        arrived.drain(..HEADER_SIZE + size);
        let Some(keys) = keys else {
            return Ok(Some((kind, content)));
        };
        // Only for the equipment on the way: see `agree`.
        if kind == CHANGE && is_agreeing && content == [1] {
            continue;
        }
        let nonce = keys.take_nonce();
        if kind != DATA || !keys.cipher.open(keys.key(), &nonce, &header, &mut content) {
            return Err(Error::Lost);
        }
        // After the real kind, there can be zeros, which hide the size.
        let kind = loop {
            match content.pop() {
                Some(0) => {}
                Some(kind) => break kind,
                None => return Err(Error::Lost),
            }
        };
        if content.len() > MAX_RECORD {
            return Err(Error::Lost);
        }
        return Ok(Some((kind, content)));
    }
}

const MESSAGE_HEADER: usize = 4;

/// The next message, with its kind. `None` if there is not a whole one.
fn take_message(messages: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    let &[kind, a, b, c] = messages.first_chunk()?;
    let size = MESSAGE_HEADER + u32::from_be_bytes([0, a, b, c]) as usize;
    if messages.len() < size {
        return None;
    }
    Some((kind, messages.drain(..size).collect()))
}

/// With its kind and its size.
fn message(kind: u8, content: &[u8]) -> Vec<u8> {
    [&[kind], &sized(3, content)[..]].concat()
}

/// With its size in front, in a number of this many bytes.
fn sized(size: usize, data: &[u8]) -> Vec<u8> {
    let bytes = (data.len() as u32).to_be_bytes();
    [&bytes[4 - size..], data].concat()
}

/// A whole message without its kind and its size.
fn content(message: &[u8]) -> &[u8] {
    &message[MESSAGE_HEADER..]
}

/// The first message.
fn hello(name: &Name, key: &[u8; 32], random: &[u8; 32], session: &[u8; 32]) -> Vec<u8> {
    let sized = |data: &[u8]| sized(2, data);
    let numbers = |list: &[u16]| -> Vec<u8> { list.iter().flat_map(|n| n.to_be_bytes()).collect() };
    let mut extensions = Vec::new();
    let mut add = |kind: u16, content: &[u8]| {
        extensions.extend(kind.to_be_bytes());
        extensions.extend(sized(content));
    };
    if let Name::Dns(name) = name {
        add(
            SERVER_NAME,
            &sized(&[&[0], &sized(name.as_bytes())[..]].concat()),
        );
    }
    add(GROUPS, &sized(&numbers(&[X25519])));
    add(
        SCHEMES,
        &sized(&numbers(&ALL_SCHEMES.map(|(number, _)| number))),
    );
    add(VERSIONS, &[&[2], &TLS_1_3.to_be_bytes()[..]].concat());
    add(
        KEY_SHARE,
        &sized(&[&X25519.to_be_bytes(), &sized(key)[..]].concat()),
    );

    let mut content = TLS_1_2.to_be_bytes().to_vec();
    content.extend(random);
    content.push(session.len() as u8);
    content.extend(session);
    content.extend(sized(&numbers(&[CHACHA20_POLY1305, AES_128_GCM])));
    content.extend([1, 0]); // without compression
    content.extend(sized(&extensions));
    let size = (content.len() as u32).to_be_bytes();
    [&[CLIENT_HELLO], &size[1..], &content].concat()
}

/// Reads the numbers and the lists of the messages.
struct Parts<'a>(&'a [u8]);

impl<'a> Parts<'a> {
    fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(part)
    }

    /// A number of this many bytes.
    fn number(&mut self, size: usize) -> Option<usize> {
        let bytes = self.take(size)?;
        Some(bytes.iter().fold(0, |n, &byte| n << 8 | usize::from(byte)))
    }

    fn number16(&mut self) -> Option<u16> {
        self.number(2).map(|number| number as u16)
    }

    /// Something that has its size in front, in a number of this many bytes.
    fn sized(&mut self, size: usize) -> Option<&'a [u8]> {
        let size = self.number(size)?;
        self.take(size)
    }
}

/// What the server has chosen: how to encrypt, and its public key.
fn read_hello(content: &[u8], session: &[u8]) -> Result<(Cipher, [u8; 32]), Error> {
    /// Instead of a random number: it asks for something else, which there is not.
    const TRY_AGAIN: [u8; 32] =
        *b"\xCF\x21\xAD\x74\xE5\x9A\x61\x11\xBE\x1D\x8C\x02\x1E\x65\xB8\x91\
        \xC2\xA2\x11\x16\x7A\xBB\x8C\x5E\x07\x9E\x09\xE2\xC8\xA8\x33\x9C";
    let mut parts = Parts(content);
    let mut read = || {
        let version = parts.number16()?;
        let random = parts.take(32)?;
        let is_same = parts.sized(1)? == session;
        let cipher = parts.number16()?;
        let compression = parts.number(1)?;
        let (mut list, mut is_1_3, mut key) = (Parts(parts.sized(2)?), false, None);
        while !list.0.is_empty() {
            let kind = list.number16()?;
            let mut content = Parts(list.sized(2)?);
            match kind {
                VERSIONS => is_1_3 = content.number16()? == TLS_1_3,
                KEY_SHARE if random != TRY_AGAIN => {
                    let group = content.number16()?;
                    key = content
                        .sized(2)?
                        .try_into()
                        .ok()
                        .filter(|_| group == X25519);
                }
                _ => {}
            }
        }
        let is_right = version == TLS_1_2 && is_same && compression == 0 && parts.0.is_empty();
        is_right.then_some((cipher, is_1_3 && random != TRY_AGAIN, key))
    };
    let (cipher, is_accepted, key) = read().ok_or(Error::Lost)?;
    if !is_accepted {
        return Err(Error::Refused);
    }
    let cipher = match cipher {
        AES_128_GCM => Cipher::Aes128Gcm,
        CHACHA20_POLY1305 => Cipher::ChaCha20Poly1305,
        _ => return Err(Error::Lost),
    };
    Ok((cipher, key.ok_or(Error::Lost)?))
}

fn read_certificates(content: &[u8]) -> Option<Vec<&[u8]>> {
    let mut parts = Parts(content);
    let context = parts.sized(1)?;
    let mut list = Parts(parts.sized(3)?);
    let mut all = Vec::new();
    while !list.0.is_empty() {
        all.push(list.sized(3)?);
        let _extensions = list.sized(2)?;
    }
    (context.is_empty() && parts.0.is_empty()).then_some(all)
}

/// Whether the server has signed the messages so far with its key.
fn is_proved(key: &PublicKey, content: &[u8], log: &[u8; 32]) -> bool {
    let mut parts = Parts(content);
    let (Some(number), Some(signature), []) = (parts.number16(), parts.sized(2), parts.0) else {
        return false;
    };
    let scheme = ALL_SCHEMES.iter().find(|(other, _)| *other == number);
    let Some(&(_, scheme)) = scheme else {
        return false;
    };
    let is_allowed = match (scheme, key) {
        (Scheme::Pss(_), PublicKey::Rsa { .. }) => true,
        (Scheme::Ecdsa(hash), PublicKey::P256(_)) => hash == Hash::Sha256,
        (Scheme::Ecdsa(hash), PublicKey::P384(_)) => hash == Hash::Sha384,
        _ => false,
    };
    is_allowed && key.verify(scheme, &proof(log), signature)
}
