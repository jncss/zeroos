//! Making certificates: an authority of one's own, for the names at home, and what has to be sent to one of
//! the known authorities so that it gives a certificate.

use super::{
    certificate::{Certificate, Name},
    crypto::sha256,
    der::{self, BITS, BOOLEAN, BYTES, IDENTIFIER, SEQUENCE, piece, positive},
    p256::{PrivateKey, signature_to_der},
};
use crate::{
    base64::decode,
    calendar::{DAY, Date},
};
use alloc::{format, string::String, vec::Vec};

/// An authority is for ten years, and the certificates that it gives, for one: phones do not accept those that
/// are for much longer.
const AUTHORITY_DAYS: u64 = 3_650;
const CERTIFICATE_DAYS: u64 = 365;

const SET: u8 = 0x31;
const TEXT: u8 = 0x0C;
const DNS: u8 = 0x82;
const ADDRESS: u8 = 0x87;

const COMMON_NAME: &[u8] = b"\x55\x04\x03";
const ECDSA_SHA256: &[u8] = b"\x2A\x86\x48\xCE\x3D\x04\x03\x02";
const ELLIPTIC: &[u8] = b"\x2A\x86\x48\xCE\x3D\x02\x01";
const P256: &[u8] = b"\x2A\x86\x48\xCE\x3D\x03\x01\x07";
const SERVERS: &[u8] = b"\x2B\x06\x01\x05\x05\x07\x03\x01";
const WANTED_EXTENSIONS: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x0E";

/// Kinds of extensions.
const OWN_KEY: &[u8] = b"\x55\x1D\x0E";
const USAGE: &[u8] = b"\x55\x1D\x0F";
const NAMES: &[u8] = b"\x55\x1D\x11";
const AUTHORITY: &[u8] = b"\x55\x1D\x13";
const LIMITS: &[u8] = b"\x55\x1D\x1E";
const KEY_OF_ISSUER: &[u8] = b"\x55\x1D\x23";
const PURPOSES: &[u8] = b"\x55\x1D\x25";

/// Who a server is: its private key, and the certificates that prove that it is its own.
pub struct Identity {
    pub(super) key: PrivateKey,
    /// The one of the server is the first one.
    pub(super) chain: Vec<Vec<u8>>,
}

impl Identity {
    /// From the certificates that an authority gives, as text (PEM). `None` if they are wrong, or the first one
    /// is not for this key.
    pub fn from_pem(key: PrivateKey, text: &str) -> Option<Self> {
        let mut chain = Vec::new();
        for part in text.split("-----BEGIN CERTIFICATE-----").skip(1) {
            let (content, _) = part.split_once("-----END CERTIFICATE-----")?;
            let letters: String = content.split_ascii_whitespace().collect();
            chain.push(decode(&letters)?);
        }
        Self::new(key, chain)
    }

    fn new(key: PrivateKey, chain: Vec<Vec<u8>>) -> Option<Self> {
        let own = Certificate::read(chain.first()?)?;
        let is_right = own.key == public_key(&key);
        is_right.then_some(Self { key, chain })
    }

    /// The first and the last second in which it works, since the start of 1970.
    pub fn valid(&self) -> [u64; 2] {
        let own = Certificate::read(&self.chain[0]);
        own.map_or([0; 2], |own| own.valid)
    }

    /// The certificates, as they are sent.
    pub fn chain(&self) -> &[Vec<u8>] {
        &self.chain
    }

    /// Whether it is that of a server with this name.
    pub fn is_for(&self, server: &str) -> bool {
        let own = Certificate::read(&self.chain[0]);
        let name = Name::new(server);
        own.zip(name).is_some_and(|(own, name)| own.is_of(&name))
    }
}

/// Gives certificates to servers, which are good for whoever has added it to the authorities that they trust.
///
/// Its key must be kept well: with it, anybody could pass for any server of its domains. Not for others: that
/// is what the domains are for.
pub struct Authority {
    key: PrivateKey,
    certificate: Vec<u8>,
}

