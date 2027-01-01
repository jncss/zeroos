//! Private keys of the curve P-256: signing (ECDSA), and agreeing on a key (ECDH). They are those of nearly
//! all web servers, and the only ones that all browsers accept.
//!
//! It always does the same, whatever the secret is: how long it takes does not give it away. To check the
//! signatures of others, where nothing is secret, there is `signature`.

use super::crypto::{hmac_sha256, sha256};
use alloc::vec::Vec;
use core::hint::black_box;

/// From the lowest part to the highest.
type Number = [u64; 4];

/// Arithmetic modulo an odd number of 256 bits. What is multiplied goes in the form of Montgomery: times
/// 2^256.
struct Modulus {
    value: Number,
    /// The opposite of its inverse, modulo 2^64.
    factor: u64,
    /// 2^256 and 2^512.
    one: Number,
    square: Number,
}

const FIELD: Modulus = Modulus::new([
    0xFFFF_FFFF_FFFF_FFFF,
    0x0000_0000_FFFF_FFFF,
    0,
    0xFFFF_FFFF_0000_0001,
]);
const ORDER: Modulus = Modulus::new([
    0xF3B9_CAC2_FC63_2551,
    0xBCE6_FAAD_A717_9E84,
    0xFFFF_FFFF_FFFF_FFFF,
    0xFFFF_FFFF_0000_0000,
]);
const B: Number = FIELD.enter(&[
    0x3BCE_3C3E_27D2_604B,
    0x651D_06B0_CC53_B0F6,
    0xB3EB_BD55_7698_86BC,
    0x5AC6_35D8_AA3A_93E7,
]);
const START: Point = Point {
    x: FIELD.enter(&[
        0xF4A1_3945_D898_C296,
        0x7703_7D81_2DEB_33A0,
        0xF8BC_E6E5_63A4_40F2,
        0x6B17_D1F2_E12C_4247,
    ]),
    y: FIELD.enter(&[
        0xCBB6_4068_37BF_51F5,
        0x2BCE_3357_6B31_5ECE,
        0x8EE7_EB4A_7C0F_9E16,
        0x4FE3_42E2_FE1A_7F9B,
    ]),
    z: FIELD.one,
};

/// `b` if `is_other` is 1, and `a` if it is 0.
const fn choose(is_other: u64, a: &Number, b: &Number) -> Number {
    let mask = black_box(0u64.wrapping_sub(is_other));
    let mut result = [0; 4];
    let mut i = 0;
    while i < 4 {
        result[i] = a[i] ^ (a[i] ^ b[i]) & mask;
        i += 1;
    }
    result
}

/// The sum, and what is carried.
const fn add(a: &Number, b: &Number) -> (Number, u64) {
    let (mut result, mut carry, mut i) = ([0; 4], 0, 0);
    while i < 4 {
        let sum = a[i] as u128 + b[i] as u128 + carry as u128;
        (result[i], carry) = (sum as u64, (sum >> 64) as u64);
        i += 1;
    }
    (result, carry)
}

/// The difference, and 1 if it is below zero.
const fn subtract(a: &Number, b: &Number) -> (Number, u64) {
    let (mut result, mut borrow, mut i) = ([0; 4], 0, 0);
    while i < 4 {
        let difference = (a[i] as u128).wrapping_sub(b[i] as u128 + borrow as u128);
        (result[i], borrow) = (difference as u64, (difference >> 64) as u64 & 1);
        i += 1;
    }
    (result, borrow)
}

/// 1 or 0.
const fn is_zero(number: &Number) -> u64 {
    let all = number[0] | number[1] | number[2] | number[3];
    (all | all.wrapping_neg()) >> 63 ^ 1
}

fn from_bytes(bytes: &[u8; 32]) -> Number {
    let mut parts = bytes.rchunks_exact(8);
    core::array::from_fn(|_| {
        let part = parts.next().and_then(|part| part.try_into().ok());
        u64::from_be_bytes(part.unwrap_or_default())
    })
}

