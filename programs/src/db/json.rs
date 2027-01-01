//! The JSON that the definitions of the tables are saved in, which only has whole numbers.

use alloc::{string::String, vec::Vec};
use core::fmt::Write;

/// Nothing that is saved has more levels than this.
const MAX_DEPTH: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(i64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Option<Self> {
        let mut rest = text;
        let value = parse_value(&mut rest, MAX_DEPTH)?;
        rest.trim_ascii().is_empty().then_some(value)
    }

    /// A member of an object; `Null` if it is not there.
    pub fn get(&self, name: &str) -> &Json {
        let members = match self {
            Self::Object(members) => &members[..],
            _ => &[],
        };
        let member = members.iter().find(|(other, _)| other == name);
        member.map_or(&Self::Null, |(_, value)| value)
    }

    pub fn write(&self, text: &mut String) {
        match self {
            Self::Null => text.push_str("null"),
            Self::Bool(value) => _ = write!(text, "{value}"),
            Self::Number(value) => _ = write!(text, "{value}"),
            Self::Text(value) => write_text(text, value),
            Self::List(values) => {
                text.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        text.push(',');
                    }
                    value.write(text);
                }
                text.push(']');
            }
            Self::Object(members) => {
                text.push('{');
                for (index, (name, value)) in members.iter().enumerate() {
                    if index > 0 {
                        text.push(',');
                    }
                    write_text(text, name);
                    text.push(':');
                    value.write(text);
                }
                text.push('}');
            }
        }
    }
}

fn write_text(text: &mut String, value: &str) {
    text.push('"');
    for letter in value.chars() {
        match letter {
            '"' | '\\' => text.extend(['\\', letter]),
            '\0'..' ' => _ = write!(text, "\\u{:04x}", u32::from(letter)),
            _ => text.push(letter),
        }
    }
    text.push('"');
}

/// Takes something from the start of the text, after the spaces.
fn take(rest: &mut &str, start: &str) -> Option<()> {
    *rest = rest.trim_ascii_start().strip_prefix(start)?;
    Some(())
}

fn parse_value(rest: &mut &str, depth: usize) -> Option<Json> {
    let depth = depth.checked_sub(1)?;
    *rest = rest.trim_ascii_start();
    match rest.as_bytes().first()? {
        b'{' => {
            let mut members = Vec::new();
            parse_all(rest, ["{", "}"], |rest| {
                let name = parse_text(rest)?;
                take(rest, ":")?;
                members.push((name, parse_value(rest, depth)?));
                Some(())
            })?;
            Some(Json::Object(members))
        }
        b'[' => {
            let mut values = Vec::new();
            parse_all(rest, ["[", "]"], |rest| {
                values.push(parse_value(rest, depth)?);
                Some(())
            })?;
            Some(Json::List(values))
        }
        b'"' => parse_text(rest).map(Json::Text),
        _ => {
            let end = rest.find([',', ']', '}', ' ', '\n', '\r', '\t']);
            let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
            *rest = after;
            match word {
                "null" => Some(Json::Null),
                "true" => Some(Json::Bool(true)),
                "false" => Some(Json::Bool(false)),
                _ => word.parse().ok().map(Json::Number),
            }
        }
    }
}

/// What there is between two marks, with commas.
fn parse_all(
    rest: &mut &str,
    [start, end]: [&str; 2],
    mut parse: impl FnMut(&mut &str) -> Option<()>,
) -> Option<()> {
    take(rest, start)?;
    if take(rest, end).is_some() {
        return Some(());
    }
    loop {
        parse(rest)?;
        if take(rest, end).is_some() {
            return Some(());
        }
        take(rest, ",")?;
    }
}

fn parse_text(rest: &mut &str) -> Option<String> {
    take(rest, "\"")?;
    let mut text = String::new();
    loop {
        let (start, after) = rest.split_at(rest.find(['"', '\\'])?);
        text.push_str(start);
        if let Some(after) = after.strip_prefix('"') {
            *rest = after;
            return Some(text);
        }
        let mut letters = after[1..].chars();
        let letter = letters.next()?;
        *rest = letters.as_str();
        text.push(match letter {
            '"' | '\\' | '/' => letter,
            'b' => '\x08',
            'f' => '\x0C',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'u' => match parse_unit(rest)? {
                // A letter that takes up two.
                high @ 0xD800..0xDC00 => {
                    take(rest, "\\u")?;
                    let low = parse_unit(rest)?.checked_sub(0xDC00)?;
                    char::from_u32(0x10000 + ((high - 0xD800) << 10) + low)?
                }
                unit => char::from_u32(unit)?,
            },
            _ => return None,
        });
    }
}

fn parse_unit(rest: &mut &str) -> Option<u32> {
    let (digits, after) = rest.split_at_checked(4)?;
    *rest = after;
    u32::from_str_radix(digits, 16).ok()
}
