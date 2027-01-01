//! Checking signatures: RSA and ECDSA, with the public key of who signs.

use super::{
    der::{IDENTIFIER, Reader, SEQUENCE},
    hash::Hash,
    number::{self, Modulus, Number},
};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scheme {
    /// RSA, PKCS #1 version 1.5: only in certificates.
    Pkcs1(Hash),
    /// RSA, PSS.
    Pss(Hash),
    Ecdsa(Hash),
}

#[derive(Clone, Copy)]
pub enum PublicKey<'a> {
    Rsa {
        modulus: &'a [u8],
        exponent: &'a [u8],
    },
    /// The two coordinates of a point, one after the other.
    P256(&'a [u8]),
    P384(&'a [u8]),
}

const RSA: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x01";
const ELLIPTIC: &[u8] = b"\x2A\x86\x48\xCE\x3D\x02\x01";
const P256: &[u8] = b"\x2A\x86\x48\xCE\x3D\x03\x01\x07";
const P384: &[u8] = b"\x2B\x81\x04\x00\x22";

impl<'a> PublicKey<'a> {
    /// As it is in certificates. `None` if it is wrong, or of another kind.
    pub fn read(data: &'a [u8]) -> Option<Self> {
        let mut reader = Reader(data);
        let mut reader = reader.enter(SEQUENCE)?;
        let mut kind = reader.enter(SEQUENCE)?;
        let bits = reader.bits()?;
        reader.end()?;
        match kind.read(IDENTIFIER)? {
            RSA => {
                let mut key = Reader(bits).enter(SEQUENCE)?;
                let (modulus, exponent) = (key.number()?, key.number()?);
                key.end()?;
                Some(Self::Rsa { modulus, exponent })
            }
            ELLIPTIC => {
                let point = bits.strip_prefix(&[4])?;
                match (kind.read(IDENTIFIER)?, point.len()) {
                    (P256, 64) => Some(Self::P256(point)),
                    (P384, 96) => Some(Self::P384(point)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether `signature` is that of the data, which is that of all the parts, one after another.
    pub fn verify(&self, scheme: Scheme, parts: &[&[u8]], signature: &[u8]) -> bool {
        let is_right = match (*self, scheme) {
            (Self::Rsa { modulus, exponent }, Scheme::Pkcs1(hash)) => {
                check_pkcs1(modulus, exponent, hash, &hash.digest(parts), signature)
            }
            (Self::Rsa { modulus, exponent }, Scheme::Pss(hash)) => {
                check_pss(modulus, exponent, hash, &hash.digest(parts), signature)
            }
            (Self::P256(point), Scheme::Ecdsa(hash)) => {
                check_ecdsa(&CURVE_256, point, &hash.digest(parts), signature)
            }
            (Self::P384(point), Scheme::Ecdsa(hash)) => {
                check_ecdsa(&CURVE_384, point, &hash.digest(parts), signature)
            }
            _ => None,
        };
        is_right == Some(true)
    }
}

/// What was signed, with the size of the modulus.
fn open_rsa(modulus: &[u8], exponent: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    // Smaller ones can be broken, and larger ones take long.
    match modulus.len() {
        ..256 => None,
        256 => raise::<32>(modulus, exponent, signature),
        257..=512 => raise::<64>(modulus, exponent, signature),
        _ => None,
    }
}

fn raise<const N: usize>(modulus: &[u8], exponent: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    let size = modulus.len();
    let modulus = Modulus::<N>::new(number::from_bytes(modulus)?)?;
    let exponent = number::from_bytes::<1>(exponent)?;
    let signature_number = number::from_bytes(signature)?;
    let is_right = exponent[0] >= 3
        && exponent[0] & 1 != 0
        && signature.len() == size
        && number::is_less(&signature_number, &modulus.value);
    if !is_right {
        return None;
    }
    let result = modulus.leave(&modulus.power(&modulus.enter(&signature_number), &exponent));
    let bytes = result.iter().rev().flat_map(|part| part.to_be_bytes());
    Some(bytes.skip(N * 8 - size).collect())
}

fn check_pkcs1(
    modulus: &[u8],
    exponent: &[u8],
    hash: Hash,
    digest: &[u8],
    signature: &[u8],
) -> Option<bool> {
    let signed = open_rsa(modulus, exponent, signature)?;
    // The only way to write it, whole: it is safer than reading what has been signed.
    let (kind, size) = match hash {
        Hash::Sha256 => (1, 32),
        Hash::Sha384 => (2, 48),
        Hash::Sha512 => (3, 64),
    };
    let header = [
        0x30,
        17 + size,
        0x30,
        13,
        6,
        9,
        0x60,
        0x86,
        0x48,
        1,
        0x65,
        3,
        4,
        2,
        kind,
        5,
        0,
        4,
        size,
    ];
    let mut expected = Vec::from([0, 1]);
    expected.resize(signed.len() - header.len() - digest.len() - 1, 0xFF);
    expected.push(0);
    expected.extend(header);
    expected.extend(digest);
    Some(signed == expected)
}

/// The salt must have the size of the hash, as in TLS.
fn check_pss(
    modulus: &[u8],
    exponent: &[u8],
    hash: Hash,
    digest: &[u8],
    signature: &[u8],
) -> Option<bool> {
    let signed = open_rsa(modulus, exponent, signature)?;
    let size = hash.size();
    // One bit less than the modulus.
    let unused = modulus[0].leading_zeros() + 1;
    let signed = match unused {
        8 => signed.strip_prefix(&[0])?,
        _ => &signed[..],
    };
    let mask = (0xFFu32 >> (unused % 8)) as u8;
    let (rest, &[0xBC]) = signed.split_last_chunk()? else {
        return Some(false);
    };
    let (hidden, check) = rest.split_at(rest.len() - size);
    if hidden[0] & !mask != 0 {
        return Some(false);
    }
    let pad = (0u32..).flat_map(|i| hash.digest(&[check, &i.to_be_bytes()]));
    let mut shown: Vec<u8> = hidden.iter().zip(pad).map(|(a, b)| a ^ b).collect();
    shown[0] &= mask;
    let (padding, salt) = shown.split_at(shown.len() - size);
    let (&one, zeros) = padding.split_last()?;
    let is_right = one == 1 && zeros.iter().all(|&byte| byte == 0);
    Some(is_right && hash.digest(&[&[0; 8], digest, salt]) == check)
}

/// y² = x³ - 3 · x + b, modulo `field`.
struct Curve<const N: usize> {
    field: Number<N>,
    /// How many times the start has to be added to come back to it.
    order: Number<N>,
    b: Number<N>,
    start: [Number<N>; 2],
}

const CURVE_256: Curve<4> = Curve {
    field: hex("FFFFFFFF00000001000000000000000000000000FFFFFFFFFFFFFFFFFFFFFFFF"),
    order: hex("FFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551"),
    b: hex("5AC635D8AA3A93E7B3EBBD55769886BC651D06B0CC53B0F63BCE3C3E27D2604B"),
    start: [
        hex("6B17D1F2E12C4247F8BCE6E563A440F277037D812DEB33A0F4A13945D898C296"),
        hex("4FE342E2FE1A7F9B8EE7EB4A7C0F9E162BCE33576B315ECECBB6406837BF51F5"),
    ],
};

#[rustfmt::skip]
const CURVE_384: Curve<6> = Curve {
    field: hex("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEFFFFFFFF0000000000000000FFFFFFFF"),
    order: hex("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFC7634D81F4372DDF581A0DB248B0A77AECEC196ACCC52973"),
    b: hex("B3312FA7E23EE7E4988E056BE3F82D19181D9C6EFE8141120314088F5013875AC656398D8A2ED19D2A85C8EDD3EC2AEF"),
    start: [
        hex("AA87CA22BE8B05378EB1C71EF320AD746E1D3B628BA79B9859F741E082542A385502F25DBF55296C3A545E3872760AB7"),
        hex("3617DE4A96262C6F5D9E98BF9292DC29F8F41DBD289A147CE9DA3113B5F0B8C00A60B1CE1D7E819D7A431D7C90EA0E5F"),
    ],
};

const fn hex<const N: usize>(text: &str) -> Number<N> {
    let text = text.as_bytes();
    assert!(text.len() == N * 16);
    let mut number = [0; N];
    let mut i = 0;
    while i < text.len() {
        let digit = (text[i] as char).to_digit(16).unwrap() as u64;
        let part = &mut number[N - 1 - i / 16];
        *part = *part << 4 | digit;
        i += 1;
    }
    number
}

/// The real coordinates are x / z² and y / z³. With z = 0, it is the zero of the curve.
#[derive(Clone, Copy)]
struct Point<const N: usize> {
    x: Number<N>,
    y: Number<N>,
    z: Number<N>,
}

fn double<const N: usize>(field: &Modulus<N>, point: &Point<N>) -> Point<N> {
    let times = |a: &Number<N>, b: &Number<N>| field.multiply(a, b);
    let twice = |a: &Number<N>| field.add(a, a);
    let Point { x, y, z } = point;
    let (y2, z2) = (times(y, y), times(z, z));
    let middle = twice(&twice(&times(x, &y2)));
    let slope = times(&field.subtract(x, &z2), &field.add(x, &z2));
    let slope = field.add(&twice(&slope), &slope);
    let new_x = field.subtract(&times(&slope, &slope), &twice(&middle));
    let y4 = twice(&twice(&twice(&times(&y2, &y2))));
    Point {
        x: new_x,
        y: field.subtract(&times(&slope, &field.subtract(&middle, &new_x)), &y4),
        z: twice(&times(y, z)),
    }
}

fn add<const N: usize>(field: &Modulus<N>, a: &Point<N>, b: &Point<N>) -> Point<N> {
    if number::is_zero(&a.z) {
        return *b;
    }
    if number::is_zero(&b.z) {
        return *a;
    }
    let times = |a: &Number<N>, b: &Number<N>| field.multiply(a, b);
    let (az2, bz2) = (times(&a.z, &a.z), times(&b.z, &b.z));
    let (ax, bx) = (times(&a.x, &bz2), times(&b.x, &az2));
    let ay = times(&a.y, &times(&bz2, &b.z));
    let by = times(&b.y, &times(&az2, &a.z));
    let (width, height) = (field.subtract(&bx, &ax), field.subtract(&by, &ay));
    if number::is_zero(&width) && number::is_zero(&height) {
        return double(field, a);
    }
    // If they are opposite, the width is zero and so is the new z.
    let width2 = times(&width, &width);
    let width3 = times(&width2, &width);
    let middle = times(&ax, &width2);
    let x = field.subtract(&times(&height, &height), &width3);
    let x = field.subtract(&x, &field.add(&middle, &middle));
    let y = times(&height, &field.subtract(&middle, &x));
    Point {
        x,
        y: field.subtract(&y, &times(&ay, &width3)),
        z: times(&width, &times(&a.z, &b.z)),
    }
}

fn check_ecdsa<const N: usize>(
    curve: &Curve<N>,
    key: &[u8],
    digest: &[u8],
    signature: &[u8],
) -> Option<bool> {
    let mut outer = Reader(signature);
    let mut reader = outer.enter(SEQUENCE)?;
    let r = number::from_bytes::<N>(reader.number()?)?;
    let s = number::from_bytes::<N>(reader.number()?)?;
    reader.end()?;
    outer.end()?;
    for number in [&r, &s] {
        if number::is_zero(number) || !number::is_less(number, &curve.order) {
            return None;
        }
    }

    let field = Modulus::new(curve.field)?;
    let point = |x: &Number<N>, y: &Number<N>| Point {
        x: field.enter(x),
        y: field.enter(y),
        z: field.one,
    };
    let (x, y) = key.split_at(key.len() / 2);
    let (x, y) = (number::from_bytes(x)?, number::from_bytes(y)?);
    if !number::is_less(&x, &curve.field) || !number::is_less(&y, &curve.field) {
        return None;
    }
    let key = point(&x, &y);
    // Any other point would be from another curve.
    let three = field.add(&field.add(&field.one, &field.one), &field.one);
    let slope = field.subtract(&field.multiply(&key.x, &key.x), &three);
    let right = field.add(&field.multiply(&slope, &key.x), &field.enter(&curve.b));
    if field.multiply(&key.y, &key.y) != right {
        return None;
    }

    let order = Modulus::new(curve.order)?;
    let digest = number::from_bytes(&digest[..digest.len().min(N * 8)])?;
    let digest = order.add(&digest, &[0; N]);
    let inverse = order.invert(&order.enter(&s));
    // One of the two has the other form, and the product does not.
    let [starts, keys] = [digest, r].map(|number| order.multiply(&number, &inverse));
    let start = point(&curve.start[0], &curve.start[1]);
    let both = add(&field, &start, &key);
    let mut sum = Point { z: [0; N], ..start };
    for i in (0..N * 64).rev() {
        sum = double(&field, &sum);
        let bit = |number: &Number<N>| number[i / 64] >> (i % 64) & 1 != 0;
        match (bit(&starts), bit(&keys)) {
            (true, true) => sum = add(&field, &sum, &both),
            (true, false) => sum = add(&field, &sum, &start),
            (false, true) => sum = add(&field, &sum, &key),
            (false, false) => {}
        }
    }
    if number::is_zero(&sum.z) {
        return Some(false);
    }
    // `r` is the x of the result, modulo the order, which is a bit smaller than the field.
    let z2 = field.multiply(&sum.z, &sum.z);
    let is_same = |x: &Number<N>| field.multiply(&field.enter(x), &z2) == sum.x;
    let (next, is_carried) = number::add(&r, &curve.order);
    let fits = !is_carried && number::is_less(&next, &curve.field);
    Some(is_same(&r) || fits && is_same(&next))
}
