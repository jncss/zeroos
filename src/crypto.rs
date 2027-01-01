//! Cryptography: SHA-1, key derivation and AES-128 for WPA2, SHA-256 for the updates, and
//! HMAC for both.
//!
//! It favors clarity over speed. Network data is encrypted by the Wi-Fi chip: this is only
//! used to agree on the keys and to check the updates. The library of the programs also uses this file,
//! for its encrypted connections.

use alloc::vec::Vec;

const BLOCK: usize = 64;
const SHA1_SIZE: usize = 20;

/// What changes from one hash function to another: the state, and how a block is mixed into
/// it.
trait State: Clone {
    type Digest: AsRef<[u8]>;
    const START: Self;
    fn compress(&mut self, block: &[u8; BLOCK]);
    fn digest(&self) -> Self::Digest;
}

#[derive(Clone)]
struct Hash<S> {
    state: S,
    block: [u8; BLOCK],
    /// Bytes processed so far. Those that do not fill a block are in `block`.
    size: usize,
}

impl<S: State> Hash<S> {
    fn new() -> Self {
        Self {
            state: S::START,
            block: [0; BLOCK],
            size: 0,
        }
    }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            self.block[self.size % BLOCK] = byte;
            self.size += 1;
            if self.size.is_multiple_of(BLOCK) {
                self.state.compress(&self.block);
            }
        }
    }

    fn finish(mut self) -> S::Digest {
        let bits = self.size as u64 * 8;
        self.update(&[0x80]);
        while self.size % BLOCK != BLOCK - 8 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        self.state.digest()
    }
}

#[derive(Clone)]
struct Sha1([u32; 5]);

impl State for Sha1 {
    type Digest = [u8; SHA1_SIZE];

    const START: Self = Self([
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ]);

