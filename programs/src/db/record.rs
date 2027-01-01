//! Records as bytes, with numbers in little-endian:
//!
//! - version of the table that it was written with: 2 bytes;
//! - which fields are null: a bit for each one, from the lowest one of the first byte on;
//! - numbers, of 8 bytes, and bools, of 1, in order;
//! - where each text or bytes field ends, in the part that follows: 4 bytes for each one;
//! - the texts and the bytes, one after another.
//!
//! What is null takes up its place too, except in the last part.

use super::{Error, Kind, Value};
use alloc::{string::String, vec, vec::Vec};

const VERSION_SIZE: usize = 2;
const END_SIZE: usize = 4;

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub is_nullable: bool,
}

/// How the fields are placed in one version of a table.
pub struct Layout {
    version: u16,
    fields: Vec<Field>,
    /// Of each field: where it is or, if its size can vary, where its end is.
    places: Vec<usize>,
    /// Where the ends start.
    ends: usize,
    /// Where the texts and the bytes start.
    data: usize,
}

impl Layout {
    pub fn new(version: u16, fields: Vec<Field>) -> Self {
        let mut ends = VERSION_SIZE + fields.len().div_ceil(8);
        for field in &fields {
            ends += fixed_size(field.kind).unwrap_or(0);
        }
        let mut fixed = VERSION_SIZE + fields.len().div_ceil(8);
        let mut data = ends;
        let place = |field: &Field| {
            let (next, size) = match fixed_size(field.kind) {
                Some(size) => (&mut fixed, size),
                None => (&mut data, END_SIZE),
            };
            *next += size;
            *next - size
        };
        let places = fields.iter().map(place).collect();
        Self {
            version,
            fields,
            places,
            ends,
            data,
        }
    }

    /// `values` has one for each field.
    pub fn encode(&self, values: &[Value]) -> Result<Vec<u8>, Error> {
        if values.len() != self.fields.len() {
            return Err(Error::WrongType(String::new()));
        }
        let mut record = vec![0; self.data];
        record[..VERSION_SIZE].copy_from_slice(&self.version.to_le_bytes());
        for (index, value) in values.iter().enumerate() {
            let (field, place) = (&self.fields[index], self.places[index]);
            let is_right = match value.kind() {
                None => field.is_nullable,
                Some(kind) => kind == field.kind,
            };
            if !is_right {
                return Err(Error::WrongType(field.name.clone()));
            }
            let mut put = |bits: u64| record[place..][..8].copy_from_slice(&bits.to_le_bytes());
            match value {
                Value::Null => record[VERSION_SIZE + index / 8] |= 1 << (index % 8),
                Value::Int(value) => put(*value as u64),
                Value::Unsigned(value) => put(*value),
                Value::Float(value) => put(value.to_bits()),
                Value::Bool(value) => record[place] = u8::from(*value),
                Value::Text(text) => record.extend(text.as_bytes()),
                Value::Bytes(bytes) => record.extend(bytes),
            }
            if fixed_size(field.kind).is_none() {
                let end = u32::try_from(record.len() - self.data);
                let end = end.map_err(|_| Error::ValueTooLarge)?;
                record[place..][..END_SIZE].copy_from_slice(&end.to_le_bytes());
            }
        }
        Ok(record)
    }

    pub fn decode(&self, record: &[u8]) -> Result<Vec<Value>, Error> {
        (0..self.fields.len())
            .map(|index| self.decode_field(record, index))
            .collect()
    }

    /// Reads only one field.
    pub fn decode_field(&self, record: &[u8], index: usize) -> Result<Value, Error> {
        const CORRUPT: Error = Error::Corrupt("wrong record");
        if version(record)? != self.version || record.len() < self.data {
            return Err(CORRUPT);
        }
        let (field, place) = (&self.fields[index], self.places[index]);
        if record[VERSION_SIZE + index / 8] & 1 << (index % 8) != 0 {
            return match field.is_nullable {
                true => Ok(Value::Null),
                false => Err(CORRUPT),
            };
        }
        let bits = || {
            let bytes = record[place..].first_chunk().copied();
            bytes.map(u64::from_le_bytes).ok_or(CORRUPT)
        };
        let end_at = |place: usize| {
            let bytes = record[place..].first_chunk().copied();
            bytes.map_or(0, u32::from_le_bytes) as usize
        };
        let bytes = || {
            let start = match place == self.ends {
                true => 0,
                false => end_at(place - END_SIZE),
            };
            record[self.data..].get(start..end_at(place)).ok_or(CORRUPT)
        };
        Ok(match field.kind {
            Kind::Int => Value::Int(bits()? as i64),
            Kind::Unsigned => Value::Unsigned(bits()?),
            Kind::Float => Value::Float(f64::from_bits(bits()?)),
            Kind::Bool => Value::Bool(record[place] != 0),
            Kind::Bytes => Value::Bytes(bytes()?.into()),
            Kind::Text => {
                let text = String::from_utf8(bytes()?.into());
                Value::Text(text.map_err(|_| Error::Corrupt("a text is not UTF-8"))?)
            }
        })
    }
}

/// Version of the table that a record was written with.
pub fn version(record: &[u8]) -> Result<u16, Error> {
    let bytes = record.first_chunk().copied();
    let version = bytes.map(u16::from_le_bytes);
    version.ok_or(Error::Corrupt("wrong record"))
}

/// `None` for those that can have any size.
fn fixed_size(kind: Kind) -> Option<usize> {
    match kind {
        Kind::Int | Kind::Unsigned | Kind::Float => Some(8),
        Kind::Bool => Some(1),
        Kind::Text | Kind::Bytes => None,
    }
}
