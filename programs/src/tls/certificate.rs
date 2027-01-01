//! Certificates (X.509): who a public key belongs to, according to an authority that signs it. A server
//! gives its own and those that lead to an authority that is in the list.
//!
//! Whether a certificate has been revoked is not checked: that means asking somebody else.

use super::{
    authorities::Authorities,
    der::{self, Reader},
    hash::Hash,
    signature::{PublicKey, Scheme},
};
use crate::calendar::{DAY, days_until, month_days};
use alloc::{vec, vec::Vec};
use core::net::Ipv4Addr;

/// More than any server needs.
const MAX_CERTIFICATES: usize = 10;
/// Signatures that are checked for a server, which could send many on purpose.
const MAX_CHECKS: usize = 20;

pub struct Certificate<'a> {
    /// What the signature covers.
    signed: &'a [u8],
    scheme: Option<Scheme>,
    signature: &'a [u8],
    issuer: &'a [u8],
    pub subject: &'a [u8],
    /// First and last second, since the start of 1970.
    pub valid: [u64; 2],
    /// It may be of a kind that is not known.
    pub key: &'a [u8],
    extensions: Extensions<'a>,
}

#[derive(Default)]
struct Extensions<'a> {
    /// Names of servers, and other things.
    names: Option<Reader<'a>>,
    /// Whether it is an authority, and how many more there can be below.
    authority: Option<(bool, Option<usize>)>,
    usage: Option<u8>,
    purposes: Option<Reader<'a>>,
    /// Names that it can sign, and that it cannot.
    limits: Option<[Option<Reader<'a>>; 2]>,
}

const CAN_SIGN_DATA: u8 = 0x80;
const CAN_SIGN_CERTIFICATES: u8 = 0x04;
const ANY_PURPOSE: &[u8] = b"\x55\x1D\x25\x00";
const SERVERS: &[u8] = b"\x2B\x06\x01\x05\x05\x07\x03\x01";

/// Kinds of names.
const DNS: u8 = 0x82;
const ADDRESS: u8 = 0x87;

/// Who a certificate has to belong to.
pub enum Name<'a> {
    Dns(&'a str),
    Address([u8; 4]),
}

impl<'a> Name<'a> {
    /// `None` if it cannot be a server.
    pub fn new(server: &'a str) -> Option<Self> {
        if let Ok(address) = server.parse::<Ipv4Addr>() {
            return Some(Self::Address(address.octets()));
        }
        let name = server.strip_suffix('.').unwrap_or(server);
        let is_right = |label: &str| {
            let is_right = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_';
            (1..=63).contains(&label.len()) && label.bytes().all(is_right)
        };
        (name.len() <= 253 && name.split('.').all(is_right)).then_some(Self::Dns(name))
    }

    /// Whether one of those in a certificate is this one. `*` stands for the first part.
    fn is_in(&self, mut names: Reader) -> Option<bool> {
        let mut is_found = false;
        while !names.is_empty() {
            let (kind, other) = names.next()?;
            is_found |= match (self, kind) {
                (Self::Address(address), ADDRESS) => address == other,
                (Self::Dns(name), DNS) => match (other.strip_prefix(b"*."), name.split_once('.')) {
                    (Some(other), Some((_, parent))) => {
                        other.contains(&b'.') && parent.as_bytes().eq_ignore_ascii_case(other)
                    }
                    (Some(_), None) => false,
                    (None, _) => name.as_bytes().eq_ignore_ascii_case(other),
                },
                _ => false,
            };
        }
        Some(is_found)
    }

    /// Whether the limits of an authority let it sign this one.
    fn is_within(&self, [allowed, denied]: [Option<Reader>; 2]) -> Option<bool> {
        // For each list: whether there are names of this kind, and whether this one is there.
        let search = |list: Option<Reader>| {
            let (mut is_kind, mut is_found) = (false, false);
            let mut list = list.unwrap_or(Reader(&[]));
            while !list.is_empty() {
                let (kind, limit) = list.enter(der::SEQUENCE)?.next()?;
                match (self, kind) {
                    (Self::Address(address), ADDRESS) => {
                        is_kind = true;
                        // Address and mask. Those of IPv6 are longer.
                        if let Some((limit, mask)) = limit.split_at_checked(4)
                            && mask.len() == 4
                        {
                            let mut parts = address.iter().zip(limit).zip(mask);
                            is_found |= parts.all(|((a, b), mask)| a & mask == b & mask);
                        }
                    }
                    (Self::Dns(name), DNS) => {
                        is_kind = true;
                        let limit = limit.strip_prefix(b".").unwrap_or(limit);
                        let name = name.as_bytes();
                        // Itself, or anything below.
                        let start = name.len().checked_sub(limit.len());
                        is_found |= start.is_some_and(|start| {
                            name[start..].eq_ignore_ascii_case(limit)
                                && (start == 0 || limit.is_empty() || name[start - 1] == b'.')
                        });
                    }
                    _ => {}
                }
            }
            Some((is_kind, is_found))
        };
        let (is_limited, is_allowed) = search(allowed)?;
        let (_, is_denied) = search(denied)?;
        Some((!is_limited || is_allowed) && !is_denied)
    }
}