impl Authority {
    /// Creates one. It can only give certificates for names that end in one of the `domains`, such as `local`.
    /// `name` is how people will see it, and it should be different from that of any other. `now` is in seconds
    /// since the start of 1970.
    pub fn new(key: PrivateKey, name: &str, domains: &[&str], now: u64) -> Self {
        let limit = |kind, content: &[u8]| piece(SEQUENCE, &[&piece(kind, &[content])]);
        let allowed: Vec<_> = domains
            .iter()
            .flat_map(|domain| limit(DNS, domain.as_bytes()))
            .collect();
        // No address at all: neither those of 4 bytes nor those of 16, each one with its mask.
        let denied = [limit(ADDRESS, &[0; 8]), limit(ADDRESS, &[0; 32])].concat();
        let extensions = [
            extension(
                AUTHORITY,
                true,
                &[&piece(BOOLEAN, &[&[0xFF]]), &positive(&[])],
            ),
            // Only to sign certificates, and only those of servers.
            extension_of(USAGE, true, &piece(BITS, &[&[2, 0x04]])),
            extension(PURPOSES, false, &[&piece(IDENTIFIER, &[SERVERS])]),
            extension(
                LIMITS,
                true,
                &[&piece(0xA0, &[&allowed]), &piece(0xA1, &[&denied])],
            ),
            extension_of(OWN_KEY, false, &piece(BYTES, &[&identifier(&key)])),
        ]
        .concat();
        let subject = subject(name);
        let valid = [now.saturating_sub(DAY), now + AUTHORITY_DAYS * DAY];
        let serial = serial(&[&public_key(&key)]);
        let certificate = certificate(&key, &serial, &subject, valid, &subject, &key, &extensions);
        Self { key, certificate }
    }

    /// One that was created before, from its key and its certificate. `None` if they do not go together.
    pub fn from_parts(key: PrivateKey, certificate: Vec<u8>) -> Option<Self> {
        let is_right = Certificate::read(&certificate)?.key == public_key(&key);
        is_right.then_some(Self { key, certificate })
    }

    /// It has to be kept secret.
    pub fn key(&self) -> &PrivateKey {
        &self.key
    }

    /// What has to be added to the authorities that the computers and phones trust. It is not secret.
    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }

    /// Gives a certificate to the server with these names, for one year. `key` is the one of the server: a new
    /// one each time.
    pub fn issue(&self, key: PrivateKey, names: &[&str], now: u64) -> Option<Identity> {
        let own = Certificate::read(&self.certificate)?;
        let start = now.saturating_sub(DAY).max(own.valid[0]);
        let end = (now + CERTIFICATE_DAYS * DAY).min(own.valid[1]);
        let issuer = piece(0x80, &[&identifier(&self.key)]);
        let extensions = [
            extension(AUTHORITY, true, &[]),
            extension_of(USAGE, true, &piece(BITS, &[&[7, 0x80]])),
            extension(PURPOSES, false, &[&piece(IDENTIFIER, &[SERVERS])]),
            names_extension(names),
            extension(KEY_OF_ISSUER, false, &[&issuer]),
        ]
        .concat();
        let serial = serial(&[&public_key(&key), &now.to_be_bytes()]);
        let subject = subject("ZeroOS");
        let valid = [start, end];
        let data = certificate(
            &self.key,
            &serial,
            own.subject,
            valid,
            &subject,
            &key,
            &extensions,
        );
        Identity::new(key, [data].into())
    }
}

/// What an authority needs to give a certificate for these names to who has this key (PKCS #10).
pub fn request(key: &PrivateKey, names: &[&str]) -> Vec<u8> {
    let extensions = piece(SEQUENCE, &[&names_extension(names)]);
    let wanted = [
        piece(IDENTIFIER, &[WANTED_EXTENSIONS]),
        piece(SET, &[&extensions]),
    ];
    let wanted = piece(SEQUENCE, &[&wanted[0], &wanted[1]]);
    let content = [
        positive(&[]),
        // Nobody: the names are enough.
        piece(SEQUENCE, &[]),
        public_key(key),
        piece(0xA0, &[&wanted]),
    ]
    .concat();
    sign(key, &piece(SEQUENCE, &[&content]))
}

