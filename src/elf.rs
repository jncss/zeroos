//! Reads 64-bit ELF executables for AArch64, without dynamic linking.
//!
//! The file may contain anything: nothing in it is taken for granted.

use crate::space::Access;

const MACHINE_AARCH64: u16 = 183;
const TYPE_EXECUTABLE: u16 = 2;
const HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const SEGMENT_LOAD: u32 = 1;
const SEGMENT_NOTE: u32 = 4;
const FLAG_EXECUTE: u32 = 1 << 0;
const FLAG_WRITE: u32 = 1 << 1;

pub struct Program<'a> {
    /// Address of the first instruction.
    pub entry: usize,
    image: &'a [u8],
    segment_headers: &'a [[u8; PROGRAM_HEADER_SIZE]],
}

/// Piece of memory needed by the program: `data` and, up to `size`, zeros.
pub struct Segment<'a> {
    pub start: usize,
    pub size: usize,
    pub data: &'a [u8],
    pub access: Access,
}

/// Parses the header, or returns `None` if it is not an executable that can be
/// used.
pub fn parse(image: &[u8]) -> Option<Program<'_>> {
    let header = image.get(..HEADER_SIZE)?;
    let is_valid = header.starts_with(b"\x7FELF\x02\x01\x01") // 64 bits, little-endian
        && u16_at(header, 16) == TYPE_EXECUTABLE
        && u16_at(header, 18) == MACHINE_AARCH64
        && u16_at(header, 54) as usize == PROGRAM_HEADER_SIZE;
    if !is_valid {
        return None;
    }
    let count = u16_at(header, 56) as usize;
    let segment_headers = slice_at(image, u64_at(header, 32), count * PROGRAM_HEADER_SIZE)?;
    Some(Program {
        entry: u64_at(header, 24),
        image,
        segment_headers: segment_headers.as_chunks().0,
    })
}

impl<'a> Program<'a> {
    /// The version in the note of this owner and type: three numbers (size of the owner, size of the
    /// content and type), the owner and the content, which is another number. `None` if there is no
    /// such note.
    pub fn version(&self, owner: &[u8; 8], kind: u32) -> Option<u32> {
        let is_note = |header: &&[u8; PROGRAM_HEADER_SIZE]| u32_at(*header, 0) == SEGMENT_NOTE;
        self.segment_headers
            .iter()
            .filter(is_note)
            .find_map(|header| {
                let note = slice_at(self.image, u64_at(header, 8), u64_at(header, 32))?;
                let note = note.get(..24)?;
                let sizes = (u32_at(note, 0), u32_at(note, 4), u32_at(note, 8));
                (sizes == (8, 4, kind) && note[12..20] == *owner).then(|| u32_at(note, 20))
            })
    }

    /// The segments that have to be loaded. A `None` means that there is an invalid one.
    /// Addresses are checked by `AddressSpace::map`.
    pub fn segments(&self) -> impl Iterator<Item = Option<Segment<'a>>> {
        self.segment_headers
            .iter()
            .filter(|header| u32_at(*header, 0) == SEGMENT_LOAD && u64_at(*header, 40) != 0)
            .map(|header| {
                let flags = u32_at(header, 4);
                let access = match (flags & FLAG_WRITE != 0, flags & FLAG_EXECUTE != 0) {
                    (true, true) => return None,
                    (true, false) => Access::Data,
                    (false, true) => Access::Code,
                    (false, false) => Access::Constants,
                };
                Some(Segment {
                    start: u64_at(header, 16),
                    size: u64_at(header, 40),
                    data: slice_at(self.image, u64_at(header, 8), u64_at(header, 32))?,
                    access,
                })
            })
    }
}

fn slice_at(image: &[u8], offset: usize, size: usize) -> Option<&[u8]> {
    image.get(offset..offset.checked_add(size)?)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u16_at(bytes, offset) as u32 | (u16_at(bytes, offset + 2) as u32) << 16
}

fn u64_at(bytes: &[u8], offset: usize) -> usize {
    u32_at(bytes, offset) as usize | (u32_at(bytes, offset + 4) as usize) << 32
}
