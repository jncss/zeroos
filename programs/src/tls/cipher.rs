//! Encryption of the data: ChaCha20-Poly1305 and AES-128-GCM.
//!
//! There are no tables nor decisions that depend on the key or on the data: how long it takes does not
//! give anything away.

use super::crypto::is_equal;
use alloc::vec::Vec;

pub const TAG_SIZE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cipher {
    ChaCha20Poly1305,
    Aes128Gcm,
}

/// One for each message with the same key.
pub type Nonce = [u8; 12];

impl Cipher {
    pub fn key_size(self) -> usize {
        match self {
            Cipher::ChaCha20Poly1305 => 32,
            Cipher::Aes128Gcm => 16,
        }
    }

    /// Encrypts `data`, and adds at the end what proves that neither it nor `header` have changed. The
    /// key must have its size.
    pub fn seal(self, key: &[u8], nonce: &Nonce, header: &[u8], data: &mut Vec<u8>) {
        let tag = match self {
            Cipher::ChaCha20Poly1305 => {
                let chacha = ChaCha::new(key, nonce);
                chacha.apply(data);
                chacha.tag(header, data)
            }
            Cipher::Aes128Gcm => {
                let gcm = Gcm::new(key, nonce);
                gcm.apply(data);
                gcm.tag(header, data)
            }
        };
        data.extend(tag);
    }

    /// Undoes `seal`. Returns `false`, and leaves `data` as it was, if something has changed.
    pub fn open(self, key: &[u8], nonce: &Nonce, header: &[u8], data: &mut Vec<u8>) -> bool {
        let Some(size) = data.len().checked_sub(TAG_SIZE) else {
            return false;
        };
        let (content, tag) = data.split_at_mut(size);
        let is_right = match self {
            Cipher::ChaCha20Poly1305 => {
                let chacha = ChaCha::new(key, nonce);
                let is_right = is_equal(&chacha.tag(header, content), tag);
                if is_right {
                    chacha.apply(content);
                }
                is_right
            }
            Cipher::Aes128Gcm => {
                let gcm = Gcm::new(key, nonce);
                let is_right = is_equal(&gcm.tag(header, content), tag);
                if is_right {
                    gcm.apply(content);
                }
                is_right
            }
        };
        if is_right {
            data.truncate(size);
        }
        is_right
    }
}

/// RFC 8439.
struct ChaCha {
    /// The block number is missing.
    state: [u32; 16],
}

impl ChaCha {
    fn new(key: &[u8], nonce: &Nonce) -> Self {
        let mut state = [0; 16];
        let parts = [b"expand 32-byte k", key, &[0; 4], nonce];
        let bytes = parts.into_iter().flatten();
        for (i, &byte) in bytes.enumerate() {
            state[i / 4] |= u32::from(byte) << (i % 4 * 8);
        }
        Self { state }
    }

    fn block(&self, number: u32) -> [u8; 64] {
        const ROUNDS: usize = 20;
        let mut start = self.state;
        start[12] = number;
        let mut state = start;
        let mut mix = |a: usize, b: usize, c: usize, d: usize| {
            state[a] = state[a].wrapping_add(state[b]);
            state[d] = (state[d] ^ state[a]).rotate_left(16);
            state[c] = state[c].wrapping_add(state[d]);
            state[b] = (state[b] ^ state[c]).rotate_left(12);
            state[a] = state[a].wrapping_add(state[b]);
            state[d] = (state[d] ^ state[a]).rotate_left(8);
            state[c] = state[c].wrapping_add(state[d]);
            state[b] = (state[b] ^ state[c]).rotate_left(7);
        };
        for _ in 0..ROUNDS / 2 {
            for i in 0..4 {
                mix(i, 4 + i, 8 + i, 12 + i);
            }
            for i in 0..4 {
                mix(i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4);
            }
        }
        let mut block = [0; 64];
        for ((bytes, word), first) in block.as_chunks_mut().0.iter_mut().zip(state).zip(start) {
            *bytes = word.wrapping_add(first).to_le_bytes();
        }
        block
    }

    /// Encrypts, or the other way round.
    fn apply(&self, data: &mut [u8]) {
        for (part, number) in data.chunks_mut(64).zip(1..) {
            mix(part, &self.block(number));
        }
    }

    /// Of what is already encrypted.
    fn tag(&self, header: &[u8], data: &[u8]) -> [u8; TAG_SIZE] {
        let mut poly = Poly1305::new(self.block(0).first_chunk().unwrap());
        for_each_block(header, data, |block| poly.add(block));
        let [header, data] = [header, data].map(|part| (part.len() as u64).to_le_bytes());
        poly.add([header, data].as_flattened().try_into().unwrap());
        poly.finish()
    }
}

