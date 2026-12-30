//! Sistema de fitxers FAT32, només de lectura.

use crate::{
    lock::Mutex,
    sd::{self, BLOCK},
};
use alloc::{string::String, vec::Vec};
use core::fmt;

/// Mida màxima d'un directori segons l'especificació: 65536 entrades.
const MAX_DIRECTORY_SIZE: usize = 65536 * ENTRY_SIZE;
const ENTRY_SIZE: usize = 32;

const ATTRIBUTE_VOLUME_LABEL: u8 = 0x08;
const ATTRIBUTE_DIRECTORY: u8 = 0x10;
const ATTRIBUTE_LONG_NAME: u8 = 0x0F;

static VOLUME: Mutex<Option<Volume>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Card(sd::Error),
    NotMounted,
    NotFat32,
    Corrupt,
    NotFound,
    NotAFile,
    NotADirectory,
    NoMemory,
}

impl From<sd::Error> for Error {
    fn from(error: sd::Error) -> Self {
        Error::Card(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::Card(error) => return error.fmt(f),
            Error::NotMounted => "la targeta no esta muntada",
            Error::NotFat32 => "no hi ha cap particio FAT32",
            Error::Corrupt => "el sistema de fitxers esta malmes",
            Error::NotFound => "no s'ha trobat",
            Error::NotAFile => "no es un fitxer",
            Error::NotADirectory => "no es un directori",
            Error::NoMemory => "no hi ha prou memoria",
        })
    }
}

pub struct Entry {
    pub name: String,
    pub is_directory: bool,
    pub size: usize,
    first_cluster: u32,
}

struct Volume {
    card: sd::Card,
    /// Primer bloc de la taula d'assignació.
    table_start: u32,
    /// Bloc on comença el clúster 2, que és el primer.
    data_start: u32,
    blocks_per_cluster: u32,
    /// Primer número de clúster que ja no existeix.
    cluster_limit: u32,
    root: u32,
    /// Últim bloc llegit de la taula, i quin és.
    table_block: [u8; BLOCK],
    table_block_number: Option<u32>,
}

/// Clústers consecutius: es llegeixen d'una sola vegada.
struct Run {
    first: u32,
    count: u32,
}

/// Obre la primera partició FAT32 de la targeta.
pub fn mount(card: sd::Card) -> Result<(), Error> {
    let volume = Volume::open(card)?;
    VOLUME.with(|mounted| *mounted = Some(volume));
    Ok(())
}

/// Contingut d'un directori. Els camins se separen amb `/`, comencen sempre a
/// l'arrel i no distingeixen majúscules de minúscules.
pub fn list(path: &str) -> Result<Vec<Entry>, Error> {
    with_volume(|volume| {
        let directory = volume.find(path)?;
        if !directory.is_directory {
            return Err(Error::NotADirectory);
        }
        volume.entries(directory.first_cluster)
    })
}

/// Llegeix un fitxer sencer.
pub fn read(path: &str) -> Result<Vec<u8>, Error> {
    with_volume(|volume| {
        let file = volume.find(path)?;
        if file.is_directory {
            return Err(Error::NotAFile);
        }
        volume.read_file(&file)
    })
}

fn with_volume<R>(f: impl FnOnce(&mut Volume) -> Result<R, Error>) -> Result<R, Error> {
    VOLUME.with(|mounted| f(mounted.as_mut().ok_or(Error::NotMounted)?))
}

