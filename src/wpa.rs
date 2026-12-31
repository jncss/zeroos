//! WPA2 key negotiation with a password (the "four-way handshake").
//!
//! The access point and the board prove that they know the password without sending it, and
//! agree on a key for the two of them. The access point also gives the key for messages to
//! everyone, and changes it from time to time. Here messages are only parsed and prepared.

use crate::crypto;
use alloc::vec::Vec;

const RSN: u8 = 48;
const VENDOR: u8 = 221;
const SUITE_TKIP: [u8; 4] = [0x00, 0x0F, 0xAC, 2];
const SUITE_CCMP: [u8; 4] = [0x00, 0x0F, 0xAC, 4];
const SUITE_PASSWORD: [u8; 4] = [0x00, 0x0F, 0xAC, 2];
const GROUP_KEY: [u8; 4] = [0x00, 0x0F, 0xAC, 1];

// Positions within a message.
const KIND: usize = 1;
const SIZE: usize = 2;
const DESCRIPTOR: usize = 4;
const INFO: usize = 5;
const REPLAY: usize = 9;
const NONCE: usize = 17;
const SEQUENCE: usize = 65;
const CODE: usize = 81;
const DATA_SIZE: usize = 97;
const DATA: usize = 99;

const KIND_KEY: u8 = 3;
const DESCRIPTOR_RSN: u8 = 2;

// Fields of INFO. Version 2 is the one that uses HMAC-SHA1 and AES.
const VERSION: u16 = 0b111;
const VERSION_2: u16 = 2;
const PAIR: u16 = 1 << 3;
const INSTALL: u16 = 1 << 6;
const NEEDS_ANSWER: u16 = 1 << 7;
const HAS_CODE: u16 = 1 << 8;
const SECURE: u16 = 1 << 9;
const ENCRYPTED: u16 = 1 << 12;
const FLAGS: u16 = PAIR | INSTALL | NEEDS_ANSWER | HAS_CODE | SECURE | ENCRYPTED;

/// Cipher of messages to everyone. That of the others is always CCMP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cipher {
    Tkip,
    Ccmp,
}

impl Cipher {
    fn key_size(self) -> usize {
        match self {
            Cipher::Tkip => 32,
            Cipher::Ccmp => 16,
        }
    }
}

/// Key that the chip must use.
#[derive(PartialEq)]
pub enum Key {
    Pair([u8; 16]),
    Group {
        index: u8,
        key: Vec<u8>,
        /// Number of the last packet sent with this key.
        sequence: [u8; 6],
    },
}

/// What to do after a message: first send the reply and then change the keys.
#[derive(Default)]
pub struct Outcome {
    pub reply: Option<Vec<u8>>,
    pub keys: Vec<Key>,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// What the access point says now is not what it announced: it may be an impostor.
    Mismatch,
}

/// Keys agreed on with the access point, and the random numbers they come from.
struct Session {
    access_nonce: [u8; 32],
    own_nonce: [u8; 32],
    keys: [u8; 48],
}

impl Session {
    /// Key used to sign the handshake messages.
    fn signing_key(&self) -> &[u8] {
        &self.keys[..16]
    }

    /// Key used in them to encrypt the other keys.
    fn wrapping_key(&self) -> &[u8; 16] {
        self.keys[16..].first_chunk().unwrap()
    }

    /// Key for the data.
    fn data_key(&self) -> [u8; 16] {
        *self.keys[32..].first_chunk().unwrap()
    }
}

pub struct Handshake {
    master_key: [u8; 32],
    own_address: [u8; 6],
    access_address: [u8; 6],
    group_cipher: Cipher,
    /// RSN element announced by the access point.
    announced: Vec<u8>,
    /// Handshake in progress, and the one already completed.
    pending: Option<Session>,
    active: Option<Session>,
    group_key: Option<(u8, Vec<u8>)>,
    /// Number of the last authentic message. Earlier ones are not accepted.
    replay: Option<u64>,
}

impl Handshake {
    /// `master_key` is the result of `master_key`. `announced` is the RSN element of the
    /// network. Returns `None` if the network does not accept WPA2 with a password and AES.
    pub fn new(
        master_key: [u8; 32],
        own_address: [u8; 6],
        access_address: [u8; 6],
        announced: &[u8],
    ) -> Option<Self> {
        Some(Self {
            master_key,
            own_address,
            access_address,
            group_cipher: accepted_cipher(announced)?,
            announced: announced.to_vec(),
            pending: None,
            active: None,
            group_key: None,
            replay: None,
        })
    }

    pub fn group_cipher(&self) -> Cipher {
        self.group_cipher
    }

    /// Whether the access point has already started the handshake.
    pub fn has_started(&self) -> bool {
        self.pending.is_some() || self.active.is_some()
    }

    /// Whether keys have already been agreed on.
    pub fn is_complete(&self) -> bool {
        self.active.is_some()
    }

