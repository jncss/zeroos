//! The other end of the encrypted connections (TLS 1.3): what a server needs so that browsers can come in with
//! `https`.
//!
//! It does not touch the network: whoever uses it gives it what arrives, and sends what it leaves in
//! `outgoing`. This way, the same program can attend to many at once.

use super::{
    AES_128_GCM, ALERT, CERTIFICATE, CHACHA20_POLY1305, CHANGE, CLIENT_HELLO, DATA, FINISHED,
    HANDSHAKE, KEY_SHARE, KEY_UPDATE, Keys, MAX_MESSAGE, MAX_RECORD, MAX_RECORDS, P256, PROOF,
    Parts, SCHEMES, SERVER_HELLO, SERVER_NAME, SERVER_OPTIONS, Secret, TLS_1_2, TLS_1_3, VERSIONS,
    X25519, content,
    crypto::{is_equal, sha256},
    expand, extract, finish, message, open_record, plain_record, proof, seal_record, sized,
    take_message, x25519,
};
use crate::{
    Error,
    tls::{
        cipher::Cipher,
        issuer::Identity,
        p256::{PrivateKey, signature_to_der},
    },
};
use alloc::{rc::Rc, string::String, vec::Vec};

/// Of all that can be used to sign, what the keys of `Identity` do.
const ECDSA_P256_SHA256: u16 = 0x0403;
/// The first message of a browser takes up about 2 KiB.
const MAX_HELLO: usize = 16 << 10;
/// What can be waiting to be sent when something else arrives: somebody could ask for answers and not take
/// them.
const MAX_OUTGOING: usize = 256 << 10;

/// Why the connection is over, for the other end.
const NOT_EXPECTED: u8 = 10;
const NOT_DECRYPTED: u8 = 20;
const NOTHING_IN_COMMON: u8 = 40;
const WRONG: u8 = 50;
const OTHER_VERSION: u8 = 70;

/// An encrypted connection with somebody that has come.
pub struct Session {
    identities: Vec<Rc<Identity>>,
    random: [[u8; 32]; 2],
    stage: Stage,
    /// The name that it asked for. It is empty if it did not say it.
    name: String,
    arrived: Vec<u8>,
    messages: Vec<u8>,
    reading: Option<Keys>,
    writing: Option<Keys>,
    /// What has to be sent. Whoever sends it has to take it away from here.
    pub outgoing: Vec<u8>,
    is_ended: bool,
}

enum Stage {
    /// Nothing has been agreed yet.
    Start,
    /// It still has to confirm it: what it has to say, and the key to read what comes after that.
    Confirming {
        expected: Secret,
        next: Secret,
    },
    Ready,
    Failed,
}

/// What the first message says.
struct Hello<'a> {
    session: &'a [u8],
    cipher: Cipher,
    name: String,
    share: Share,
}

/// What the other end gives to agree on a key: its public part.
#[derive(Clone, Copy)]
enum Share {
    X25519([u8; 32]),
    P256([u8; 65]),
}

impl Share {
    /// What has to be sent back, with the kind in front, and the key that the two get. `None` if it is wrong.
    fn agree(&self, secret: &[u8; 32]) -> Option<(Vec<u8>, Secret)> {
        let (kind, own, shared) = match self {
            Self::X25519(other) => {
                let own = x25519::public_key(secret).to_vec();
                (X25519, own, x25519::shared_key(secret, other)?)
            }
            Self::P256(other) => {
                let secret = PrivateKey::from_bytes(secret)?;
                (
                    P256,
                    secret.public_key().to_vec(),
                    secret.shared_key(other)?,
                )
            }
        };
        Some(([&kind.to_be_bytes(), &sized(2, &own)[..]].concat(), shared))
    }
}