fn mix(data: &mut [u8], key: &[u8]) {
    for (byte, key) in data.iter_mut().zip(key) {
        *byte ^= key;
    }
}

/// Each of the two is filled up with zeros.
fn for_each_block(header: &[u8], data: &[u8], mut f: impl FnMut(&[u8; 16])) {
    for part in header.chunks(16).chain(data.chunks(16)) {
        let mut block = [0; 16];
        block[..part.len()].copy_from_slice(part);
        f(&block);
    }
}

/// Encrypts with ChaCha20, or the other way round, as it was before it was a standard: the other one has
/// longer nonces. `block` is the number of the first one of 64 bytes.
pub fn chacha20(key: &[u8; 32], nonce: &[u8; 8], block: u32, data: &mut [u8]) {
    let mut full = [0; 12];
    full[4..].copy_from_slice(nonce);
    let chacha = ChaCha::new(key, &full);
    for (part, number) in data.chunks_mut(64).zip(block..) {
        mix(part, &chacha.block(number));
    }
}

/// What proves that some data has not changed. Each key can only be used once.
pub fn poly1305(key: &[u8; 32], data: &[u8]) -> [u8; TAG_SIZE] {
    let mut poly = Poly1305::new(key);
    let (blocks, rest) = data.as_chunks();
    for block in blocks {
        poly.add(block);
    }
    if !rest.is_empty() {
        let mut block = [0; 16];
        block[..rest.len()].copy_from_slice(rest);
        block[rest.len()] = 1;
        poly.add_parts(&block, 0);
    }
    poly.finish()
}

/// Arithmetic modulo 2^130 - 5, in parts of 44, 44 and 42 bits.
struct Poly1305 {
    key: [u64; 3],
    sum: [u64; 3],
    end: u128,
}

const BITS_44: u64 = (1 << 44) - 1;
const BITS_42: u64 = (1 << 42) - 1;

fn split(number: u128) -> [u64; 3] {
    [
        number as u64 & BITS_44,
        (number >> 44) as u64 & BITS_44,
        (number >> 88) as u64,
    ]
}

impl Poly1305 {
    fn new(key: &[u8; 32]) -> Self {
        let (factor, end) = key.split_at(16);
        let number = |bytes: &[u8]| u128::from_le_bytes(bytes.try_into().unwrap());
        Self {
            key: split(number(factor) & 0x0FFF_FFFC_0FFF_FFFC_0FFF_FFFC_0FFF_FFFF),
            sum: [0; 3],
            end: number(end),
        }
    }

    fn add(&mut self, block: &[u8; 16]) {
        self.add_parts(block, 1 << 40); // a one after each block
    }

    fn add_parts(&mut self, block: &[u8; 16], end: u64) {
        let [mut a, mut b, mut c] = split(u128::from_le_bytes(*block));
        a += self.sum[0];
        b += self.sum[1];
        c += self.sum[2] + end;
        let [d, e, f] = self.key;
        let product = |a: u64, b: u64| u128::from(a) * u128::from(b);
        // What goes over 2^130 comes back multiplied by 5; and by 4 more, as the parts add up to 132.
        let low = product(a, d) + product(b, f * 20) + product(c, e * 20);
        let middle = product(a, e) + product(b, d) + product(c, f * 20) + (low >> 44);
        let high = product(a, f) + product(b, e) + product(c, d) + (middle >> 44);
        let a = (low as u64 & BITS_44) + (high >> 42) as u64 * 5;
        self.sum = [
            a & BITS_44,
            (middle as u64 & BITS_44) + (a >> 44),
            high as u64 & BITS_42,
        ];
    }

    fn finish(self) -> [u8; TAG_SIZE] {
        let [mut a, mut b, mut c] = self.sum;
        for _ in 0..2 {
            c += b >> 44;
            b &= BITS_44;
            a += (c >> 42) * 5;
            c &= BITS_42;
            b += a >> 44;
            a &= BITS_44;
        }
        // The same minus the modulus, if it is not negative.
        let d = a + 5;
        let e = b + (d >> 44);
        let f = (c + (e >> 44)).wrapping_sub(1 << 42);
        let keep = 0u64.wrapping_sub(f >> 63);
        let choose = |old: u64, new: u64| u128::from(old & keep | new & !keep);
        let number =
            choose(a, d & BITS_44) | choose(b, e & BITS_44) << 44 | choose(c, f & BITS_42) << 88;
        number.wrapping_add(self.end).to_le_bytes()
    }
}

/// NIST SP 800-38D.
struct Gcm {
    aes: Aes,
    nonce: Nonce,
}

impl Gcm {
    fn new(key: &[u8], nonce: &Nonce) -> Self {
        Self {
            aes: Aes::new(key.try_into().unwrap()),
            nonce: *nonce,
        }
    }