fn to_bytes(number: &Number) -> [u8; 32] {
    let mut bytes = [0; 32];
    for (part, number) in bytes.rchunks_exact_mut(8).zip(number) {
        part.copy_from_slice(&number.to_be_bytes());
    }
    bytes
}

impl Modulus {
    /// `value` must have its highest bit set.
    const fn new(value: Number) -> Self {
        // Each round doubles the bits that are right.
        let (mut inverse, mut i) = (1u64, 0);
        while i < 6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(value[0].wrapping_mul(inverse)));
            i += 1;
        }
        let mut result = Self {
            value,
            factor: inverse.wrapping_neg(),
            one: subtract(&[0; 4], &value).0,
            square: [0; 4],
        };
        let (mut square, mut i) = (result.one, 0);
        while i < 256 {
            square = result.add(&square, &square);
            i += 1;
        }
        result.square = square;
        result
    }

    /// Of a number below twice the modulus.
    const fn reduce(&self, number: &Number, carry: u64) -> Number {
        let (less, borrow) = subtract(number, &self.value);
        choose(borrow & (carry ^ 1), &less, number)
    }

    const fn add(&self, a: &Number, b: &Number) -> Number {
        let (sum, carry) = add(a, b);
        self.reduce(&sum, carry)
    }

    const fn subtract(&self, a: &Number, b: &Number) -> Number {
        let (difference, borrow) = subtract(a, b);
        choose(borrow, &difference, &add(&difference, &self.value).0)
    }

    const fn multiply(&self, a: &Number, b: &Number) -> Number {
        let (mut sum, mut i) = ([0u64; 6], 0);
        while i < 4 {
            let (mut carry, mut j) = (0, 0);
            while j < 4 {
                let part = a[j] as u128 * b[i] as u128 + sum[j] as u128 + carry as u128;
                (sum[j], carry) = (part as u64, (part >> 64) as u64);
                j += 1;
            }
            let part = sum[4] as u128 + carry as u128;
            (sum[4], sum[5]) = (part as u64, (part >> 64) as u64);

            // What makes the lowest part zero, so that it can be dropped.
            let times = sum[0].wrapping_mul(self.factor);
            let part = times as u128 * self.value[0] as u128 + sum[0] as u128;
            (carry, j) = ((part >> 64) as u64, 1);
            while j < 4 {
                let part = times as u128 * self.value[j] as u128 + sum[j] as u128 + carry as u128;
                (sum[j - 1], carry) = (part as u64, (part >> 64) as u64);
                j += 1;
            }
            let part = sum[4] as u128 + carry as u128;
            (sum[3], sum[4]) = (part as u64, sum[5] + (part >> 64) as u64);
            i += 1;
        }
        self.reduce(&[sum[0], sum[1], sum[2], sum[3]], sum[4])
    }

    const fn enter(&self, number: &Number) -> Number {
        self.multiply(number, &self.square)
    }

    fn leave(&self, number: &Number) -> Number {
        self.multiply(number, &[1, 0, 0, 0])
    }

    /// Zero gives zero.
    fn invert(&self, number: &Number) -> Number {
        // To this power, which everybody knows.
        let (exponent, _) = subtract(&self.value, &[2, 0, 0, 0]);
        let mut result = self.one;
        for i in (0..256).rev() {
            result = self.multiply(&result, &result);
            if exponent[i / 64] >> (i % 64) & 1 == 1 {
                result = self.multiply(&result, number);
            }
        }
        result
    }
}

/// The real coordinates are x / z and y / z. With z = 0, it is the zero of the curve.
#[derive(Clone, Copy)]
struct Point {
    x: Number,
    y: Number,
    z: Number,
}

impl Point {
    const ZERO: Self = Self {
        x: [0; 4],
        y: FIELD.one,
        z: [0; 4],
    };