impl Session {
    /// Of the `identities`, it uses the first one that has the name that is asked for or, if there is none, the
    /// first one. `random` must be new each time, and nobody else must see it: two times `random::bytes`.
    pub fn new(identities: Vec<Rc<Identity>>, random: [[u8; 32]; 2]) -> Self {
        Self {
            identities,
            random,
            stage: Stage::Start,
            name: String::new(),
            arrived: Vec::new(),
            messages: Vec::new(),
            reading: None,
            writing: None,
            outgoing: Vec::new(),
            is_ended: false,
        }
    }

    /// Takes what has arrived from the network, and returns what the other end says with it: often nothing,
    /// because it is not whole yet, or because it is only for the two to agree.
    ///
    /// If it fails, the connection is over, but `outgoing` may have something that tells why.
    pub fn receive(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        let result = self.take(data);
        result.map_err(|(reason, error)| {
            if !matches!(self.stage, Stage::Failed) && reason != 0 {
                self.add_record(ALERT, &[2, reason]);
            }
            self.stage = Stage::Failed;
            error
        })
    }

    /// Encrypts something for the other end. Before `is_ready`, it does nothing.
    pub fn send(&mut self, data: &[u8]) {
        if !self.is_ready() {
            return;
        }
        for part in data.chunks(MAX_RECORD) {
            if self
                .writing
                .as_ref()
                .is_some_and(|keys| keys.count >= MAX_RECORDS)
            {
                self.renew_writing();
            }
            self.add_record(DATA, part);
        }
    }

    /// Tells that nothing else will be sent: without it, the other end could think that somebody has cut the
    /// connection.
    pub fn close(&mut self) {
        if self.is_ready() {
            self.add_record(ALERT, &[1, 0]);
            self.writing = None;
            self.stage = Stage::Failed;
        }
    }