    /// Four blocks, from the one with this number on.
    fn blocks(&self, number: u32) -> [u8; 64] {
        let mut blocks = [0; 64];
        for (block, number) in blocks.as_chunks_mut::<16>().0.iter_mut().zip(number..) {
            block[..12].copy_from_slice(&self.nonce);
            block[12..].copy_from_slice(&number.to_be_bytes());
        }
        self.aes.encrypt(&mut blocks);
        blocks
    }

    /// Encrypts, or the other way round.
    fn apply(&self, data: &mut [u8]) {
        for (part, number) in data.chunks_mut(64).zip((2..).step_by(4)) {
            mix(part, &self.blocks(number));
        }
    }

    /// Of what is already encrypted.
    fn tag(&self, header: &[u8], data: &[u8]) -> [u8; TAG_SIZE] {
        let mut key = [0; 64];
        self.aes.encrypt(&mut key);
        let key = u128::from_be_bytes(*key.first_chunk().unwrap());
        let mut sum = 0;
        let mut add = |block: u128| sum = multiply(sum ^ block, key);
        for_each_block(header, data, |block| add(u128::from_be_bytes(*block)));
        add((header.len() as u128 * 8) << 64 | data.len() as u128 * 8);
        let mut tag = sum.to_be_bytes();
        mix(&mut tag, &self.blocks(1)[..16]);
        tag
    }
}

/// Encrypts with AES-128 and a number that goes up with each block (CTR), or the other way round. It can be
/// done in several parts. Nothing proves that the data has not changed.
pub struct Aes128Counter {
    aes: Aes,
    counter: u128,
    blocks: [u8; 64],
    /// How much of `blocks` has been used.
    used: usize,
}

impl Aes128Counter {
    pub fn new(key: &[u8; 16], first: &[u8; 16]) -> Self {
        Self {
            aes: Aes::new(key),
            counter: u128::from_be_bytes(*first),
            blocks: [0; 64],
            used: 64,
        }
    }

    pub fn apply(&mut self, mut data: &mut [u8]) {
        while !data.is_empty() {
            if self.used == self.blocks.len() {
                for block in self.blocks.as_chunks_mut().0 {
                    *block = self.counter.to_be_bytes();
                    self.counter = self.counter.wrapping_add(1);
                }
                self.aes.encrypt(&mut self.blocks);
                self.used = 0;
            }
            let count = data.len().min(self.blocks.len() - self.used);
            let (part, rest) = data.split_at_mut(count);
            mix(part, &self.blocks[self.used..]);
            self.used += count;
            data = rest;
        }
    }
}

/// Product in the arithmetic of GCM, where the highest bit is the lowest power.
fn multiply(a: u128, b: u128) -> u128 {
    let parts = |number: u128| [number as u64, (number >> 64) as u64];
    let ([a0, a1], [b0, b1]) = (parts(a), parts(b));
    // Three products instead of four (Karatsuba).
    let low = multiply_bits(a0, b0);
    let high = multiply_bits(a1, b1);
    let middle = multiply_bits(a0 ^ a1, b0 ^ b1) ^ low ^ high;
    let (low, high) = (low ^ middle << 64, high ^ middle >> 64);
    // As the bits go the other way round, the product is one place to the right.
    let (low, high) = (low << 1, high << 1 | low >> 127);
    // Modulo x^128 + x^7 + x^2 + x + 1, in two steps.
    let fold = |x: u64| {
        let x = u128::from(x) << 64;
        x ^ x >> 1 ^ x >> 2 ^ x >> 7
    };
    let [first, second] = parts(low);
    let step = fold(first);
    let second = second ^ step as u64;
    high ^ step >> 64 ^ fold(second)
}

/// Product without carries. The normal one is used with holes between the bits, where the carries end
/// up.
fn multiply_bits(a: u64, b: u64) -> u128 {
    const HOLES: u128 = 0x1111_1111_1111_1111_1111_1111_1111_1111;
    let split = |x: u64| [0, 1, 2, 3].map(|i| u128::from(x) & HOLES << i);
    let (a, b) = (split(a), split(b));
    (0..4).fold(0, |sum, i| {
        let part = (0..4).fold(0, |sum, j| sum ^ a[j].wrapping_mul(b[(i + 4 - j) % 4]));
        sum | part & HOLES << i
    })
}

/// AES-128, with four blocks at once. Instead of 64 bytes, it works with 8 numbers: the first one has
/// the lowest bit of each byte, and so on.
struct Aes {
    round_keys: [[u64; 8]; 11],
}

fn to_bits(bytes: &[u8; 64]) -> [u64; 8] {
    let mut bits = [0; 8];
    for (i, &byte) in bytes.iter().enumerate() {
        for (bit, bits) in bits.iter_mut().enumerate() {
            *bits |= u64::from(byte >> bit & 1) << i;
        }
    }
    bits
}

