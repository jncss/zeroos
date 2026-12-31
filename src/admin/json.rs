//! Writing JSON.

use alloc::{format, string::String};
use core::fmt::{Display, Write};

/// Object that is being written.
pub struct Object(String);

impl Object {
    pub fn new() -> Self {
        Self(String::from("{"))
    }

    /// Adds something that is already JSON.
    pub fn raw(mut self, name: &str, value: &str) -> Self {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        self.0 += &format!("{}:{value}", text(name));
        self
    }

    pub fn text(self, name: &str, value: &str) -> Self {
        self.raw(name, &text(value))
    }

    /// Also for `true` and `false`.
    pub fn number(self, name: &str, value: impl Display) -> Self {
        self.raw(name, &format!("{value}"))
    }

    pub fn option(self, name: &str, value: Option<impl Display>) -> Self {
        match value {
            Some(value) => self.number(name, value),
            None => self.raw(name, "null"),
        }
    }

    pub fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// List of things that are already JSON.
pub fn list(values: impl Iterator<Item = String>) -> String {
    let mut list = String::from("[");
    for value in values {
        if list.len() > 1 {
            list.push(',');
        }
        list += &value;
    }
    list.push(']');
    list
}

pub fn text(value: &str) -> String {
    let mut text = String::from("\"");
    for letter in value.chars() {
        match letter {
            '"' | '\\' => text.extend(['\\', letter]),
            _ if letter.is_control() => {
                let _ = write!(text, "\\u{:04x}", letter as u32);
            }
            _ => text.push(letter),
        }
    }
    text.push('"');
    text
}