    /// RSN element with the board's choices. It is sent when joining and during the
    /// handshake.
    pub fn own_element(&self) -> Vec<u8> {
        let group = match self.group_cipher {
            Cipher::Tkip => SUITE_TKIP,
            Cipher::Ccmp => SUITE_CCMP,
        };
        let mut element = Vec::from([RSN, 20, 1, 0]);
        element.extend(group);
        element.extend([1, 0]);
        element.extend(SUITE_CCMP);
        element.extend([1, 0]);
        element.extend(SUITE_PASSWORD);
        element.extend([0, 0]);
        element
    }

    /// Parses a message. As the standard requires, incorrect ones are ignored. `nonce`
    /// must be a random number, different each time.
    pub fn receive(&mut self, message: &[u8], nonce: [u8; 32]) -> Result<Outcome, Error> {
        let Some(message) = Message::parse(message) else {
            return Ok(Outcome::default());
        };
        if self.replay.is_some_and(|last| message.replay <= last) {
            return Ok(Outcome::default());
        }
        const FIRST: u16 = PAIR | NEEDS_ANSWER;
        const THIRD: u16 = PAIR | INSTALL | NEEDS_ANSWER | HAS_CODE | SECURE | ENCRYPTED;
        const GROUP: u16 = NEEDS_ANSWER | HAS_CODE | SECURE | ENCRYPTED;
        let outcome = match message.info & FLAGS {
            FIRST => Some(self.receive_first(&message, nonce)),
            THIRD => self.receive_third(&message)?,
            GROUP => self.receive_group(&message),
            _ => None,
        };
        Ok(outcome.unwrap_or_default())
    }

    /// Message 1: the access point sends its number. It is not signed, and so it does not
    /// touch anything already agreed on.
    fn receive_first(&mut self, message: &Message, nonce: [u8; 32]) -> Outcome {
        let is_repeated = self
            .pending
            .as_ref()
            .is_some_and(|session| session.access_nonce == message.nonce);
        if !is_repeated {
            self.pending = Some(self.new_session(message.nonce, nonce));
        }
        let session = self.pending.as_ref().unwrap();
        let info = PAIR | HAS_CODE;
        let element = self.own_element();
        Outcome {
            reply: Some(answer(session, message, info, &session.own_nonce, &element)),
            keys: Vec::new(),
        }
    }

    /// Message 3: the access point proves that it knows the password and gives the group
    /// key.
    fn receive_third(&mut self, message: &Message) -> Result<Option<Outcome>, Error> {
        let has_nonce = |session: &&Session| session.access_nonce == message.nonce;
        let pending = self.pending.as_ref().filter(has_nonce);
        let is_repeated = pending.is_none();
        let Some(session) = pending.or(self.active.as_ref().filter(has_nonce)) else {
            return Ok(None);
        };
        let Some(data) = message.open(session) else {
            return Ok(None);
        };
        self.replay = Some(message.replay);

        let info = PAIR | HAS_CODE | SECURE;
        let mut outcome = Outcome {
            reply: Some(answer(session, message, info, &[0; 32], &[])),
            keys: Vec::new(),
        };
        // If it is a repeat, it is only answered again. Installing again a key already in
        // use would reset its counters, and it could be decrypted (KRACK attack).
        if is_repeated {
            return Ok(Some(outcome));
        }
        if !elements(&data).any(|element| element == self.announced) {
            return Err(Error::Mismatch);
        }
        let Some(group) = self.group_key(message, &data) else {
            return Ok(None);
        };
        outcome.keys.push(Key::Pair(session.data_key()));
        outcome.keys.extend(self.new_group_key(group));
        self.active = self.pending.take();
        Ok(Some(outcome))
    }

    /// Change of the group key, once connected.
    fn receive_group(&mut self, message: &Message) -> Option<Outcome> {
        let session = self.active.as_ref()?;
        let data = message.open(session)?;
        let group = self.group_key(message, &data)?;
        let info = HAS_CODE | SECURE;
        let reply = answer(session, message, info, &[0; 32], &[]);
        self.replay = Some(message.replay);
        Some(Outcome {
            reply: Some(reply),
            keys: self.new_group_key(group).into_iter().collect(),
        })
    }

    /// Group key carried by an already decrypted message.
    fn group_key(&self, message: &Message, data: &[u8]) -> Option<Key> {
        const HEADER: usize = 8;
        let element = elements(data)
            .find(|element| element[0] == VENDOR && element[2..].starts_with(&GROUP_KEY))?;
        let index = element.get(6)? & 0b11;
        let key = element.get(HEADER..)?;
        (key.len() == self.group_cipher.key_size()).then(|| Key::Group {
            index,
            key: key.to_vec(),
            sequence: message.sequence,
        })
    }

    /// Returns the group key only if it is not the one already in use.
    fn new_group_key(&mut self, group: Key) -> Option<Key> {
        let Key::Group { index, key, .. } = &group else {
            return None;
        };
        let current = Some((*index, key.clone()));
        if self.group_key == current {
            return None;
        }
        self.group_key = current;
        Some(group)
    }