impl Volume {
    fn open(mut card: sd::Card) -> Result<Self, Error> {
        let mut block = [0; BLOCK];
        card.read(0, &mut block)?;
        if block[510..] != [0x55, 0xAA] {
            return Err(Error::NotFat32);
        }
        // Pot ser una taula de particions MBR o, si no n'hi ha, ja la FAT32.
        let mut start = 0;
        if &block[82..90] != b"FAT32   " {
            start = block[446..510]
                .as_chunks::<16>()
                .0
                .iter()
                .find(|partition| matches!(partition[4], 0x0B | 0x0C))
                .map(|partition| u32_at(partition, 8))
                .ok_or(Error::NotFat32)?;
            card.read(start, &mut block)?;
        }

        let bytes_per_block = u16_at(&block, 11) as usize;
        let blocks_per_cluster = block[13] as u32;
        let reserved = u16_at(&block, 14) as u32;
        let tables = block[16] as u32;
        let blocks_fat16 = u16_at(&block, 19) as u32;
        let table_size_fat16 = u16_at(&block, 22);
        let blocks = u32_at(&block, 32);
        let table_size = u32_at(&block, 36);
        let root = u32_at(&block, 44) & 0x0FFF_FFFF;
        if block[510..] != [0x55, 0xAA]
            || bytes_per_block != BLOCK
            || !blocks_per_cluster.is_power_of_two()
            || table_size_fat16 != 0
        {
            return Err(Error::NotFat32);
        }

        let blocks = if blocks == 0 { blocks_fat16 } else { blocks };
        let before_data = tables
            .checked_mul(table_size)
            .and_then(|size| size.checked_add(reserved))
            .ok_or(Error::Corrupt)?;
        let clusters = blocks.checked_sub(before_data).ok_or(Error::Corrupt)? / blocks_per_cluster;
        // La taula ha de tenir una entrada per a cada clúster, i tot plegat ha de
        // cabre en números de bloc de 32 bits.
        if start.checked_add(blocks).is_none()
            || (clusters as u64 + 2).div_ceil(BLOCK as u64 / 4) > table_size as u64
        {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            card,
            table_start: start + reserved,
            data_start: start + before_data,
            blocks_per_cluster,
            cluster_limit: clusters + 2,
            root,
            table_block: [0; BLOCK],
            table_block_number: None,
        })
    }

    fn find(&mut self, path: &str) -> Result<Entry, Error> {
        let mut current = Entry {
            name: String::new(),
            is_directory: true,
            size: 0,
            first_cluster: self.root,
        };
        for name in path.split('/').filter(|name| !name.is_empty()) {
            if !current.is_directory {
                return Err(Error::NotADirectory);
            }
            current = self
                .entries(current.first_cluster)?
                .into_iter()
                .find(|entry| same_name(&entry.name, name))
                .ok_or(Error::NotFound)?;
        }
        Ok(current)
    }

    fn entries(&mut self, first_cluster: u32) -> Result<Vec<Entry>, Error> {
        let cluster_size = self.cluster_size();
        let runs = self.runs(first_cluster, MAX_DIRECTORY_SIZE.div_ceil(cluster_size))?;
        let data = self.read_runs(&runs)?;

        let mut entries = Vec::new();
        let mut long_name = LongName::new();
        for raw in data.as_chunks::<ENTRY_SIZE>().0 {
            match (raw[0], raw[11]) {
                (0, _) => break,                          // no n'hi ha més
                (0xE5, _) => long_name = LongName::new(), // esborrada
                (_, ATTRIBUTE_LONG_NAME) => long_name.add(raw),
                (_, attributes) => {
                    let name = long_name.finish(raw).unwrap_or_else(|| short_name(raw));
                    long_name = LongName::new();
                    if attributes & ATTRIBUTE_VOLUME_LABEL != 0 || name == "." || name == ".." {
                        continue;
                    }
                    entries.push(Entry {
                        name,
                        is_directory: attributes & ATTRIBUTE_DIRECTORY != 0,
                        size: u32_at(raw, 28) as usize,
                        first_cluster: (u16_at(raw, 20) as u32) << 16 | u16_at(raw, 26) as u32,
                    });
                }
            }
        }
        Ok(entries)
    }

    fn read_file(&mut self, file: &Entry) -> Result<Vec<u8>, Error> {
        let clusters = file.size.div_ceil(self.cluster_size());
        if clusters == 0 {
            return Ok(Vec::new()); // els fitxers buits no tenen cap clúster
        }
        if clusters > (self.cluster_limit - 2) as usize {
            return Err(Error::Corrupt); // diu que és més gran que la partició
        }
        let runs = self.runs(file.first_cluster, clusters)?;
        let mut data = self.read_runs(&runs)?;
        if data.len() < file.size {
            return Err(Error::Corrupt);
        }
        data.truncate(file.size);
        Ok(data)
    }

    /// Segueix una cadena de clústers fins que s'acaba o n'hi ha `max`.
    fn runs(&mut self, first: u32, max: usize) -> Result<Vec<Run>, Error> {
        let mut runs: Vec<Run> = Vec::new();
        let mut next = Some(first);
        // Clúster pel qual s'ha passat a l'última potència de dos: si la cadena fa un
        // cercle, tard o d'hora s'hi torna.
        let mut landmark = 0;
        for step in 1..=max {
            let Some(cluster) = next else { break };
            if !(2..self.cluster_limit).contains(&cluster) || cluster == landmark {
                return Err(Error::Corrupt);
            }
            if step.is_power_of_two() {
                landmark = cluster;
            }
            match runs.last_mut() {
                Some(run) if run.first + run.count == cluster => run.count += 1,
                _ => runs.push(Run {
                    first: cluster,
                    count: 1,
                }),
            }
            next = self.next_cluster(cluster)?;
        }
        Ok(runs)
    }

    fn next_cluster(&mut self, cluster: u32) -> Result<Option<u32>, Error> {
        const ENTRIES_PER_BLOCK: u32 = BLOCK as u32 / 4;
        let number = self.table_start + cluster / ENTRIES_PER_BLOCK;
        if self.table_block_number != Some(number) {
            self.table_block_number = None; // si la lectura falla, no val res
            self.card.read(number, &mut self.table_block)?;
            self.table_block_number = Some(number);
        }
        let offset = (cluster % ENTRIES_PER_BLOCK) as usize * 4;
        let next = u32_at(&self.table_block, offset) & 0x0FFF_FFFF;
        Ok((next < 0x0FFF_FFF8).then_some(next))
    }

    fn read_runs(&mut self, runs: &[Run]) -> Result<Vec<u8>, Error> {
        let cluster_size = self.cluster_size();
        let size = runs.iter().map(|run| run.count as usize).sum::<usize>() * cluster_size;
        let mut data = Vec::new();
        data.try_reserve_exact(size).map_err(|_| Error::NoMemory)?;
        data.resize(size, 0);

        let mut rest = data.as_mut_slice();
        for run in runs {
            let (part, after) = rest.split_at_mut(run.count as usize * cluster_size);
            let block = self.data_start + (run.first - 2) * self.blocks_per_cluster;
            self.card.read(block, part)?;
            rest = after;
        }
        Ok(data)
    }

    fn cluster_size(&self) -> usize {
        self.blocks_per_cluster as usize * BLOCK
    }
}

