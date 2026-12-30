//! Lectura d'executables ELF de 64 bits per a AArch64, sense enllaç dinàmic.
//!
//! El fitxer pot contenir qualsevol cosa: no se'n dona res per bo.

use crate::space::Access;

const MACHINE_AARCH64: u16 = 183;
const TYPE_EXECUTABLE: u16 = 2;
const HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const SEGMENT_LOAD: u32 = 1;
const FLAG_EXECUTE: u32 = 1 << 0;
const FLAG_WRITE: u32 = 1 << 1;

pub struct Program<'a> {
    /// Adreça de la primera instrucció.
    pub entry: usize,
    image: &'a [u8],
    segment_headers: &'a [[u8; PROGRAM_HEADER_SIZE]],
}

/// Tros de memòria que necessita el programa: `data` i, fins a `size`, zeros.
pub struct Segment<'a> {
    pub start: usize,
    pub size: usize,
    pub data: &'a [u8],
    pub access: Access,
}

/// Interpreta la capçalera, o retorna `None` si no és un executable que es pugui
/// fer servir.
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
    /// Els segments que s'han de carregar. Un `None` vol dir que n'hi ha un que no
    /// és vàlid. Les adreces les comprova `AddressSpace::map`.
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
