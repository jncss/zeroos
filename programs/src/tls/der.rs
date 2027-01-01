//! The format of the certificates: pieces with a kind, a size and the content, which can have others
//! inside.

use alloc::{vec, vec::Vec};

pub const BOOLEAN: u8 = 0x01;
pub const INTEGER: u8 = 0x02;
pub const BITS: u8 = 0x03;
pub const BYTES: u8 = 0x04;
pub const IDENTIFIER: u8 = 0x06;
pub const UTC_TIME: u8 = 0x17;
pub const TIME: u8 = 0x18;
pub const SEQUENCE: u8 = 0x30;

/// What is left to read.
#[derive(Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Kind and content of the next piece.
    pub fn next(&mut self) -> Option<(u8, &'a [u8])> {
        let (&[kind, size], mut rest) = self.0.split_first_chunk()?;
        let mut size = usize::from(size);
        if size >= 0x80 {
            // The size is in the next bytes: up to 4, and only if it does not fit in fewer.
            let (bytes, after) = rest.split_at_checked(size - 0x80)?;
            if bytes.len() > 4 || *bytes.first()? == 0 {
                return None;
            }
            size = bytes
                .iter()
                .fold(0, |size, &byte| size << 8 | usize::from(byte));
            if size < 0x80 {
                return None;
            }
            rest = after;
        }
        let (content, rest) = rest.split_at_checked(size)?;
        self.0 = rest;
        Some((kind, content))
    }

    pub fn read(&mut self, kind: u8) -> Option<&'a [u8]> {
        self.read_optional(kind)?
    }

    /// `Some(None)` if the next piece is of another kind, or there is none. `None` if it is wrong.
    pub fn read_optional(&mut self, kind: u8) -> Option<Option<&'a [u8]>> {
        if self.0.first() != Some(&kind) {
            return Some(None);
        }
        Some(Some(self.next()?.1))
    }

    pub fn enter(&mut self, kind: u8) -> Option<Self> {
        self.read(kind).map(Self)
    }

    /// The next piece as it is, with its kind and its size.
    pub fn whole(&mut self, kind: u8) -> Option<&'a [u8]> {
        let start = self.0;
        self.read(kind)?;
        Some(&start[..start.len() - self.0.len()])
    }

    /// A positive number, without zeros in front.
    pub fn number(&mut self) -> Option<&'a [u8]> {
        let number = self.read(INTEGER)?;
        match (*number.first()?, number.get(1)) {
            // The zero keeps the next bit from being taken for the sign.
            (0, None | Some(0x80..)) => Some(&number[1..]),
            (1..0x80, _) => Some(number),
            _ => None,
        }
    }

    /// Bits that fill whole bytes.
    pub fn bits(&mut self) -> Option<&'a [u8]> {
        match self.read(BITS)? {
            [0, bytes @ ..] => Some(bytes),
            _ => None,
        }
    }

    /// Nothing else can be left.
    pub fn end(&self) -> Option<()> {
        self.is_empty().then_some(())
    }
}

/// A piece with the content of all the parts, one after another.
pub fn piece(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    let size = content.len().to_be_bytes();
    let size = &size[content.len().leading_zeros() as usize / 8..];
    let mut result = vec![kind];
    if content.len() >= 0x80 {
        result.push(0x80 | size.len() as u8);
        result.extend(size);
    } else {
        result.push(content.len() as u8);
    }
    result.extend(content);
    result
}

/// A number that is not negative, from its bytes.
pub fn positive(bytes: &[u8]) -> Vec<u8> {
    let zeros = bytes.iter().take_while(|&&byte| byte == 0).count();
    let bytes = &bytes[zeros..];
    // It keeps the next bit from being taken for the sign.
    let has_zero = bytes.first().is_none_or(|&first| first >= 0x80);
    let zero: &[u8] = if has_zero { &[0] } else { &[] };
    piece(INTEGER, &[zero, bytes])
}