    /// Whether the two have agreed, and `send` can be used.
    pub fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Ready)
    }

    /// Whether the other end has said that it will not send anything else.
    pub fn is_ended(&self) -> bool {
        self.is_ended
    }

    /// The name of the server that was asked for, or nothing.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn take(&mut self, data: &[u8]) -> Result<Vec<u8>, (u8, Error)> {
        let lost = |reason| (reason, Error::Lost);
        if matches!(self.stage, Stage::Failed) || self.outgoing.len() > MAX_OUTGOING {
            return Err(lost(0));
        }
        let mut result = Vec::new();
        if self.is_ended {
            return Ok(result);
        }
        self.arrived.extend(data);
        loop {
            let is_agreeing = !self.is_ready();
            let record = open_record(&mut self.arrived, &mut self.reading, is_agreeing);
            let record = record.map_err(|_| match self.reading {
                Some(_) => lost(NOT_DECRYPTED),
                None => lost(WRONG),
            });
            let Some((kind, data)) = record? else {
                return Ok(result);
            };
            match kind {
                DATA if !is_agreeing && self.messages.is_empty() => result.extend(data),
                HANDSHAKE => {
                    let limit = if is_agreeing { MAX_HELLO } else { MAX_MESSAGE };
                    if data.is_empty() || self.messages.len() + data.len() > limit {
                        return Err(lost(WRONG));
                    }
                    self.messages.extend(data);
                    while let Some((kind, message)) = take_message(&mut self.messages) {
                        self.attend(kind, &message)?;
                    }
                }
                ALERT if data.get(1) == Some(&0) => {
                    self.is_ended = true;
                    return Ok(result);
                }
                // It does not want to go on: for example, because it does not trust the authority.
                ALERT => return Err((0, Error::Refused)),
                _ => return Err(lost(NOT_EXPECTED)),
            }
        }
    }

    fn attend(&mut self, kind: u8, message: &[u8]) -> Result<(), (u8, Error)> {
        let lost = |reason| (reason, Error::Lost);
        // What comes with the next keys cannot be in the same record.
        let is_last = self.messages.is_empty();
        match (&self.stage, kind) {
            (Stage::Start, CLIENT_HELLO) if is_last => self.agree(message),
            (Stage::Confirming { expected, next }, FINISHED) if is_last => {
                if !is_equal(content(message), expected) {
                    return Err(lost(NOT_DECRYPTED));
                }
                let keys = self.reading.as_ref();
                let cipher = keys.map(|keys| keys.cipher).ok_or(lost(WRONG))?;
                self.reading = Some(Keys::new(cipher, *next));
                self.stage = Stage::Ready;
                Ok(())
            }
            (Stage::Ready, KEY_UPDATE) if is_last => {
                let &[is_asked @ 0..=1] = content(message) else {
                    return Err(lost(WRONG));
                };
                self.reading = self.reading.as_ref().map(Keys::next);
                if is_asked == 1 {
                    self.renew_writing();
                }
                Ok(())
            }
            _ => Err(lost(NOT_EXPECTED)),
        }
    }

    /// Answers the first message: with everything that the other end needs.
    fn agree(&mut self, first: &[u8]) -> Result<(), (u8, Error)> {
        let hello = read_hello(content(first))?;
        let nothing = (NOTHING_IN_COMMON, Error::Refused);
        let identity = self.identities.iter();
        let identity = identity.clone().find(|one| one.is_for(&hello.name));
        let identity = identity.or(self.identities.first()).ok_or(nothing)?;
        let identity = identity.clone();
        let [secret, random] = &self.random;
        let (key, shared) = hello.share.agree(secret).ok_or((WRONG, Error::Lost))?;

        let cipher = match hello.cipher {
            Cipher::Aes128Gcm => AES_128_GCM,
            Cipher::ChaCha20Poly1305 => CHACHA20_POLY1305,
        };
        let extensions = [
            &VERSIONS.to_be_bytes(),
            &sized(2, &TLS_1_3.to_be_bytes())[..],
            &KEY_SHARE.to_be_bytes(),
            &sized(2, &key),
        ]
        .concat();
        let answer = [
            &TLS_1_2.to_be_bytes(),
            &random[..],
            &sized(1, hello.session),
            &cipher.to_be_bytes(),
            &[0],
            &sized(2, &extensions),
        ]
        .concat();
        let mut log = first.to_vec();
        let answer = message(SERVER_HELLO, &answer);
        log.extend(&answer);
        self.add_record(HANDSHAKE, &answer);
        // Some equipment on the way only lets through what looks like the previous version.
        self.add_record(CHANGE, &[1]);

        let none = sha256(&[]);
        let agreed = extract(
            &expand(&extract(&[0; 32], &[0; 32]), "derived", &none, 32),
            &shared,
        );
        let now = sha256(&[&log]);
        let server_secret = expand(&agreed, "s hs traffic", &now, 32);
        let client_secret = expand(&agreed, "c hs traffic", &now, 32);
        self.writing = Some(Keys::new(hello.cipher, server_secret));
        self.reading = Some(Keys::new(hello.cipher, client_secret));

        let start = log.len();
        log.extend(message(SERVER_OPTIONS, &[0, 0]));
        let chain = identity.chain.iter();
        // None of them has anything to add.
        let chain: Vec<_> = chain
            .flat_map(|one| [sized(3, one), sized(2, &[])].concat())
            .collect();
        log.extend(message(
            CERTIFICATE,
            &[&[0], &sized(3, &chain)[..]].concat(),
        ));
        let signature = identity.key.sign(&proof(&sha256(&[&log])));
        let signature = sized(2, &signature_to_der(&signature));
        let signature = [&ECDSA_P256_SHA256.to_be_bytes(), &signature[..]].concat();
        log.extend(message(PROOF, &signature));
        log.extend(message(FINISHED, &finish(&server_secret, &log)));
        for part in log[start..].chunks(MAX_RECORD) {
            self.add_record(HANDSHAKE, part);
        }

        let last = extract(&expand(&agreed, "derived", &none, 32), &[0; 32]);
        let now = sha256(&[&log]);
        self.writing = Some(Keys::new(
            hello.cipher,
            expand(&last, "s ap traffic", &now, 32),
        ));
        self.stage = Stage::Confirming {
            expected: finish(&client_secret, &log),
            next: expand(&last, "c ap traffic", &now, 32),
        };
        self.name = hello.name;
        Ok(())
    }

    fn renew_writing(&mut self) {
        self.add_record(HANDSHAKE, &message(KEY_UPDATE, &[0]));
        self.writing = self.writing.as_ref().map(Keys::next);
    }

    fn add_record(&mut self, kind: u8, content: &[u8]) {
        let record = match &mut self.writing {
            Some(keys) => seal_record(keys, kind, content),
            None => plain_record(kind, content),
        };
        self.outgoing.extend(record);
    }
}