    /// The same steps work for any two points, also if they are the same one or zero ("Complete addition
    /// formulas for prime order elliptic curves", algorithm 4).
    fn add(&self, other: &Self) -> Self {
        let add = |a: &Number, b: &Number| FIELD.add(a, b);
        let subtract = |a: &Number, b: &Number| FIELD.subtract(a, b);
        let multiply = |a: &Number, b: &Number| FIELD.multiply(a, b);
        let triple = |a: &Number| add(&add(a, a), a);
        // a · d + b · c, from the two products a · c and b · d.
        let cross = |[a, b]: [&Number; 2], [c, d]: [&Number; 2], [ac, bd]: [&Number; 2]| {
            subtract(&multiply(&add(a, b), &add(c, d)), &add(ac, bd))
        };
        let xx = multiply(&self.x, &other.x);
        let yy = multiply(&self.y, &other.y);
        let zz = multiply(&self.z, &other.z);
        let xy = cross([&self.x, &self.y], [&other.x, &other.y], [&xx, &yy]);
        let yz = cross([&self.y, &self.z], [&other.y, &other.z], [&yy, &zz]);
        let xz = cross([&self.x, &self.z], [&other.x, &other.z], [&xx, &zz]);

        let part = triple(&subtract(&xz, &multiply(&B, &zz)));
        let (less, more) = (subtract(&yy, &part), add(&yy, &part));
        let zz3 = triple(&zz);
        let part = triple(&subtract(&subtract(&multiply(&B, &xz), &zz3), &xx));
        let rest = subtract(&triple(&xx), &zz3);
        Self {
            x: subtract(&multiply(&xy, &more), &multiply(&yz, &part)),
            y: add(&multiply(&more, &less), &multiply(&rest, &part)),
            z: add(&multiply(&yz, &less), &multiply(&xy, &rest)),
        }
    }

    /// Adds it as many times as `times`, which is secret.
    fn multiply(&self, times: &Number) -> Self {
        let mut multiples = [Self::ZERO; 16];
        for i in 1..16 {
            multiples[i] = multiples[i - 1].add(self);
        }
        let mut result = Self::ZERO;
        for i in (0..64).rev() {
            for _ in 0..4 {
                result = result.add(&result);
            }
            let digit = times[i / 16] >> (i % 16 * 4) & 15;
            // It goes through all of them: which one it is could be known from the memory that is read.
            let mut chosen = Self::ZERO;
            for (number, point) in (0u64..).zip(&multiples) {
                let is_it = is_zero(&[number ^ digit, 0, 0, 0]);
                chosen = Self {
                    x: choose(is_it, &chosen.x, &point.x),
                    y: choose(is_it, &chosen.y, &point.y),
                    z: choose(is_it, &chosen.z, &point.z),
                };
            }
            result = result.add(&chosen);
        }
        result
    }

    /// The real coordinates. Of zero, they are zeros.
    fn place(&self) -> [Number; 2] {
        let inverse = FIELD.invert(&self.z);
        [&self.x, &self.y].map(|part| FIELD.leave(&FIELD.multiply(part, &inverse)))
    }

    /// `None` if it is not in the curve.
    fn read(bytes: &[u8; 65]) -> Option<Self> {
        let (&[4], rest) = bytes.split_first_chunk()? else {
            return None;
        };
        let (x, y) = rest.split_first_chunk()?;
        let [x, y] = [from_bytes(x), from_bytes(y.try_into().ok()?)];
        let is_small = |number| subtract(number, &FIELD.value).1 == 1;
        if !is_small(&x) || !is_small(&y) {
            return None;
        }
        let (x, y) = (FIELD.enter(&x), FIELD.enter(&y));
        // x³ - 3 · x + b.
        let three = FIELD.add(&FIELD.add(&FIELD.one, &FIELD.one), &FIELD.one);
        let cube = FIELD.multiply(&x, &FIELD.subtract(&FIELD.multiply(&x, &x), &three));
        let is_in = FIELD.multiply(&y, &y) == FIELD.add(&cube, &B);
        let z = FIELD.one;
        is_in.then_some(Self { x, y, z })
    }
}

