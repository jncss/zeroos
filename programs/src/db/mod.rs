//! The engine of a database in a file, which is the one of goisam (https://github.com/jncss/goisam),
//! with the same format: its tool can check, show and change the files on a computer. Each part only
//! knows those below it:
//!
//! - `record`: the values of a record, as bytes; `key`: those of a key, as bytes that sort like them.
//! - `tree`: sorted keys with their values, in as many trees as needed; `node`: a page of a tree.
//! - `adapt`: tables for the structs of the programs; `structure`: changes to those of any file.
//! - `pages`: pages and transactions; `free`: the pages that can be used again.
//!
//! Pages that are in use are never modified. A transaction writes its pages in free ones, and then the meta
//! page that leads to them, in a single block. If the power is cut before that, the other meta page still leads
//! to what there was. This asks two things of the card, and the kernel does both: what has been written is there
//! when the call returns, and one block is changed whole or not at all.
//!
//! goisam also lets others read while somebody writes. Here the kernel lends the file to one that writes
//! or to many that read, so nobody can be reading an old page when it is used again.

// Some things are only for the tests.
#![allow(dead_code)]

mod adapt;
mod crc;
mod database;
#[doc(hidden)]
pub mod fields;
mod fold;
mod free;
#[doc(hidden)]
pub mod json;
#[doc(hidden)]
pub mod key;
#[doc(hidden)]
pub mod manage;
#[doc(hidden)]
pub mod node;
#[doc(hidden)]
pub mod pages;
mod query;
#[doc(hidden)]
pub mod record;
#[doc(hidden)]
pub mod schema;
#[doc(hidden)]
pub mod structure;
mod table;
#[doc(hidden)]
pub mod tree;

// The kernel, which also has this, does not need them.
#[allow(unused_imports)]
#[doc(hidden)]
pub use self::{crc::checksum, fold::fold};
// The tests do not need all of them.
#[allow(unused_imports)]
pub use self::{
    database::{Changes, Database, View},
    fields::{FieldType, Record, Values},
    query::Query,
};
use alloc::{string::String, vec::Vec};
use core::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The file cannot be read or written. With `Timeout`, other programs have had it for too long.
    File(crate::Error),
    /// The file is not a database.
    NotADatabase,
    /// The file has this version of the format, or uses something that only a newer one knows.
    Version(u32),
    /// The file is damaged.
    Corrupt(&'static str),
    /// A key, or an entry of an index, takes up too much.
    KeyTooLarge,
    ValueTooLarge,
    /// The value of a field is of another type, or is missing.
    WrongType(String),
    /// Something has failed halfway, and the transaction can no longer be saved.
    Broken,
    /// There is no table with this name: `Database::prepare` makes them.
    NoTable(String),
    /// The table has no index with this name.
    NoIndex(String),
    /// The struct is wrong, or does not go with the table that there is.
    Definition(String),
    /// There is no record with this key.
    NotFound,
    /// Another record already has the same value in these fields, as in "clients.email".
    Duplicate(String),
    /// This field refers to a record that does not exist, as in "invoices.client".
    NoReference(String),
    /// A record cannot be removed, as others refer to it with this field, as in "invoices.client".
    InUse(String),
    /// The serial field has used up its numbers.
    SerialFull,
    /// For the programs, which can return it to undo what they have changed. Nothing else gives it.
    Cancelled,
}

impl From<crate::Error> for Error {
    fn from(error: crate::Error) -> Self {
        Self::File(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::File(error) => error.fmt(f),
            Self::NotADatabase => f.write_str("the file is not a database"),
            Self::Version(version) => {
                write!(
                    f,
                    "the database has another version of the format: {version}"
                )
            }
            Self::Corrupt(what) => write!(f, "the database is damaged: {what}"),
            Self::KeyTooLarge => f.write_str("the key is too large"),
            Self::ValueTooLarge => f.write_str("the value is too large"),
            Self::WrongType(field) => write!(f, "wrong value for the field \"{field}\""),
            Self::Broken => f.write_str("the transaction has failed before, and cannot be saved"),
            Self::NoTable(name) => write!(f, "there is no table \"{name}\""),
            Self::NoIndex(name) => write!(f, "there is no index \"{name}\""),
            Self::Definition(what) => write!(f, "wrong struct for the table: {what}"),
            Self::NotFound => f.write_str("the record does not exist"),
            Self::Duplicate(fields) => {
                write!(f, "there is already a record with the same {fields}")
            }
            Self::NoReference(field) => write!(f, "the record of {field} does not exist"),
            Self::InUse(field) => write!(f, "there are records that refer to it in {field}"),
            Self::SerialFull => f.write_str("there are no more numbers for the serial field"),
            Self::Cancelled => f.write_str("the changes have been cancelled"),
        }
    }
}

/// Type of a field, with the number that it has in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Int = 1,
    Unsigned,
    Float,
    Text,
    Bytes,
    Bool,
}

impl Kind {
    pub fn from_number(number: u64) -> Option<Self> {
        use Kind::*;
        let all = [Int, Unsigned, Float, Text, Bytes, Bool];
        all.into_iter().find(|kind| *kind as u64 == number)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Unsigned(u64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    Bool(bool),
}

impl Value {
    /// `None` if it is null, which any kind can be.
    pub fn kind(&self) -> Option<Kind> {
        Some(match self {
            Self::Null => return None,
            Self::Int(_) => Kind::Int,
            Self::Unsigned(_) => Kind::Unsigned,
            Self::Float(_) => Kind::Float,
            Self::Text(_) => Kind::Text,
            Self::Bytes(_) => Kind::Bytes,
            Self::Bool(_) => Kind::Bool,
        })
    }
}
