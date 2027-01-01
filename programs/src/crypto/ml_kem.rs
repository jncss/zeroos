//! Agreement on a key that not even the quantum computers that there may be some day could work out
//! (ML-KEM-768, FIPS 203). As it is new, it is used together with another one, such as
//! [`super::x25519`].
//!
//! Here there is only what a server needs: it gets the public key of the other end, and answers with a
//! message from which only that end can get the key.

/// Sizes of the public key and of the message.
pub const PUBLIC_SIZE: usize = 3 * 384 + 32;
pub const MESSAGE_SIZE: usize = 3 * 320 + 128;

const MODULUS: u16 = 3329;
const N: usize = 256;

/// 256 numbers, each one less than `MODULUS`.
type Poly = [u16; N];

/// For a public key and 32 bytes of chance, returns the message for the other end and the key. `None` if
/// the public key is not right.
pub fn encapsulate(public: &[u8], chance: &[u8; 32]) -> Option<([u8; MESSAGE_SIZE], [u8; 32])> {
    let public: &[u8; PUBLIC_SIZE] = public.try_into().ok()?;
    let digest: [u8; 64] = keccak(SHA3_512, &[chance, &keccak::<32>(SHA3_256, &[public])]);
    let (key, seed) = digest.split_at(32);

    let (numbers, matrix_seed) = public.split_at(3 * 384);
    let mut own = [[0; N]; 3];
    for (poly, bytes) in own.iter_mut().zip(numbers.chunks(384)) {
        *poly = unpack(bytes)?;
    }
    let small = |number: u8| noise(&keccak(SHAKE_256, &[seed, &[number]]));
    let secret = [0, 1, 2].map(|i| transform(small(i)));

    let mut message = [0; MESSAGE_SIZE];
    let (vectors, last) = message.split_at_mut(3 * 320);
    for (i, bytes) in (0..3).zip(vectors.chunks_mut(320)) {
        let mut sum = [0; N];
        for (j, secret) in (0..3).zip(&secret) {
            add_product(&mut sum, &sample(matrix_seed, i, j), secret);
        }
        let sum = add(&undo_transform(sum), &small(3 + i));
        pack::<10>(&sum, bytes);
    }
    let mut sum = [0; N];
    for (own, secret) in own.iter().zip(&secret) {
        add_product(&mut sum, own, secret);
    }
    let content = core::array::from_fn(|i| {
        let bit = u16::from(chance[i / 8] >> (i % 8) & 1);
        bit * MODULUS.div_ceil(2)
    });
    let sum = add(&add(&undo_transform(sum), &small(6)), &content);
    pack::<4>(&sum, last);
    Some((message, key.try_into().ok()?))
}

fn multiply(a: u16, b: u16) -> u16 {
    (u32::from(a) * u32::from(b) % u32::from(MODULUS)) as u16
}

fn add(a: &Poly, b: &Poly) -> Poly {
    core::array::from_fn(|i| (a[i] + b[i]) % MODULUS)
}

/// The powers of 17, with the bits of the exponent the other way round.
const POWERS: [u16; 128] = {
    let mut powers = [0; 128];
    let mut i = 0;
    while i < 128 {
        let exponent = (i as u8).reverse_bits() >> 1;
        let (mut power, mut count) = (1u32, 0);
        while count < exponent {
            power = power * 17 % MODULUS as u32;
            count += 1;
        }
        powers[i] = power as u16;
        i += 1;
    }
    powers
};

/// To another form, in which products are much faster (NTT).
fn transform(mut poly: Poly) -> Poly {
    let mut powers = POWERS[1..].iter();
    let mut size = 128;
    while size >= 2 {
        for (part, &power) in poly.chunks_mut(2 * size).zip(&mut powers) {
            let (low, high) = part.split_at_mut(size);
            for (low, high) in low.iter_mut().zip(high) {
                let change = multiply(power, *high);
                (*low, *high) = (
                    (*low + change) % MODULUS,
                    (*low + MODULUS - change) % MODULUS,
                );
            }
        }
        size /= 2;
    }
    poly
}

fn undo_transform(mut poly: Poly) -> Poly {
    /// The inverse of 128.
    const LAST: u16 = 3303;
    let mut powers = POWERS[1..].iter().rev();
    let mut size = 2;
    while size <= 128 {
        for (part, &power) in poly.chunks_mut(2 * size).zip(&mut powers) {
            let (low, high) = part.split_at_mut(size);
            for (low, high) in low.iter_mut().zip(high) {
                let change = *high + MODULUS - *low;
                *low = (*low + *high) % MODULUS;
                *high = multiply(power, change % MODULUS);
            }
        }
        size *= 2;
    }
    poly.map(|number| multiply(number, LAST))
}

/// Adds the product of two in the other form.
fn add_product(sum: &mut Poly, a: &Poly, b: &Poly) {
    let pairs = a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0);
    for (i, (sum, (a, b))) in sum.as_chunks_mut::<2>().0.iter_mut().zip(pairs).enumerate() {
        let power = POWERS[64 + i / 2];
        let power = if i % 2 == 0 { power } else { MODULUS - power };
        let first = multiply(a[0], b[0]) + multiply(multiply(a[1], b[1]), power);
        let second = multiply(a[0], b[1]) + multiply(a[1], b[0]);
        sum[0] = (sum[0] + first) % MODULUS;
        sum[1] = (sum[1] + second) % MODULUS;
    }
}

