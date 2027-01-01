//! The authorities whose signature is enough. They are those of the browsers, and "make authorities"
//! brings them up to date.

use alloc::vec::Vec;

/// For each one, a line with its name and another one with what identifies it in certificates and its
/// public key, in Base64.
#[derive(Clone, Copy)]
pub struct Authorities(pub &'static str);

pub const ALL: Authorities = Authorities(include_str!("authorities.txt"));

impl Authorities {
    /// The public keys of those that are identified like this. There can be more than one.
    pub fn keys(self, subject: &[u8]) -> impl Iterator<Item = Vec<u8>> {
        let lines = self.0.lines().filter(|line| !line.starts_with('#'));
        lines.filter_map(move |line| {
            let (other, key) = line.split_once(' ')?;
            (decode(other)? == subject).then(|| decode(key))?
        })
    }
}

/// Undoes Base64.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    Some(bytes)
}