fn read_hello(content: &[u8]) -> Result<Hello<'_>, (u8, Error)> {
    let mut parts = Parts(content);
    let numbers = |list: &[u8]| -> Option<Vec<u16>> {
        let list = list.as_chunks();
        let all = list.0.iter().map(|&two| u16::from_be_bytes(two));
        list.1.is_empty().then(|| all.collect())
    };
    let (mut is_1_3, mut can_sign, mut share, mut name) = (false, false, None, String::new());
    let mut read = || {
        let version = parts.number16()?;
        let _random = parts.take(32)?;
        let session = parts.sized(1)?;
        let ciphers = numbers(parts.sized(2)?)?;
        let compression = parts.sized(1)?;
        let mut list = match parts.0.is_empty() {
            true => Parts(&[]),
            false => Parts(parts.sized(2)?),
        };
        let mut kinds = Vec::new();
        while !list.0.is_empty() {
            let kind = list.number16()?;
            let mut content = Parts(list.sized(2)?);
            if kinds.contains(&kind) {
                return None;
            }
            kinds.push(kind);
            match kind {
                VERSIONS => is_1_3 = numbers(content.sized(1)?)?.contains(&TLS_1_3),
                SCHEMES => can_sign = numbers(content.sized(2)?)?.contains(&ECDSA_P256_SHA256),
                SERVER_NAME => {
                    let mut names = Parts(content.sized(2)?);
                    while !names.0.is_empty() {
                        let is_name = names.number(1)? == 0;
                        let text = str::from_utf8(names.sized(2)?).ok()?;
                        if is_name {
                            name = text.to_ascii_lowercase();
                        }
                    }
                }
                KEY_SHARE => {
                    let mut keys = Parts(content.sized(2)?);
                    while !keys.0.is_empty() {
                        let (group, one) = (keys.number16()?, keys.sized(2)?);
                        match group {
                            X25519 => share = Some(Share::X25519(one.try_into().ok()?)),
                            P256 if share.is_none() => {
                                share = Some(Share::P256(one.try_into().ok()?));
                            }
                            _ => {}
                        }
                    }
                }
                _ => continue,
            }
            if !content.0.is_empty() {
                return None;
            }
        }
        let is_right = version == TLS_1_2
            && session.len() <= 32
            && compression.contains(&0)
            && parts.0.is_empty();
        is_right.then_some((session, ciphers))
    };
    let (session, ciphers) = read().ok_or((WRONG, Error::Lost))?;
    if !is_1_3 {
        return Err((OTHER_VERSION, Error::Refused));
    }
    let nothing = (NOTHING_IN_COMMON, Error::Refused);
    // The board does not have instructions for AES: the first one is much faster.
    let cipher = match &ciphers {
        ciphers if ciphers.contains(&CHACHA20_POLY1305) => Cipher::ChaCha20Poly1305,
        ciphers if ciphers.contains(&AES_128_GCM) => Cipher::Aes128Gcm,
        _ => return Err(nothing),
    };
    if !can_sign {
        return Err(nothing);
    }
    Ok(Hello {
        session,
        cipher,
        name,
        // All those that are in use send at least one of them.
        share: share.ok_or(nothing)?,
    })
}