    fn compress(&mut self, block: &[u8; BLOCK]) {
        let mut words = [0; 80];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            let mixed = words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16];
            words[i] = mixed.rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.0;
        for (i, word) in words.into_iter().enumerate() {
            let (f, constant) = match i / 20 {
                0 => (b & c | !b & d, 0x5A82_7999),
                1 => (b ^ c ^ d, 0x6ED9_EBA1),
                2 => (b & c | b & d | c & d, 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(word);
            (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
        }
        for (state, value) in self.0.iter_mut().zip([a, b, c, d, e]) {
            *state = state.wrapping_add(value);
        }
    }

    fn digest(&self) -> Self::Digest {
        to_bytes(&self.0)
    }
}

#[derive(Clone)]
struct Sha256([u32; 8]);

impl State for Sha256 {
    type Digest = [u8; 32];

    const START: Self = Self([
        0x6A09_E667,
        0xBB67_AE85,
        0x3C6E_F372,
        0xA54F_F53A,
        0x510E_527F,
        0x9B05_688C,
        0x1F83_D9AB,
        0x5BE0_CD19,
    ]);

    fn compress(&mut self, block: &[u8; BLOCK]) {
        let mut words = [0u32; 64];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let (a, b) = (words[i - 15], words[i - 2]);
            words[i] = words[i - 16]
                .wrapping_add(a.rotate_right(7) ^ a.rotate_right(18) ^ a >> 3)
                .wrapping_add(words[i - 7])
                .wrapping_add(b.rotate_right(17) ^ b.rotate_right(19) ^ b >> 10);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.0;
        for (word, constant) in words.into_iter().zip(SHA256_CONSTANTS) {
            let first = h
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add(e & f ^ !e & g)
                .wrapping_add(constant)
                .wrapping_add(word);
            let second = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                .wrapping_add(a & b ^ a & c ^ b & c);
            (h, g, f, e) = (g, f, e, d.wrapping_add(first));
            (d, c, b, a) = (c, b, a, first.wrapping_add(second));
        }
        for (state, value) in self.0.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *state = state.wrapping_add(value);
        }
    }

    fn digest(&self) -> Self::Digest {
        to_bytes(&self.0)
    }
}

/// First bits of the decimals of the cube roots of the first 64 prime numbers.
#[rustfmt::skip]
const SHA256_CONSTANTS: [u32; 64] = [
    0x428A_2F98, 0x7137_4491, 0xB5C0_FBCF, 0xE9B5_DBA5, 0x3956_C25B, 0x59F1_11F1,
    0x923F_82A4, 0xAB1C_5ED5, 0xD807_AA98, 0x1283_5B01, 0x2431_85BE, 0x550C_7DC3,
    0x72BE_5D74, 0x80DE_B1FE, 0x9BDC_06A7, 0xC19B_F174, 0xE49B_69C1, 0xEFBE_4786,
    0x0FC1_9DC6, 0x240C_A1CC, 0x2DE9_2C6F, 0x4A74_84AA, 0x5CB0_A9DC, 0x76F9_88DA,
    0x983E_5152, 0xA831_C66D, 0xB003_27C8, 0xBF59_7FC7, 0xC6E0_0BF3, 0xD5A7_9147,
    0x06CA_6351, 0x1429_2967, 0x27B7_0A85, 0x2E1B_2138, 0x4D2C_6DFC, 0x5338_0D13,
    0x650A_7354, 0x766A_0ABB, 0x81C2_C92E, 0x9272_2C85, 0xA2BF_E8A1, 0xA81A_664B,
    0xC24B_8B70, 0xC76C_51A3, 0xD192_E819, 0xD699_0624, 0xF40E_3585, 0x106A_A070,
    0x19A4_C116, 0x1E37_6C08, 0x2748_774C, 0x34B0_BCB5, 0x391C_0CB3, 0x4ED8_AA4A,
    0x5B9C_CA4F, 0x682E_6FF3, 0x748F_82EE, 0x78A5_636F, 0x84C8_7814, 0x8CC7_0208,
    0x90BE_FFFA, 0xA450_6CEB, 0xBEF9_A3F7, 0xC671_78F2,
];

fn to_bytes<const N: usize>(words: &[u32]) -> [u8; N] {
    let mut bytes = [0; N];
    for (bytes, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
        *bytes = word.to_be_bytes();
    }
    bytes
}

/// HMAC with an already prepared key, to use it more than once.
#[derive(Clone)]
struct Hmac<S> {
    inner: Hash<S>,
    outer: Hash<S>,
}

impl<S: State> Hmac<S> {
    fn new(key: &[u8]) -> Self {
        let mut block = [0; BLOCK];
        if key.len() > BLOCK {
            let mut hash = Hash::<S>::new();
            hash.update(key);
            let digest = hash.finish();
            block[..digest.as_ref().len()].copy_from_slice(digest.as_ref());
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let keyed = |pad: u8| {
            let mut hash = Hash::new();
            hash.update(&block.map(|byte| byte ^ pad));
            hash
        };
        Self {
            inner: keyed(0x36),
            outer: keyed(0x5C),
        }
    }

    fn digest(&self, parts: &[&[u8]]) -> S::Digest {
        let mut inner = self.inner.clone();
        for part in parts {
            inner.update(part);
        }
        let mut outer = self.outer.clone();
        outer.update(inner.finish().as_ref());
        outer.finish()
    }
}

/// The data is that of all the parts, one after another.
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Hash::<Sha256>::new();
    for part in parts {
        hash.update(part);
    }
    hash.finish()
}

/// The data is that of all the parts, one after another.
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    Hmac::<Sha256>::new(key).digest(parts)
}

pub fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; SHA1_SIZE] {
    Hmac::<Sha1>::new(key).digest(&[data])
}

/// 32-byte key derived from a password (PBKDF2, with the 4096 rounds of WPA2).
pub fn password_key(password: &[u8], salt: &[u8]) -> [u8; 32] {
    const ROUNDS: usize = 4096;
    let hmac = Hmac::<Sha1>::new(password);
    let mut key = [0; 32];
    for (part, number) in key.chunks_mut(SHA1_SIZE).zip(1u32..) {
        let mut last = hmac.digest(&[salt, &number.to_be_bytes()]);
        let mut result = last;
        for _ in 1..ROUNDS {
            last = hmac.digest(&[&last]);
            for (byte, other) in result.iter_mut().zip(last) {
                *byte ^= other;
            }
        }
        part.copy_from_slice(&result[..part.len()]);
    }
    key
}

/// 32-byte key derived from a password (PBKDF2 with SHA-256). The more rounds, the longer it takes
/// to try out passwords.
pub fn slow_key(password: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    let hmac = Hmac::<Sha256>::new(password);
    let mut last = hmac.digest(&[salt, &1u32.to_be_bytes()]);
    let mut key = last;
    for _ in 1..rounds {
        last = hmac.digest(&[&last]);
        for (byte, other) in key.iter_mut().zip(last) {
            *byte ^= other;
        }
    }
    key
}

/// Key derivation function from the 802.11 standard.
pub fn derive<const N: usize>(key: &[u8], label: &str, data: &[u8]) -> [u8; N] {
    let hmac = Hmac::<Sha1>::new(key);
    let mut result = [0; N];
    for (part, number) in result.chunks_mut(SHA1_SIZE).zip(0u8..) {
        let digest = hmac.digest(&[label.as_bytes(), &[0], data, &[number]]);
        part.copy_from_slice(&digest[..part.len()]);
    }
    result
}