/// Secret of somebody, who proves with it that they are who they say.
#[derive(Clone)]
pub struct PrivateKey(Number);

impl PrivateKey {
    /// From 32 bytes chosen at random, or from those of `to_bytes`. `None` if they are not valid, which at
    /// random hardly ever happens: try with others.
    pub fn from_bytes(bytes: &[u8; 32]) -> Option<Self> {
        let number = from_bytes(bytes);
        let is_right = subtract(&number, &ORDER.value).1 == 1 && is_zero(&number) == 0;
        is_right.then_some(Self(number))
    }

    /// To keep it. Nobody else must see it.
    pub fn to_bytes(&self) -> [u8; 32] {
        to_bytes(&self.0)
    }

    /// What everybody can know: a 4 and two coordinates of 32 bytes.
    pub fn public_key(&self) -> [u8; 65] {
        let [x, y] = START.multiply(&self.0).place();
        let mut bytes = [4; 65];
        bytes[1..33].copy_from_slice(&to_bytes(&x));
        bytes[33..].copy_from_slice(&to_bytes(&y));
        bytes
    }

    /// Key that only this one and the other can work out, each one with the public part of the other. `None` if
    /// that one is wrong.
    pub fn shared_key(&self, other: &[u8; 65]) -> Option<[u8; 32]> {
        let [x, _] = Point::read(other)?.multiply(&self.0).place();
        Some(to_bytes(&x))
    }

    /// Signs the data of all the parts, one after another (ECDSA with SHA-256): two numbers of 32 bytes. To
    /// put them as in certificates, there is `signature_to_der`.
    pub fn sign(&self, parts: &[&[u8]]) -> [u8; 64] {
        let digest = ORDER.reduce(&from_bytes(&sha256(parts)), 0);
        let mut once = Once::new(&self.to_bytes(), &to_bytes(&digest));
        loop {
            let Some(Self(number)) = Self::from_bytes(&once.next()) else {
                continue;
            };
            let [x, _] = START.multiply(&number).place();
            let first = ORDER.reduce(&x, 0);
            let product = ORDER.multiply(&ORDER.enter(&first), &ORDER.enter(&self.0));
            let sum = ORDER.add(&ORDER.enter(&digest), &product);
            let inverse = ORDER.invert(&ORDER.enter(&number));
            let second = ORDER.leave(&ORDER.multiply(&sum, &inverse));
            if is_zero(&first) | is_zero(&second) == 0 {
                let mut signature = [0; 64];
                signature[..32].copy_from_slice(&to_bytes(&first));
                signature[32..].copy_from_slice(&to_bytes(&second));
                return signature;
            }
        }
    }
}

/// The number that each signature needs: with two signatures that had the same one, anybody could work out the
/// key. It comes from the key and from what is signed, and not from chance (RFC 6979).
struct Once {
    key: [u8; 32],
    value: [u8; 32],
    is_first: bool,
}

impl Once {
    fn new(secret: &[u8; 32], digest: &[u8; 32]) -> Self {
        let (mut key, mut value) = ([0; 32], [1; 32]);
        for round in 0..2 {
            key = hmac_sha256(&key, &[&value, &[round], secret, digest]);
            value = hmac_sha256(&key, &[&value]);
        }
        Self {
            key,
            value,
            is_first: true,
        }
    }

    fn next(&mut self) -> [u8; 32] {
        if !self.is_first {
            self.key = hmac_sha256(&self.key, &[&self.value, &[0]]);
            self.value = hmac_sha256(&self.key, &[&self.value]);
        }
        self.is_first = false;
        self.value = hmac_sha256(&self.key, &[&self.value]);
        self.value
    }
}

/// A signature as it goes in certificates and in encrypted connections.
pub fn signature_to_der(signature: &[u8; 64]) -> Vec<u8> {
    let (first, second) = signature.split_at(32);
    let numbers = [first, second].map(super::der::positive);
    super::der::piece(super::der::SEQUENCE, &[&numbers[0], &numbers[1]])
}