impl<'a> Certificate<'a> {
    /// `None` if it is wrong, or if it says that something must be understood that is not.
    pub fn read(data: &'a [u8]) -> Option<Self> {
        let mut outer = Reader(data);
        let mut whole = outer.enter(der::SEQUENCE)?;
        outer.end()?;
        let signed = whole.whole(der::SEQUENCE)?;
        let scheme = whole.whole(der::SEQUENCE)?;
        let signature = whole.bits()?;
        whole.end()?;

        let mut reader = Reader(signed).enter(der::SEQUENCE)?;
        // Version 3, which is the one with extensions.
        if reader.read(0xA0)? != [der::INTEGER, 1, 2] {
            return None;
        }
        let _serial = reader.read(der::INTEGER)?;
        if reader.whole(der::SEQUENCE)? != scheme {
            return None;
        }
        let issuer = reader.whole(der::SEQUENCE)?;
        let mut dates = reader.enter(der::SEQUENCE)?;
        let valid = [read_time(&mut dates)?, read_time(&mut dates)?];
        dates.end()?;
        let subject = reader.whole(der::SEQUENCE)?;
        let key = reader.whole(der::SEQUENCE)?;
        // Identifiers that nobody uses.
        reader.read_optional(0x81)?;
        reader.read_optional(0x82)?;
        let extensions = match reader.read_optional(0xA3)? {
            Some(content) => Extensions::read(content)?,
            None => Extensions::default(),
        };
        reader.end()?;
        Some(Self {
            signed,
            scheme: read_scheme(scheme),
            signature,
            issuer,
            subject,
            valid,
            key,
            extensions,
        })
    }

    fn is_valid_at(&self, now: u64) -> bool {
        (self.valid[0]..=self.valid[1]).contains(&now)
    }

    fn is_signed_by(&self, key: &[u8]) -> bool {
        let (Some(scheme), Some(key)) = (self.scheme, PublicKey::read(key)) else {
            return false;
        };
        key.verify(scheme, &[self.signed], self.signature)
    }

    fn has_usage(&self, usage: u8) -> bool {
        self.extensions.usage.is_none_or(|all| all & usage != 0)
    }

    /// Without any purpose, it is for everything.
    fn is_for_servers(&self) -> Option<bool> {
        let Some(mut purposes) = self.extensions.purposes else {
            return Some(true);
        };
        let mut is_found = false;
        while !purposes.is_empty() {
            is_found |= [ANY_PURPOSE, SERVERS].contains(&purposes.read(der::IDENTIFIER)?);
        }
        Some(is_found)
    }

    /// Whether it can sign that of a server, with this many authorities between them.
    pub(crate) fn can_sign(&self, name: &Name, now: u64, below: usize) -> Option<bool> {
        let limits = self.extensions.limits.unwrap_or_default();
        let is_authority = match self.extensions.authority {
            Some((is_authority, most)) => is_authority && most.is_none_or(|most| below <= most),
            None => false,
        };
        Some(
            is_authority
                && self.is_valid_at(now)
                && self.has_usage(CAN_SIGN_CERTIFICATES)
                && self.is_for_servers()?
                && name.is_within(limits)?,
        )
    }

    /// Whether it has this name, no matter who has signed it.
    pub fn is_of(&self, name: &Name) -> bool {
        let names = self.extensions.names;
        names.and_then(|names| name.is_in(names)) == Some(true)
    }

    /// Whether it is that of this server.
    fn belongs_to(&self, name: &Name, now: u64) -> Option<bool> {
        Some(
            self.is_valid_at(now)
                && self.has_usage(CAN_SIGN_DATA)
                && self.is_for_servers()?
                && name.is_in(self.extensions.names?)?,
        )
    }
}

impl<'a> Extensions<'a> {
    fn read(content: &'a [u8]) -> Option<Self> {
        let mut outer = Reader(content);
        let mut list = outer.enter(der::SEQUENCE)?;
        outer.end()?;
        let mut all = Self::default();
        while !list.is_empty() {
            let mut reader = list.enter(der::SEQUENCE)?;
            let kind = reader.read(der::IDENTIFIER)?;
            let is_critical = match reader.read_optional(der::BOOLEAN)? {
                Some(&[0xFF]) => true,
                Some(_) => return None,
                None => false,
            };
            let mut content = Reader(reader.read(der::BYTES)?);
            reader.end()?;
            let is_repeated = match kind {
                b"\x55\x1D\x0F" => {
                    // The first byte tells how many bits are left over, which are zeros.
                    let &[_, usage, ..] = content.read(der::BITS)? else {
                        return None;
                    };
                    all.usage.replace(usage).is_some()
                }
                b"\x55\x1D\x11" => {
                    let names = content.enter(der::SEQUENCE)?;
                    all.names.replace(names).is_some()
                }
                b"\x55\x1D\x13" => {
                    let mut reader = content.enter(der::SEQUENCE)?;
                    let is_authority = match reader.read_optional(der::BOOLEAN)? {
                        Some(&[0xFF]) => true,
                        Some(&[0]) | None => false,
                        Some(_) => return None,
                    };
                    let most = match reader.is_empty() {
                        true => None,
                        false => match reader.number()? {
                            [] => Some(0),
                            &[most] => Some(most.into()),
                            _ => return None,
                        },
                    };
                    reader.end()?;
                    all.authority.replace((is_authority, most)).is_some()
                }
                b"\x55\x1D\x1E" => {
                    let mut reader = content.enter(der::SEQUENCE)?;
                    let allowed = reader.read_optional(0xA0)?.map(Reader);
                    let denied = reader.read_optional(0xA1)?.map(Reader);
                    reader.end()?;
                    all.limits.replace([allowed, denied]).is_some()
                }
                b"\x55\x1D\x25" => {
                    let purposes = content.enter(der::SEQUENCE)?;
                    all.purposes.replace(purposes).is_some()
                }
                _ if is_critical => return None,
                _ => continue,
            };
            content.end()?;
            if is_repeated {
                return None;
            }
        }
        Some(all)
    }
}

