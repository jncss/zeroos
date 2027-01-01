//! Signatures with short keys (Ed25519, RFC 8032).

use super::sha512;
use crate::tls::x25519::{Number, swap};

/// The factor of the curve: -121665 / 121666.
#[rustfmt::skip]
const FACTOR: [u8; 32] = [
    0xA3, 0x78, 0x59, 0x13, 0xCA, 0x4D, 0xEB, 0x75, 0xAB, 0xD8, 0x41, 0x41, 0x4D, 0x0A, 0x70, 0x00,
    0x98, 0xE8, 0x79, 0x77, 0x79, 0x40, 0xC7, 0x8C, 0x73, 0xFE, 0x6F, 0x2B, 0xEE, 0x6C, 0x03, 0x52,
];
/// A square root of -1.
#[rustfmt::skip]
const ROOT: [u8; 32] = [
    0xB0, 0xA0, 0x0E, 0x4A, 0x27, 0x1B, 0xEE, 0xC4, 0x78, 0xE4, 0x2F, 0xAD, 0x06, 0x18, 0x43, 0x2F,
    0xA7, 0xD7, 0xFB, 0x3D, 0x99, 0x00, 0x4D, 0x2B, 0x0B, 0xDF, 0xC1, 0x4F, 0x80, 0x24, 0x83, 0x2B,
];
/// The point that all the others come from.
const BASE: [u8; 32] = {
    let mut bytes = [0x66; 32];
    bytes[0] = 0x58;
    bytes
};
/// How many points come from it, from the lowest part to the highest one.
const ORDER: Scalar = [0x5812_631A_5CF5_D3ED, 0x14DE_F9DE_A2F7_9CD6, 0, 1 << 60];

/// What a point is multiplied by.
type Scalar = [u64; 4];

/// The parts of a point: x and y are the first two divided by the third one, and the last one is their
/// product. All of them come from a product, so that they can be subtracted.
#[derive(Clone, Copy)]
struct Point([Number; 4]);

impl Point {
    const ZERO: Self = Self([Number::ZERO, Number::ONE, Number::ONE, Number::ZERO]);

    /// It works for any two points, also if they are the same.
    fn add(self, other: Self) -> Self {
        let [x1, y1, z1, t1] = self.0;
        let [x2, y2, z2, t2] = other.0;
        let a = y1.subtract(x1).multiply(y2.subtract(x2));
        let b = y1.add(x1).multiply(y2.add(x2));
        let factor = Number::from_bytes(&FACTOR);
        let c = t1.multiply(factor.add(factor)).multiply(t2);
        let d = z1.multiply(z2.add(z2));
        let (e, f, g, h) = (b.subtract(a), d.subtract(c), d.add(c), b.add(a));
        Self([e.multiply(f), g.multiply(h), f.multiply(g), e.multiply(h)])
    }

    fn negative(self) -> Self {
        let [x, y, z, t] = self.0;
        let change = |number: Number| Number::ZERO.subtract(number).multiply(Number::ONE);
        Self([change(x), y, z, change(t)])
    }

    /// It always does the same, whatever the scalar is.
    fn multiply(self, scalar: &Scalar) -> Self {
        let mut result = Self::ZERO;
        for i in (0..256).rev() {
            result = result.add(result);
            let mut next = result.add(self);
            let bit = scalar[i / 64] >> (i % 64) & 1;
            for (result, next) in result.0.iter_mut().zip(&mut next.0) {
                swap(result, next, bit);
            }
        }
        result
    }

    fn to_bytes(self) -> [u8; 32] {
        let [x, y, z, _] = self.0;
        let inverse = z.invert();
        let mut bytes = y.multiply(inverse).to_bytes();
        bytes[31] |= (x.multiply(inverse).to_bytes()[0] & 1) << 7;
        bytes
    }

    /// `None` if it is not a point.
    fn from_bytes(bytes: &[u8; 32]) -> Option<Self> {
        let sign = bytes[31] >> 7;
        let y = Number::from_bytes(bytes);
        let mut expected = *bytes;
        expected[31] &= 0x7F;
        if y.to_bytes() != expected {
            return None;
        }
        // x² = (y² - 1) / (factor · y² + 1)
        let square = y.square(1);
        let above = square.subtract(Number::ONE);
        let below = square
            .multiply(Number::from_bytes(&FACTOR))
            .add(Number::ONE);
        let below3 = below.square(1).multiply(below);
        let below7 = below3.square(1).multiply(below);
        let mut x = above
            .multiply(below3)
            .multiply(above.multiply(below7).root_power());
        let result = x.square(1).multiply(below).to_bytes();
        if result != above.to_bytes() {
            if result
                != Number::ZERO
                    .subtract(above.multiply(Number::ONE))
                    .to_bytes()
            {
                return None;
            }
            x = x.multiply(Number::from_bytes(&ROOT));
        }
        let is_zero = x.to_bytes() == [0; 32];
        if is_zero && sign == 1 {
            return None;
        }
        if x.to_bytes()[0] & 1 != sign {
            x = Number::ZERO.subtract(x).multiply(Number::ONE);
        }
        Some(Self([x, y, Number::ONE, x.multiply(y)]))
    }
}