fn certificate(
    issuer_key: &PrivateKey,
    serial: &[u8],
    issuer: &[u8],
    valid: [u64; 2],
    subject: &[u8],
    key: &PrivateKey,
    extensions: &[u8],
) -> Vec<u8> {
    let [start, end] = valid.map(time);
    let version = piece(0xA0, &[&positive(&[2])]);
    let extensions = piece(0xA3, &[&piece(SEQUENCE, &[extensions])]);
    let content = piece(
        SEQUENCE,
        &[
            &version,
            &positive(serial),
            &scheme(),
            issuer,
            &piece(SEQUENCE, &[&start, &end]),
            subject,
            &public_key(key),
            &extensions,
        ],
    );
    sign(issuer_key, &content)
}

/// Adds the signature.
fn sign(key: &PrivateKey, content: &[u8]) -> Vec<u8> {
    let signature = signature_to_der(&key.sign(&[content]));
    piece(
        SEQUENCE,
        &[content, &scheme(), &piece(BITS, &[&[0], &signature])],
    )
}

fn scheme() -> Vec<u8> {
    piece(SEQUENCE, &[&piece(IDENTIFIER, &[ECDSA_SHA256])])
}

fn public_key(key: &PrivateKey) -> Vec<u8> {
    let kind = [ELLIPTIC, P256].map(|kind| piece(IDENTIFIER, &[kind]));
    let kind = piece(SEQUENCE, &[&kind[0], &kind[1]]);
    piece(SEQUENCE, &[&kind, &piece(BITS, &[&[0], &key.public_key()])])
}

/// To tell apart the keys of authorities with the same name.
fn identifier(key: &PrivateKey) -> [u8; 20] {
    let digest = sha256(&[&key.public_key()]);
    core::array::from_fn(|i| digest[i])
}

/// A number that no other certificate of the same authority has.
fn serial(parts: &[&[u8]]) -> [u8; 16] {
    let digest = sha256(parts);
    core::array::from_fn(|i| digest[i])
}

fn subject(name: &str) -> Vec<u8> {
    let name = [
        piece(IDENTIFIER, &[COMMON_NAME]),
        piece(TEXT, &[name.as_bytes()]),
    ];
    let name = piece(SEQUENCE, &[&name[0], &name[1]]);
    piece(SEQUENCE, &[&piece(SET, &[&name])])
}

fn names_extension(names: &[&str]) -> Vec<u8> {
    let names = names.iter().map(|name| piece(DNS, &[name.as_bytes()]));
    extension(NAMES, false, &[&names.collect::<Vec<_>>().concat()])
}

/// With a list inside.
fn extension(kind: &[u8], is_critical: bool, parts: &[&[u8]]) -> Vec<u8> {
    extension_of(kind, is_critical, &piece(SEQUENCE, parts))
}

fn extension_of(kind: &[u8], is_critical: bool, content: &[u8]) -> Vec<u8> {
    let critical = if is_critical {
        piece(BOOLEAN, &[&[0xFF]])
    } else {
        Vec::new()
    };
    let kind = piece(IDENTIFIER, &[kind]);
    piece(SEQUENCE, &[&kind, &critical, &piece(BYTES, &[content])])
}

fn time(seconds: u64) -> Vec<u8> {
    let Date {
        year,
        month,
        day,
        hour,
        minute,
        second,
    } = Date::new(seconds);
    let rest = format!("{month:02}{day:02}{hour:02}{minute:02}{second:02}Z");
    // With only two digits, 50 is 1950.
    match year {
        1950..2050 => piece(
            der::UTC_TIME,
            &[format!("{:02}{rest}", year % 100).as_bytes()],
        ),
        _ => piece(der::TIME, &[format!("{year:04}{rest}").as_bytes()]),
    }
}