/// Compares without the time taken revealing where the first difference is.
pub fn is_equal(a: &[u8], b: &[u8]) -> bool {
    let difference = a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && core::hint::black_box(difference) == 0
}

/// Substitution of each byte in AES, and its inverse.
const SUBSTITUTION: [u8; 256] = substitution();
const INVERSE: [u8; 256] = {
    let mut inverse = [0; 256];
    let mut i = 0;
    while i < 256 {
        inverse[SUBSTITUTION[i] as usize] = i as u8;
        i += 1;
    }
    inverse
};

const fn substitution() -> [u8; 256] {
    let mut table = [0; 256];
    // `p` goes through all the values except zero, and `q` is always its inverse.
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p ^= double(p);
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let mixed = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        table[p as usize] = mixed ^ 0x63;
        if p == 1 {
            break;
        }
    }
    table[0] = 0x63;
    table
}

/// Multiplies by 2 in AES arithmetic.
const fn double(value: u8) -> u8 {
    value << 1 ^ if value & 0x80 != 0 { 0x1B } else { 0 }
}

struct Aes {
    round_keys: [[u8; 16]; 11],
}

impl Aes {
    fn new(key: &[u8; 16]) -> Self {
        let mut round_keys = [*key; 11];
        let mut constant = 1;
        for round in 1..11 {
            let previous = round_keys[round - 1];
            let next = &mut round_keys[round];
            for i in 0..16 {
                let mixed = match i {
                    0..4 => SUBSTITUTION[previous[12 + (i + 1) % 4] as usize],
                    _ => next[i - 4],
                };
                next[i] = previous[i] ^ mixed;
                if i == 0 {
                    next[0] ^= constant;
                }
            }
            constant = double(constant);
        }
        Self { round_keys }
    }

    fn decrypt(&self, block: &mut [u8; 16]) {
        let add_key = |block: &mut [u8; 16], round: usize| {
            for (byte, key) in block.iter_mut().zip(self.round_keys[round]) {
                *byte ^= key;
            }
        };
        add_key(block, 10);
        for round in (0..10).rev() {
            let shifted = *block;
            for (i, byte) in shifted.into_iter().enumerate() {
                // Row `i % 4` moves back this number of columns.
                block[(i + i % 4 * 4) % 16] = INVERSE[byte as usize];
            }
            add_key(block, round);
            if round == 0 {
                break;
            }
            for column in block.as_chunks_mut::<4>().0 {
                let [a, b, c, d] = *column;
                let mix = |e: u8, b: u8, d: u8, n: u8| {
                    let (e2, b2, d2, n2) = (double(e), double(b), double(d), double(n));
                    let (e4, b4, d4, n4) = (double(e2), double(b2), double(d2), double(n2));
                    // 14 · e + 11 · b + 13 · d + 9 · n
                    let eights = double(e4 ^ b4 ^ d4 ^ n4);
                    eights ^ e4 ^ e2 ^ b2 ^ b ^ d4 ^ d ^ n
                };
                *column = [
                    mix(a, b, c, d),
                    mix(b, c, d, a),
                    mix(c, d, a, b),
                    mix(d, a, b, c),
                ];
            }
        }
    }
}

/// Decrypts keys encrypted with another one (RFC 3394). Returns `None` if the key is
/// wrong or the data has been modified.
pub fn unwrap_keys(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    const CHECK: [u8; 8] = [0xA6; 8];
    const ROUNDS: usize = 6;
    let (parts, []) = data.as_chunks::<8>() else {
        return None;
    };
    let (mut check, parts) = (*parts.first()?, &parts[1..]);
    if parts.len() < 2 {
        return None;
    }
    let mut result = parts.as_flattened().to_vec();
    let aes = Aes::new(key);
    for round in (0..ROUNDS).rev() {
        for (i, part) in result.as_chunks_mut::<8>().0.iter_mut().enumerate().rev() {
            let step = (round * parts.len() + i + 1) as u64;
            let mixed = u64::from_be_bytes(check) ^ step;
            let mut block = [0; 16];
            block[..8].copy_from_slice(&mixed.to_be_bytes());
            block[8..].copy_from_slice(part);
            aes.decrypt(&mut block);
            check.copy_from_slice(&block[..8]);
            part.copy_from_slice(&block[8..]);
        }
    }
    is_equal(&check, &CHECK).then_some(result)
}