    fn new_session(&self, access_nonce: [u8; 32], own_nonce: [u8; 32]) -> Session {
        // Both sides must sort the data in the same way.
        let addresses = [self.own_address, self.access_address];
        let nonces = [own_nonce, access_nonce];
        let mut data = Vec::new();
        data.extend(addresses.iter().min().unwrap());
        data.extend(addresses.iter().max().unwrap());
        data.extend(nonces.iter().min().unwrap());
        data.extend(nonces.iter().max().unwrap());
        Session {
            access_nonce,
            own_nonce,
            keys: crypto::derive(&self.master_key, "Pairwise key expansion", &data),
        }
    }
}

/// Key derived from the password and the network name. It takes a few tens of ms.
pub fn master_key(password: &str, name: &str) -> [u8; 32] {
    crypto::password_key(password.as_bytes(), name.as_bytes())
}

struct Message<'a> {
    /// Whole message, without the padding that may follow it.
    bytes: &'a [u8],
    info: u16,
    replay: u64,
    nonce: [u8; 32],
    sequence: [u8; 6],
    code: [u8; 16],
    data: &'a [u8],
}

impl<'a> Message<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let size = u16::from_be_bytes(array(bytes, SIZE)?) as usize;
        let bytes = bytes.get(..4 + size)?;
        let info = u16::from_be_bytes(array(bytes, INFO)?);
        let data_size = u16::from_be_bytes(array(bytes, DATA_SIZE)?) as usize;
        let is_known = bytes[KIND] == KIND_KEY
            && bytes[DESCRIPTOR] == DESCRIPTOR_RSN
            && info & VERSION == VERSION_2;
        is_known.then_some(Self {
            bytes,
            info,
            replay: u64::from_be_bytes(array(bytes, REPLAY)?),
            nonce: array(bytes, NONCE)?,
            sequence: array(bytes, SEQUENCE)?,
            code: array(bytes, CODE)?,
            data: bytes.get(DATA..)?.get(..data_size)?,
        })
    }

    /// Checks the signature and decrypts the data.
    fn open(&self, session: &Session) -> Option<Vec<u8>> {
        let mut unsigned = self.bytes.to_vec();
        unsigned[CODE..CODE + 16].fill(0);
        let code = crypto::hmac_sha1(session.signing_key(), &unsigned);
        if !crypto::is_equal(&code[..16], &self.code) {
            return None;
        }
        crypto::unwrap_keys(session.wrapping_key(), self.data)
    }
}

/// Signed reply to a message.
fn answer(
    session: &Session,
    message: &Message,
    info: u16,
    nonce: &[u8; 32],
    data: &[u8],
) -> Vec<u8> {
    let mut reply = Vec::from([0; DATA]);
    reply[0] = 1; // version
    reply[KIND] = KIND_KEY;
    let size = (DATA - 4 + data.len()) as u16;
    reply[SIZE..][..2].copy_from_slice(&size.to_be_bytes());
    reply[DESCRIPTOR] = DESCRIPTOR_RSN;
    reply[INFO..][..2].copy_from_slice(&(info | VERSION_2).to_be_bytes());
    reply[REPLAY..][..8].copy_from_slice(&message.replay.to_be_bytes());
    reply[NONCE..][..32].copy_from_slice(nonce);
    reply[DATA_SIZE..][..2].copy_from_slice(&(data.len() as u16).to_be_bytes());
    reply.extend(data);
    let code = crypto::hmac_sha1(session.signing_key(), &reply);
    reply[CODE..][..16].copy_from_slice(&code[..16]);
    reply
}

/// Group cipher of the network, if it accepts WPA2 with a password and AES.
fn accepted_cipher(element: &[u8]) -> Option<Cipher> {
    /// The network requires protecting management messages, like WPA3.
    const NEEDS_PROTECTION: u16 = 1 << 6;
    if *element.first()? != RSN {
        return None;
    }
    let group = match array(element, 4)? {
        SUITE_TKIP => Cipher::Tkip,
        SUITE_CCMP => Cipher::Ccmp,
        _ => return None,
    };
    let (ciphers, rest) = suites(element.get(8..)?)?;
    let (methods, rest) = suites(rest)?;
    let options = array(rest, 0).map_or(0, u16::from_le_bytes);
    let is_accepted = ciphers.contains(&SUITE_CCMP)
        && methods.contains(&SUITE_PASSWORD)
        && options & NEEDS_PROTECTION == 0;
    is_accepted.then_some(group)
}

/// List preceded by the number of elements. Also returns what follows.
fn suites(data: &[u8]) -> Option<(&[[u8; 4]], &[u8])> {
    let count = u16::from_le_bytes(array(data, 0)?) as usize;
    let (list, rest) = data[2..].split_at_checked(count * 4)?;
    Some((list.as_chunks().0, rest))
}

/// Elements of a list: type, size and content. They are returned whole.
pub fn elements(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = data;
    core::iter::from_fn(move || {
        let size = 2 + *rest.get(1)? as usize;
        let (element, next) = rest.split_at_checked(size)?;
        rest = next;
        Some(element)
    })
}

fn array<const N: usize>(data: &[u8], start: usize) -> Option<[u8; N]> {
    data.get(start..)?.first_chunk().copied()
}
