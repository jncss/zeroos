//! The authorities whose signature is enough. They are those of the browsers, and "make authorities"
//! brings them up to date.

use crate::base64::decode;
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