/// Nom llarg, repartit en trossos de 13 caràcters UTF-16 que van davant de
/// l'entrada del fitxer, de l'últim al primer.
struct LongName {
    units: [u16; 20 * 13],
    /// Número de l'últim tros llegit. 0: cap de vàlid.
    piece: u8,
    checksum: u8,
}

impl LongName {
    fn new() -> Self {
        Self {
            units: [0; 20 * 13],
            piece: 0,
            checksum: 0,
        }
    }

    fn add(&mut self, raw: &[u8]) {
        let piece = raw[0] & 0x1F;
        if raw[0] & 0x40 != 0 && (1..=20).contains(&piece) {
            *self = Self::new();
            self.checksum = raw[13];
        } else if piece == 0 || piece + 1 != self.piece || raw[13] != self.checksum {
            self.piece = 0;
            return;
        }
        self.piece = piece;
        let offsets = (1..11).chain(14..26).chain(28..32).step_by(2);
        let units = &mut self.units[(piece as usize - 1) * 13..];
        for (unit, offset) in units.iter_mut().zip(offsets) {
            *unit = u16_at(raw, offset);
        }
    }

    /// El nom, si és complet i correspon a l'entrada `raw`.
    fn finish(&self, raw: &[u8]) -> Option<String> {
        let checksum = raw[..11]
            .iter()
            .fold(0u8, |sum, &byte| sum.rotate_right(1).wrapping_add(byte));
        if self.piece != 1 || self.checksum != checksum {
            return None;
        }
        let length = self.units.iter().position(|&unit| unit == 0);
        Some(String::from_utf16_lossy(
            &self.units[..length.unwrap_or(self.units.len())],
        ))
    }
}

/// Nom curt, de 8 caràcters més 3 d'extensió.
fn short_name(raw: &[u8]) -> String {
    let part = |bytes: &[u8], lowercase: bool| -> String {
        bytes
            .trim_ascii_end()
            .iter()
            .map(|&byte| match byte {
                // Els accents depenen d'una pàgina de codis que no se sap quina és.
                0x80.. => '?',
                _ if lowercase => byte.to_ascii_lowercase() as char,
                _ => byte as char,
            })
            .collect()
    };
    let mut name = part(&raw[..8], raw[12] & 0x08 != 0);
    let extension = part(&raw[8..11], raw[12] & 0x10 != 0);
    if !extension.is_empty() {
        name.push('.');
        name.push_str(&extension);
    }
    name
}

fn same_name(a: &str, b: &str) -> bool {
    let lowercase = |name: &str| {
        name.chars()
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    lowercase(a) == lowercase(b)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u16_at(bytes, offset) as u32 | (u16_at(bytes, offset + 2) as u32) << 16
}