fn read_scheme(data: &[u8]) -> Option<Scheme> {
    let kind = Reader(data).enter(der::SEQUENCE)?.read(der::IDENTIFIER)?;
    Some(match kind {
        b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0B" => Scheme::Pkcs1(Hash::Sha256),
        b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0C" => Scheme::Pkcs1(Hash::Sha384),
        b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0D" => Scheme::Pkcs1(Hash::Sha512),
        b"\x2A\x86\x48\xCE\x3D\x04\x03\x02" => Scheme::Ecdsa(Hash::Sha256),
        b"\x2A\x86\x48\xCE\x3D\x04\x03\x03" => Scheme::Ecdsa(Hash::Sha384),
        b"\x2A\x86\x48\xCE\x3D\x04\x03\x04" => Scheme::Ecdsa(Hash::Sha512),
        _ => return None,
    })
}

/// Seconds since the start of 1970, from `YYMMDDhhmmssZ` or `YYYYMMDDhhmmssZ`.
fn read_time(reader: &mut Reader) -> Option<u64> {
    let (kind, text) = reader.next()?;
    let digits = text.strip_suffix(b"Z")?;
    let size = match kind {
        der::UTC_TIME => 12,
        der::TIME => 14,
        _ => return None,
    };
    if digits.len() != size || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = |digits: &[u8]| {
        digits
            .iter()
            .fold(0, |n, digit| n * 10 + u64::from(digit - b'0'))
    };
    let (year, rest) = digits.split_at(size - 10);
    let year = match number(year) {
        year if kind == der::TIME => year,
        year @ 50.. => 1900 + year,
        year => 2000 + year,
    };
    let [month, day, hour, minute, second] = core::array::from_fn(|i| number(&rest[i * 2..][..2]));
    let is_right = (1..=12).contains(&month)
        && (1..=month_days(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    // Those from before 1970 start then.
    let days = if year < 1970 {
        0
    } else {
        days_until(year, month) + day - 1
    };
    is_right.then(|| days * DAY + hour * 3_600 + minute * 60 + second)
}

/// Checks that what a server gives proves that it is `name`, at the second `now`. Its own certificate is
/// the first one. Returns its public key.
pub fn check<'a>(
    chain: &[&'a [u8]],
    name: &Name,
    now: u64,
    authorities: Authorities,
) -> Option<PublicKey<'a>> {
    let (&first, others) = chain.split_first()?;
    if others.len() >= MAX_CERTIFICATES {
        return None;
    }
    let own = Certificate::read(first)?;
    if !own.belongs_to(name, now)? {
        return None;
    }
    // Some send others that are not needed: those that are wrong do not count.
    let others: Vec<_> = others
        .iter()
        .flat_map(|data| Certificate::read(data))
        .collect();
    let mut search = Search {
        is_used: vec![false; others.len()],
        others: &others,
        name,
        now,
        authorities,
        checks: 0,
    };
    search.reaches_authority(&own, 0).then_some(())?;
    PublicKey::read(own.key)
}

struct Search<'a> {
    others: &'a [Certificate<'a>],
    is_used: Vec<bool>,
    name: &'a Name<'a>,
    now: u64,
    authorities: Authorities,
    checks: usize,
}

impl Search<'_> {
    /// `below` is how many authorities there are between this certificate and that of the server.
    fn reaches_authority(&mut self, certificate: &Certificate, below: usize) -> bool {
        for key in self.authorities.keys(certificate.issuer) {
            if self.is_signed(certificate, &key) {
                return true;
            }
        }
        let others = self.others;
        for (i, other) in others.iter().enumerate() {
            let can_sign = !self.is_used[i]
                && other.subject == certificate.issuer
                && other.can_sign(self.name, self.now, below) == Some(true);
            if can_sign && self.is_signed(certificate, other.key) {
                self.is_used[i] = true;
                if self.reaches_authority(other, below + 1) {
                    return true;
                }
                self.is_used[i] = false;
            }
        }
        false
    }

    fn is_signed(&mut self, certificate: &Certificate, key: &[u8]) -> bool {
        self.checks += 1;
        self.checks <= MAX_CHECKS && certificate.is_signed_by(key)
    }
}
