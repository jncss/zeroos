//! Criptografia que necessita WPA2: SHA-1, HMAC, derivació de claus i AES-128.
//!
//! Prioritza la claredat a la velocitat. Les dades de la xarxa les xifra el xip Wi-Fi: això
//! només es fa servir per acordar les claus.

use alloc::vec::Vec;

const BLOCK: usize = 64;
const DIGEST: usize = 20;

#[derive(Clone)]
struct Sha1 {
    state: [u32; 5],
    block: [u8; BLOCK],
    /// Bytes processats fins ara. Els que no omplen un bloc són a `block`.
    size: usize,
}

impl Sha1 {
    fn new() -> Self {
        Self {
            state: [
                0x6745_2301,
                0xEFCD_AB89,
                0x98BA_DCFE,
                0x1032_5476,
                0xC3D2_E1F0,
            ],
            block: [0; BLOCK],
            size: 0,
        }
    }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            self.block[self.size % BLOCK] = byte;
            self.size += 1;
            if self.size.is_multiple_of(BLOCK) {
                self.compress();
            }
        }
    }

    fn finish(mut self) -> [u8; DIGEST] {
        let bits = self.size as u64 * 8;
        self.update(&[0x80]);
        while self.size % BLOCK != BLOCK - 8 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut digest = [0; DIGEST];
        for (bytes, word) in digest.as_chunks_mut().0.iter_mut().zip(self.state) {
            *bytes = word.to_be_bytes();
        }
        digest
    }

    fn compress(&mut self) {
        let mut words = [0; 80];
        for (word, bytes) in words.iter_mut().zip(self.block.as_chunks().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            let mixed = words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16];
            words[i] = mixed.rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.state;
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
        for (state, value) in self.state.iter_mut().zip([a, b, c, d, e]) {
            *state = state.wrapping_add(value);
        }
    }
}

/// HMAC-SHA1 amb una clau ja preparada, per fer-la servir més d'un cop.
#[derive(Clone)]
struct Hmac {
    inner: Sha1,
    outer: Sha1,
}

impl Hmac {
    fn new(key: &[u8]) -> Self {
        let mut block = [0; BLOCK];
        if key.len() > BLOCK {
            let mut hash = Sha1::new();
            hash.update(key);
            block[..DIGEST].copy_from_slice(&hash.finish());
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let keyed = |pad: u8| {
            let mut hash = Sha1::new();
            hash.update(&block.map(|byte| byte ^ pad));
            hash
        };
        Self {
            inner: keyed(0x36),
            outer: keyed(0x5C),
        }
    }

    fn digest(&self, parts: &[&[u8]]) -> [u8; DIGEST] {
        let mut inner = self.inner.clone();
        for part in parts {
            inner.update(part);
        }
        let mut outer = self.outer.clone();
        outer.update(&inner.finish());
        outer.finish()
    }
}

pub fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; DIGEST] {
    Hmac::new(key).digest(&[data])
}

/// Clau de 32 bytes a partir d'una contrasenya (PBKDF2, amb les 4096 voltes de WPA2).
pub fn password_key(password: &[u8], salt: &[u8]) -> [u8; 32] {
    const ROUNDS: usize = 4096;
    let hmac = Hmac::new(password);
    let mut key = [0; 32];
    for (part, number) in key.chunks_mut(DIGEST).zip(1u32..) {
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

/// Funció de derivació de claus de l'estàndard 802.11.
pub fn derive<const N: usize>(key: &[u8], label: &str, data: &[u8]) -> [u8; N] {
    let hmac = Hmac::new(key);
    let mut result = [0; N];
    for (part, number) in result.chunks_mut(DIGEST).zip(0u8..) {
        let digest = hmac.digest(&[label.as_bytes(), &[0], data, &[number]]);
        part.copy_from_slice(&digest[..part.len()]);
    }
    result
}

/// Compara sense que el temps que triga digui on hi ha la primera diferència.
pub fn is_equal(a: &[u8], b: &[u8]) -> bool {
    let difference = a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && core::hint::black_box(difference) == 0
}

/// Substitució de cada byte a l'AES, i la inversa.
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
    // `p` recorre tots els valors tret del zero, i `q` n'és sempre l'invers.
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

/// Multiplica per 2 en l'aritmètica de l'AES.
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
                // La fila `i % 4` torna aquest nombre de columnes enrere.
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

/// Desxifra unes claus xifrades amb una altra (RFC 3394). Retorna `None` si la clau no és la
/// bona o s'han modificat les dades.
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
