//! Agreement on a key that nobody on the way can work out (RFC 7748).
//!
//! It always does the same, whatever the secret is: how long it takes does not give it away.

use core::hint::black_box;

/// Number modulo 2^255 - 19, in parts of 51 bits, which can have some more.
#[derive(Clone, Copy)]
pub struct Number([u64; 5]);

const MASK: u64 = (1 << 51) - 1;

impl Number {
    pub const ZERO: Self = Self([0; 5]);
    pub const ONE: Self = Self([1, 0, 0, 0, 0]);

    /// The highest bit does not count.
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        let word = |start: usize| u64::from_le_bytes(*bytes[start..].first_chunk().unwrap());
        Self([
            word(0) & MASK,
            word(6) >> 3 & MASK,
            word(12) >> 6 & MASK,
            word(19) >> 1 & MASK,
            word(24) >> 12 & MASK,
        ])
    }

    pub fn to_bytes(self) -> [u8; 32] {
        let mut parts = self.0;
        for _ in 0..2 {
            carry(&mut parts);
        }
        // Now it is less than twice the modulus. This tells whether it has to be subtracted.
        let over = parts.iter().fold(19, |carry, part| (part + carry) >> 51);
        parts[0] += 19 * over;
        for i in 0..4 {
            parts[i + 1] += parts[i] >> 51;
            parts[i] &= MASK;
        }
        parts[4] &= MASK;
        let [a, b, c, d, e] = parts;
        let words = [
            a | b << 51,
            b >> 13 | c << 38,
            c >> 26 | d << 25,
            d >> 39 | e << 12,
        ];
        let mut bytes = [0; 32];
        for (bytes, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
            *bytes = word.to_le_bytes();
        }
        bytes
    }

    pub fn add(self, other: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + other.0[i]))
    }

    /// `other` must come from a product, or be one of the constants.
    pub fn subtract(self, other: Self) -> Self {
        // Twice the modulus, so that no part is negative.
        const TWICE: [u64; 5] = [2 * (MASK - 18), 2 * MASK, 2 * MASK, 2 * MASK, 2 * MASK];
        Self(core::array::from_fn(|i| self.0[i] + TWICE[i] - other.0[i]))
    }

    /// It is used in many places: a copy in each one would take up 20 KiB more.
    #[inline(never)]
    pub fn multiply(self, other: Self) -> Self {
        let mut sums = [0u128; 5];
        for (i, a) in self.0.into_iter().enumerate() {
            for (j, b) in other.0.into_iter().enumerate() {
                // What goes over 2^255 comes back multiplied by 19.
                let factor = if i + j < 5 { 1 } else { 19 };
                sums[(i + j) % 5] += u128::from(a) * u128::from(b * factor);
            }
        }
        let mut parts = [0; 5];
        let mut carry = 0;
        for (part, sum) in parts.iter_mut().zip(sums) {
            let sum = sum + carry;
            *part = sum as u64 & MASK;
            carry = sum >> 51;
        }
        let first = u128::from(parts[0]) + carry * 19;
        parts[0] = first as u64 & MASK;
        parts[1] += (first >> 51) as u64;
        Self(parts)
    }

    pub fn square(self, times: usize) -> Self {
        (0..times).fold(self, |number, _| number.multiply(number))
    }

    /// Its power 2^255 - 21.
    pub fn invert(self) -> Self {
        let (ones250, eleventh) = self.ones250();
        ones250.square(5).multiply(eleventh)
    }

    /// Its powers 2^250 - 1 and 11.
    fn ones250(self) -> (Self, Self) {
        let second = self.square(1);
        let ninth = second.square(2).multiply(self);
        let eleventh = ninth.multiply(second);
        // The name tells how many ones the exponent has, in binary.
        let ones5 = eleventh.square(1).multiply(ninth);
        let ones10 = ones5.square(5).multiply(ones5);
        let ones20 = ones10.square(10).multiply(ones10);
        let ones40 = ones20.square(20).multiply(ones20);
        let ones50 = ones40.square(10).multiply(ones10);
        let ones100 = ones50.square(50).multiply(ones50);
        let ones200 = ones100.square(100).multiply(ones100);
        (ones200.square(50).multiply(ones50), eleventh)
    }
}

#[allow(dead_code)] // The kernel does not sign anything.
impl Number {
    /// Its power 2^252 - 3, which is almost a square root.
    pub fn root_power(self) -> Self {
        self.ones250().0.square(2).multiply(self)
    }
}

fn carry(parts: &mut [u64; 5]) {
    for i in 0..4 {
        parts[i + 1] += parts[i] >> 51;
        parts[i] &= MASK;
    }
    parts[0] += 19 * (parts[4] >> 51);
    parts[4] &= MASK;
}

/// Only if the last one is 1, and it does not show whether it has done it.
pub fn swap(a: &mut Number, b: &mut Number, is_swapped: u64) {
    let mask = black_box(0u64.wrapping_sub(is_swapped));
    for (a, b) in a.0.iter_mut().zip(&mut b.0) {
        let change = (*a ^ *b) & mask;
        *a ^= change;
        *b ^= change;
    }
}

fn multiply(secret: &[u8; 32], point: &[u8; 32]) -> [u8; 32] {
    let mut secret = *secret;
    secret[0] &= 0xF8;
    secret[31] = secret[31] & 0x7F | 0x40;
    let point = Number::from_bytes(point);
    let (mut x2, mut z2, mut x3, mut z3) = (Number::ONE, Number::ZERO, point, Number::ONE);
    let mut swapped = 0;
    for i in (0..255).rev() {
        let bit = u64::from(secret[i / 8] >> (i % 8) & 1);
        swap(&mut x2, &mut x3, swapped ^ bit);
        swap(&mut z2, &mut z3, swapped ^ bit);
        swapped = bit;
        let (sum, difference) = (x2.add(z2), x2.subtract(z2));
        let (sum2, difference2) = (sum.square(1), difference.square(1));
        let change = sum2.subtract(difference2);
        let a = x3.subtract(z3).multiply(sum);
        let b = x3.add(z3).multiply(difference);
        x3 = a.add(b).square(1);
        z3 = a.subtract(b).square(1).multiply(point);
        x2 = sum2.multiply(difference2);
        const FACTOR: Number = Number([121_665, 0, 0, 0, 0]);
        z2 = change.multiply(sum2.add(change.multiply(FACTOR)));
    }
    swap(&mut x2, &mut x3, swapped);
    swap(&mut z2, &mut z3, swapped);
    x2.multiply(z2.invert()).to_bytes()
}

/// What is sent to the other end.
pub fn public_key(secret: &[u8; 32]) -> [u8; 32] {
    let mut base = [0; 32];
    base[0] = 9;
    multiply(secret, &base)
}

/// The key that both ends get. `None` if the other one has sent something that always gives the same.
pub fn shared_key(secret: &[u8; 32], other: &[u8; 32]) -> Option<[u8; 32]> {
    let key = multiply(secret, other);
    let is_any = key.iter().fold(0, |all, byte| all | byte) != 0;
    is_any.then_some(key)
}