/// What is left after dividing by `ORDER`. It always does the same.
fn reduce(number: &[u64; 8]) -> Scalar {
    let mut rest: Scalar = [0; 4];
    for i in (0..512).rev() {
        // There is room: the rest has 253 bits at most.
        let mut carry = number[i / 64] >> (i % 64) & 1;
        for part in &mut rest {
            (*part, carry) = (*part << 1 | carry, *part >> 63);
        }
        let mut borrow = 0;
        let less: Scalar = core::array::from_fn(|i| {
            let (part, first) = rest[i].overflowing_sub(ORDER[i]);
            let (part, second) = part.overflowing_sub(borrow);
            borrow = u64::from(first) | u64::from(second);
            part
        });
        let keep = core::hint::black_box(0u64.wrapping_sub(borrow));
        rest = core::array::from_fn(|i| rest[i] & keep | less[i] & !keep);
    }
    rest
}

fn digest(parts: &[&[u8]]) -> Scalar {
    reduce(&words(&sha512(parts)))
}

fn words<const N: usize>(bytes: &[u8]) -> [u64; N] {
    let words = bytes.as_chunks::<8>().0;
    core::array::from_fn(|i| u64::from_le_bytes(words[i]))
}

/// `a · b + c`
fn multiply_add(a: &Scalar, b: &Scalar, c: &Scalar) -> Scalar {
    let mut sum = [0u64; 8];
    sum[..4].copy_from_slice(c);
    for (i, &a) in a.iter().enumerate() {
        let mut carry = 0;
        for (j, &b) in b.iter().enumerate() {
            let all = u128::from(a) * u128::from(b) + u128::from(sum[i + j]) + carry;
            sum[i + j] = all as u64;
            carry = all >> 64;
        }
        for part in &mut sum[i + 4..] {
            let all = u128::from(*part) + carry;
            *part = all as u64;
            carry = all >> 64;
        }
    }
    reduce(&sum)
}

/// A key that signs, which comes from 32 bytes of chance: those are what has to be kept.
pub struct Key {
    scalar: Scalar,
    prefix: [u8; 32],
    public: [u8; 32],
}

impl Key {
    pub fn new(secret: &[u8; 32]) -> Self {
        let digest = sha512(&[secret]);
        let (scalar, prefix) = digest.split_at(32);
        let mut scalar: Scalar = words(scalar);
        scalar[0] &= !7;
        scalar[3] = scalar[3] & (1 << 63) - 1 | 1 << 62;
        Self {
            public: from_base(&scalar).to_bytes(),
            prefix: prefix.try_into().unwrap(),
            scalar,
        }
    }

    /// What the others need to check the signatures.
    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        let chance = digest(&[&self.prefix, message]);
        let point = from_base(&chance).to_bytes();
        let factor = digest(&[&point, &self.public, message]);
        let scalar = multiply_add(&factor, &self.scalar, &chance);
        let mut signature = [0; 64];
        signature[..32].copy_from_slice(&point);
        for (bytes, part) in signature[32..].as_chunks_mut().0.iter_mut().zip(scalar) {
            *bytes = part.to_le_bytes();
        }
        signature
    }
}

fn from_base(scalar: &Scalar) -> Point {
    let base = Point::from_bytes(&BASE).expect("it is a point");
    base.multiply(scalar)
}

/// Whether the key whose public part is `public` has signed the message.
pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let (point, scalar) = signature.split_at(32);
    let number: Scalar = words(scalar);
    // Otherwise, there would be several signatures for the same.
    if !number.iter().rev().lt(ORDER.iter().rev()) {
        return false;
    }
    let Some(key) = Point::from_bytes(public) else {
        return false;
    };
    let factor = digest(&[point, public, message]);
    let result = from_base(&number).add(key.negative().multiply(&factor));
    result.to_bytes()[..] == *point
}
