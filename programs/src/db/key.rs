//! Keys as bytes that sort like their values.
//!
//! No value is the beginning of another one, so those of several fields go one after another, and the
//! descending order is that of the opposite bytes.

use super::{Error, Kind, Value, fold::fold};
use alloc::{string::String, vec::Vec};

/// Maximum size of a key.
pub const MAX_SIZE: usize = 1024;

const SIGN: u64 = 1 << 63;
const NAN: u64 = 0x7FF8_0000_0000_0000;
/// In texts and bytes, a 0 is followed by 0xFF, and the end is a 0 and a 1.
const ZERO: [u8; 2] = [0, 0xFF];
const END: [u8; 2] = [0, 1];

/// A part of a key.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub is_descending: bool,
    /// It can be null, which goes before everything else. There is a byte more in front.
    pub is_nullable: bool,
    /// The text is simplified with `fold`.
    pub is_text: bool,
}

/// Key with these values. There can be fewer than fields: then it is the beginning of all the keys
/// that have them. It may be longer than `MAX_SIZE`, which is no problem to look for it.
pub fn encode(fields: &[Field], values: &[Value]) -> Result<Vec<u8>, Error> {
    let mut key = Vec::new();
    if values.len() > fields.len() {
        return Err(Error::WrongType(String::new()));
    }
    for (field, value) in fields.iter().zip(values) {
        let start = key.len();
        let is_null = *value == Value::Null;
        let is_right = match value.kind() {
            None => field.is_nullable,
            Some(kind) => kind == field.kind,
        };
        if !is_right {
            return Err(Error::WrongType(field.name.clone()));
        }
        if field.is_nullable {
            key.push(u8::from(!is_null));
        }
        match value {
            Value::Null => {}
            Value::Int(value) => key.extend((*value as u64 ^ SIGN).to_be_bytes()),
            Value::Unsigned(value) => key.extend(value.to_be_bytes()),
            Value::Float(value) => key.extend(sortable(*value).to_be_bytes()),
            Value::Text(text) if field.is_text => add_bytes(&mut key, fold(text).as_bytes()),
            Value::Text(text) => add_bytes(&mut key, text.as_bytes()),
            Value::Bytes(bytes) => add_bytes(&mut key, bytes),
            Value::Bool(value) => key.push(u8::from(*value)),
        }
        if field.is_descending {
            key[start..].iter_mut().for_each(|byte| *byte = !*byte);
        }
    }
    Ok(key)
}

/// The same, but the last value is only the beginning of a text.
pub fn encode_start(fields: &[Field], values: &[Value]) -> Result<Vec<u8>, Error> {
    let mut key = encode(fields, values)?;
    match values.last() {
        Some(Value::Text(_)) => key.truncate(key.len() - END.len()),
        _ => return Err(Error::WrongType(String::new())),
    }
    Ok(key)
}

/// The values of a key, which may have only the first ones, and the bytes that come after them.
pub fn decode<'a>(fields: &[Field], key: &'a [u8]) -> Result<(Vec<Value>, &'a [u8]), Error> {
    let mut values = Vec::new();
    let mut rest = key;
    for field in fields {
        if rest.is_empty() {
            break;
        }
        let (value, after) = decode_value(field, rest).ok_or(Error::Corrupt("wrong key"))?;
        values.push(value);
        rest = after;
    }
    Ok((values, rest))
}

/// The smallest key that goes after all those that start with `start`. `None` if there is none.
pub fn after(start: &[u8]) -> Option<Vec<u8>> {
    let last = start.iter().rposition(|&byte| byte != 0xFF)?;
    let mut end = start[..=last].to_vec();
    end[last] += 1;
    Some(end)
}

/// Bits of a number that sort like it: the negative ones go first, and the largest of them before. 0 and -0 are
/// the same, and so are all those that are not a number, which go last.
fn sortable(value: f64) -> u64 {
    let bits = match value {
        _ if value.is_nan() => NAN,
        0.0 => 0,
        _ => value.to_bits(),
    };
    if bits & SIGN != 0 { !bits } else { bits | SIGN }
}

fn add_bytes(key: &mut Vec<u8>, bytes: &[u8]) {
    for &byte in bytes {
        match byte {
            0 => key.extend(ZERO),
            _ => key.push(byte),
        }
    }
    key.extend(END);
}

fn decode_value<'a>(field: &Field, key: &'a [u8]) -> Option<(Value, &'a [u8])> {
    let flip = if field.is_descending { 0xFF } else { 0 };
    let mut rest = key;
    let mut next = || {
        let (&first, after) = rest.split_first()?;
        rest = after;
        Some(first ^ flip)
    };
    if field.is_nullable {
        match next()? {
            0 => return Some((Value::Null, rest)),
            1 => {}
            _ => return None,
        }
    }
    let value = match field.kind {
        Kind::Bool => match next()? {
            0 => Value::Bool(false),
            1 => Value::Bool(true),
            _ => return None,
        },
        Kind::Text | Kind::Bytes => {
            let mut bytes = Vec::new();
            loop {
                match next()? {
                    0 => match [0, next()?] {
                        END => break,
                        ZERO => bytes.push(0),
                        _ => return None,
                    },
                    byte => bytes.push(byte),
                }
            }
            match field.kind {
                Kind::Text => Value::Text(String::from_utf8(bytes).ok()?),
                _ => Value::Bytes(bytes),
            }
        }
        Kind::Int | Kind::Unsigned | Kind::Float => {
            let mut bits = 0;
            for _ in 0..8 {
                bits = bits << 8 | u64::from(next()?);
            }
            match field.kind {
                Kind::Int => Value::Int((bits ^ SIGN) as i64),
                Kind::Unsigned => Value::Unsigned(bits),
                _ if bits & SIGN != 0 => Value::Float(f64::from_bits(bits ^ SIGN)),
                _ => Value::Float(f64::from_bits(!bits)),
            }
        }
    };
    Some((value, rest))
}