/// One of the numbers of the matrix, which are all public. They are in the other form.
fn sample(seed: &[u8], i: u8, j: u8) -> Poly {
    let mut sponge = Sponge::new(SHAKE_128, &[seed, &[i, j]]);
    let mut poly = [0; N];
    let mut count = 0;
    while count < N {
        let [a, b, c] = core::array::from_fn(|_| u16::from(sponge.next()));
        for number in [a | (b & 0xF) << 8, b >> 4 | c << 4] {
            if number < MODULUS && count < N {
                poly[count] = number;
                count += 1;
            }
        }
    }
    poly
}

/// Small numbers, from -2 to 2.
fn noise(chance: &[u8; 128]) -> Poly {
    core::array::from_fn(|i| {
        let bits = u16::from(chance[i / 2] >> (i % 2 * 4));
        let plus = (bits & 1) + (bits >> 1 & 1);
        let minus = (bits >> 2 & 1) + (bits >> 3 & 1);
        (plus + MODULUS - minus) % MODULUS
    })
}

/// `None` if any number is too large.
fn unpack(bytes: &[u8]) -> Option<Poly> {
    let mut poly = [0; N];
    for (two, bytes) in poly
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(bytes.as_chunks::<3>().0)
    {
        let [a, b, c] = bytes.map(u16::from);
        *two = [a | (b & 0xF) << 8, b >> 4 | c << 4];
    }
    poly.iter().all(|&number| number < MODULUS).then_some(poly)
}

/// Keeps only some of the bits of each number, rounded.
fn pack<const BITS: usize>(poly: &Poly, bytes: &mut [u8]) {
    bytes.fill(0);
    for (i, &number) in poly.iter().enumerate() {
        // Dividing by multiplying, as some divisions take longer with some numbers.
        const INVERSE: u64 = (1 << 36) / MODULUS as u64 + 1;
        let scaled = (u64::from(number) << BITS) + u64::from(MODULUS / 2);
        let short = (scaled * INVERSE >> 36) as usize & ((1 << BITS) - 1);
        for bit in 0..BITS {
            let place = i * BITS + bit;
            bytes[place / 8] |= ((short >> bit & 1) as u8) << (place % 8);
        }
    }
}

/// How many bytes are taken each time, and what is added at the end.
type Kind = (usize, u8);
const SHA3_256: Kind = (136, 6);
const SHA3_512: Kind = (72, 6);
const SHAKE_128: Kind = (168, 0x1F);
const SHAKE_256: Kind = (136, 0x1F);

fn keccak<const SIZE: usize>(kind: Kind, parts: &[&[u8]]) -> [u8; SIZE] {
    let mut sponge = Sponge::new(kind, parts);
    core::array::from_fn(|_| sponge.next())
}

/// SHA-3 (FIPS 202).
struct Sponge {
    state: [u64; 25],
    rate: usize,
    place: usize,
}

impl Sponge {
    fn new((rate, end): Kind, parts: &[&[u8]]) -> Self {
        let mut sponge = Self {
            state: [0; 25],
            rate,
            place: 0,
        };
        for &byte in parts.iter().copied().flatten() {
            sponge.mix(sponge.place, byte);
            sponge.advance();
        }
        sponge.mix(sponge.place, end);
        sponge.mix(rate - 1, 0x80);
        sponge.place = rate - 1;
        sponge.advance();
        sponge
    }

    fn mix(&mut self, place: usize, byte: u8) {
        self.state[place / 8] ^= u64::from(byte) << (place % 8 * 8);
    }

    fn advance(&mut self) {
        self.place += 1;
        if self.place == self.rate {
            permute(&mut self.state);
            self.place = 0;
        }
    }

    fn next(&mut self) -> u8 {
        let byte = (self.state[self.place / 8] >> (self.place % 8 * 8)) as u8;
        self.advance();
        byte
    }
}

fn permute(state: &mut [u64; 25]) {
    const ROUNDS: usize = 24;
    let mut chance = 1u8;
    for _ in 0..ROUNDS {
        let columns: [u64; 5] =
            core::array::from_fn(|x| (0..5).fold(0, |all, y| all ^ state[x + 5 * y]));
        for (i, part) in state.iter_mut().enumerate() {
            *part ^= columns[(i + 4) % 5] ^ columns[(i + 1) % 5].rotate_left(1);
        }
        // Each one goes to another place, and its bits turn.
        let (mut x, mut y, mut last) = (1, 0, state[1]);
        for step in 1..=ROUNDS as u32 {
            (x, y) = (y, (2 * x + 3 * y) % 5);
            let turned = last.rotate_left(step * (step + 1) / 2 % 64);
            last = core::mem::replace(&mut state[x + 5 * y], turned);
        }
        for row in state.as_chunks_mut::<5>().0 {
            let old = *row;
            for (i, part) in row.iter_mut().enumerate() {
                *part ^= !old[(i + 1) % 5] & old[(i + 2) % 5];
            }
        }
        // The constant of each round.
        for bit in 0..7 {
            if chance & 1 != 0 {
                state[0] ^= 1 << ((1 << bit) - 1);
            }
            chance = chance << 1 ^ if chance & 0x80 != 0 { 0x71 } else { 0 };
        }
    }
}