fn from_bits(bits: &[u64; 8]) -> [u8; 64] {
    let mut bytes = [0; 64];
    for (i, byte) in bytes.iter_mut().enumerate() {
        for (bit, bits) in bits.iter().enumerate() {
            *byte |= ((bits >> i & 1) as u8) << bit;
        }
    }
    bytes
}

impl Aes {
    fn new(key: &[u8; 16]) -> Self {
        let mut round_key = *key;
        let mut constant = 1;
        let round_keys = core::array::from_fn(|round| {
            if round > 0 {
                let mut last = [0; 64];
                last[..4].copy_from_slice(&round_key[12..]);
                last[..4].rotate_left(1);
                let mixed = from_bits(&substitute(to_bits(&last)));
                mix(&mut round_key, &mixed[..4]);
                round_key[0] ^= constant;
                for i in 4..16 {
                    round_key[i] ^= round_key[i - 4];
                }
                // It is public: it only depends on the round.
                constant = constant << 1 ^ if constant & 0x80 != 0 { 0x1B } else { 0 };
            }
            to_bits([round_key; 4].as_flattened().try_into().unwrap())
        });
        Self { round_keys }
    }

    fn encrypt(&self, blocks: &mut [u8; 64]) {
        let add = |a: [u64; 8], b: &[u64; 8]| core::array::from_fn(|i| a[i] ^ b[i]);
        let mut bits = add(to_bits(blocks), &self.round_keys[0]);
        for round_key in &self.round_keys[1..10] {
            bits = add(mix_columns(substitute(bits).map(shift_rows)), round_key);
        }
        bits = add(substitute(bits).map(shift_rows), &self.round_keys[10]);
        *blocks = from_bits(&bits);
    }
}

/// Row `i` of each block moves `i` columns.
fn shift_rows(bits: u64) -> u64 {
    const ROW: u64 = 0x1111_1111_1111_1111;
    /// Of each 16 bits, the lowest 4, 8 and 12.
    const LOW: [u64; 4] = [
        0,
        0x000F_000F_000F_000F,
        0x00FF_00FF_00FF_00FF,
        0x0FFF_0FFF_0FFF_0FFF,
    ];
    (0..4).fold(0, |all, row| {
        let bits = bits & ROW << row;
        let shift = row * 4;
        all | (bits & !LOW[row]) >> shift | (bits & LOW[row]) << ((16 - shift) % 16)
    })
}

fn mix_columns(bits: [u64; 8]) -> [u64; 8] {
    // The next byte of each column.
    let next = |bits: u64| bits >> 1 & 0x7777_7777_7777_7777 | (bits & 0x1111_1111_1111_1111) << 3;
    let sums = bits.map(|bits| bits ^ next(bits));
    let doubles = double(sums);
    core::array::from_fn(|i| doubles[i] ^ next(bits[i]) ^ next(next(sums[i])))
}

/// Multiplies by 2 in AES arithmetic.
fn double([a, b, c, d, e, f, g, h]: [u64; 8]) -> [u64; 8] {
    [h, a ^ h, b, c ^ h, d ^ h, e, f, g]
}

fn product(a: [u64; 8], b: [u64; 8]) -> [u64; 8] {
    let mut sum = [0; 8];
    for bits in b.into_iter().rev() {
        sum = double(sum);
        for (sum, a) in sum.iter_mut().zip(a) {
            *sum ^= a & bits;
        }
    }
    sum
}

/// Raises to 2^`times`.
fn square(mut bits: [u64; 8], times: usize) -> [u64; 8] {
    for _ in 0..times {
        let [a, b, c, d, e, f, g, h] = bits;
        // Each bit goes to twice its place, and the high ones come back.
        bits = [
            a ^ e ^ g,
            e ^ g ^ h,
            b ^ f,
            e ^ f ^ g ^ h,
            c ^ e ^ h,
            f ^ g,
            d ^ f,
            g ^ h,
        ];
    }
    bits
}

/// The substitution of AES: the inverse of each byte, which is its 254th power, and a mix of its bits.
fn substitute(bits: [u64; 8]) -> [u64; 8] {
    let second = square(bits, 1);
    let third = product(second, bits);
    let twelfth = square(third, 2);
    let fifteenth = product(twelfth, third);
    let inverse = product(product(square(fifteenth, 4), twelfth), second);
    core::array::from_fn(|i| {
        let mixed = (4..8).fold(inverse[i], |sum, j| sum ^ inverse[(i + j) % 8]);
        // Bits 0, 1, 5 and 6 change: 0x63.
        if 0x63 >> i & 1 != 0 { !mixed } else { mixed }
    })
}
