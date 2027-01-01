//! What a table is like, and how it is saved in the catalog: in JSON, with the names that goisam uses.
//!
//! Fields are never removed from the definition, so that the records of any version can be read. Each one tells
//! which version it was added in and, if it is no longer there, which one it was dropped in.

use super::{
    Error, Kind, Value,
    json::Json,
    key,
    pages::PageId,
    record::{self, Layout},
};
use crate::base64::{decode, encode};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    rc::Rc,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::cell::RefCell;

const MAX_NAME: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Definition {
    pub name: String,
    pub version: u16,
    pub fields: Vec<Field>,
    pub key: Vec<Part>,
    pub root: PageId,
    pub indexes: Vec<Index>,
    /// Last value of the serial field.
    pub serial: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub is_nullable: bool,
    pub is_serial: bool,
    pub reference: Option<Reference>,
    /// The number is a date: microseconds since 1970.
    pub is_time: bool,
    /// What the records from before the field have, as a record with only this one.
    pub default: Option<Vec<u8>>,
    pub added: u16,
    /// 0 if it is still there.
    pub dropped: u16,
}

/// The value of the field is the key of a record of another table, or null.
#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub table: String,
    /// Those that refer to a record are removed with it. Otherwise, it cannot be removed.
    pub is_cascade: bool,
}

/// Field of a key.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub field: usize,
    pub is_descending: bool,
    pub is_text: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    pub name: String,
    pub is_unique: bool,
    pub parts: Vec<Part>,
    pub root: PageId,
}

impl Field {
    /// One without anything special, as those that a new table has.
    pub fn new(name: &str, kind: Kind) -> Self {
        Self {
            name: name.into(),
            kind,
            is_nullable: false,
            is_serial: false,
            reference: None,
            is_time: false,
            default: None,
            added: 1,
            dropped: 0,
        }
    }

    /// The default value is saved in this way.
    fn default_layout(&self) -> Layout {
        let field = record::Field {
            name: self.name.clone(),
            kind: self.kind,
            is_nullable: true,
        };
        Layout::new(0, vec![field])
    }

    fn default_value(&self) -> Result<Value, Error> {
        match &self.default {
            Some(default) => self.default_layout().decode_field(default, 0),
            None => Ok(Value::Null),
        }
    }

    pub fn set_default(&mut self, value: Value) -> Result<(), Error> {
        self.default = Some(self.default_layout().encode(&[value])?);
        Ok(())
    }

    fn is_in(&self, version: u16) -> bool {
        self.added <= version && (self.dropped == 0 || version < self.dropped)
    }
}

impl Definition {
    /// Where the field with this name is.
    pub fn field(&self, name: &str) -> Option<usize> {
        let is_it = |field: &Field| field.dropped == 0 && field.name == name;
        self.fields.iter().position(is_it)
    }

    /// Before adding or dropping fields: the records that there are stay with the version before.
    pub fn next_version(&mut self) -> Result<(), Error> {
        let next = self.version.checked_add(1);
        let error = || Error::Definition("the table has changed too many times".into());
        self.version = next.ok_or_else(error)?;
        Ok(())
    }

    /// The fields of a key, in a way that can be compared with those of another definition.
    pub fn describe(&self, parts: &[Part]) -> Vec<(&str, bool, bool)> {
        let describe = |part: &Part| {
            let field = self.fields.get(part.field);
            let name = field.map_or("", |field| &field.name);
            (name, part.is_descending, part.is_text)
        };
        parts.iter().map(describe).collect()
    }

    /// Tells what is wrong, if there is something.
    pub fn validate(&self) -> Result<(), String> {
        check_name(&self.name)?;
        if self.version == 0 || self.serial < 0 {
            return Err("wrong version or serial".into());
        }
        let mut names = BTreeSet::new();
        let mut serials = 0;
        for field in &self.fields {
            let name = &field.name;
            check_name(name)?;
            let dropped = field.dropped;
            if field.added == 0
                || field.added.max(dropped) > self.version
                || dropped != 0 && dropped <= field.added
            {
                return Err(format!("wrong versions in the field \"{name}\""));
            }
            if (field.is_time || field.is_serial) && field.kind != Kind::Int
                || field.is_time && field.is_serial
            {
                return Err(format!("the field \"{name}\" cannot be of this type"));
            }
            serials += usize::from(field.is_serial);
            if field.is_serial && (field.is_nullable || field.default.is_some() || field.added != 1)
                || serials > 1
            {
                return Err(format!("the field \"{name}\" cannot be serial"));
            }
            let default = field.default_value().map_err(|error| error.to_string())?;
            if default == Value::Null && !field.is_nullable && field.added > 1 {
                return Err(format!("the field \"{name}\" has no default value"));
            }
            if dropped == 0 && !names.insert(name) {
                return Err(format!("there are two fields \"{name}\""));
            }
        }

        self.validate_parts(&self.key)?;
        for part in &self.key {
            let field = &self.fields[part.field];
            if field.is_nullable || part.is_text {
                let name = &field.name;
                return Err(format!("the key cannot have \"{name}\" in this way"));
            }
        }
        let mut names = BTreeSet::new();
        for index in &self.indexes {
            check_name(&index.name)?;
            if !names.insert(&index.name) {
                return Err(format!("there are two indexes \"{}\"", index.name));
            }
            self.validate_parts(&index.parts)?;
        }

        for (at, field) in self.fields.iter().enumerate() {
            let Some(reference) = &field.reference else {
                continue;
            };
            if field.dropped == 0 {
                check_name(&reference.table)?;
                // Otherwise, all the records would have to be read to remove one of the other table.
                if !self.is_indexed(at) {
                    let name = &field.name;
                    return Err(format!(
                        "the field \"{name}\" refers to another table: it needs an index"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether the records with each value of a field are together in some index, or in the table.
    pub fn is_indexed(&self, field: usize) -> bool {
        self.keys().any(|parts| leads(parts, field))
    }

    fn keys(&self) -> impl Iterator<Item = &[Part]> {
        let indexes = self.indexes.iter().map(|index| &index.parts[..]);
        indexes.chain([&self.key[..]])
    }

    fn validate_parts(&self, parts: &[Part]) -> Result<(), String> {
        if parts.is_empty() {
            return Err("there is no field with the mark \"key\"".into());
        }
        let mut seen = BTreeSet::new();
        for part in parts {
            let field = self.fields.get(part.field);
            let field = field.filter(|field| field.dropped == 0);
            let field = field.ok_or("a key has a field that does not exist")?;
            if !seen.insert(part.field) || part.is_text && field.kind != Kind::Text {
                let name = &field.name;
                return Err(format!("a key cannot have \"{name}\" in this way"));
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> String {
        let text = |text: &str| Json::Text(text.into());
        let number = |number: u64| Json::Number(number as i64);
        // What is missing is false, 0 or empty.
        let object = |members: Vec<(&str, Json, bool)>| {
            let members = members.into_iter().filter(|(_, _, is_there)| *is_there);
            Json::Object(
                members
                    .map(|(name, value, _)| (name.into(), value))
                    .collect(),
            )
        };
        let yes = || Json::Bool(true);
        let parts = |parts: &[Part]| {
            let part = |part: &Part| {
                object(vec![
                    ("Field", number(part.field as u64), true),
                    ("Desc", yes(), part.is_descending),
                    ("Text", yes(), part.is_text),
                ])
            };
            Json::List(parts.iter().map(part).collect())
        };
        let field = |field: &Field| {
            let reference = field.reference.as_ref();
            let table = reference.map_or("", |reference| &reference.table);
            let default = field.default.as_deref().unwrap_or_default();
            object(vec![
                ("Name", text(&field.name), true),
                ("Kind", number(field.kind as u64), true),
                ("Nullable", yes(), field.is_nullable),
                ("Serial", yes(), field.is_serial),
                ("Ref", text(table), reference.is_some()),
                (
                    "Cascade",
                    yes(),
                    reference.is_some_and(|reference| reference.is_cascade),
                ),
                ("Time", yes(), field.is_time),
                ("Default", text(&encode(default)), field.default.is_some()),
                ("Added", number(field.added.into()), true),
                ("Dropped", number(field.dropped.into()), field.dropped != 0),
            ])
        };
        let index = |index: &Index| {
            object(vec![
                ("Name", text(&index.name), true),
                ("Unique", yes(), index.is_unique),
                ("Parts", parts(&index.parts), true),
                ("Root", number(index.root), true),
            ])
        };
        let json = object(vec![
            ("Name", text(&self.name), true),
            ("Version", number(self.version.into()), true),
            (
                "Fields",
                Json::List(self.fields.iter().map(field).collect()),
                true,
            ),
            ("Key", parts(&self.key), true),
            ("Root", number(self.root), true),
            (
                "Indexes",
                Json::List(self.indexes.iter().map(index).collect()),
                true,
            ),
            ("Serial", Json::Number(self.serial), self.serial != 0),
        ]);
        let mut text = String::new();
        json.write(&mut text);
        text
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        let json = str::from_utf8(bytes).ok().and_then(Json::parse);
        let definition = json.and_then(|json| read_definition(&json));
        let is_right = |definition: &Self| definition.validate().is_ok();
        let wrong = Error::Corrupt("wrong definition of a table");
        definition.filter(is_right).ok_or(wrong)
    }
}

fn read_definition(json: &Json) -> Option<Definition> {
    Some(Definition {
        name: text(json.get("Name"))?,
        version: number(json.get("Version"))?.try_into().ok()?,
        fields: list(json.get("Fields"), read_field)?,
        key: list(json.get("Key"), read_part)?,
        root: number(json.get("Root"))?,
        indexes: list(json.get("Indexes"), |index| {
            Some(Index {
                name: text(index.get("Name"))?,
                is_unique: flag(index.get("Unique"))?,
                parts: list(index.get("Parts"), read_part)?,
                root: number(index.get("Root"))?,
            })
        })?,
        serial: number(json.get("Serial"))? as i64,
    })
}

fn read_field(json: &Json) -> Option<Field> {
    let table = text(json.get("Ref"))?;
    let is_cascade = flag(json.get("Cascade"))?;
    let default = match json.get("Default") {
        Json::Null => None,
        default => Some(decode(&text(default)?)?),
    };
    Some(Field {
        name: text(json.get("Name"))?,
        kind: Kind::from_number(number(json.get("Kind"))?)?,
        is_nullable: flag(json.get("Nullable"))?,
        is_serial: flag(json.get("Serial"))?,
        reference: (!table.is_empty()).then_some(Reference { table, is_cascade }),
        is_time: flag(json.get("Time"))?,
        default,
        added: number(json.get("Added"))?.try_into().ok()?,
        dropped: number(json.get("Dropped"))?.try_into().ok()?,
    })
}

fn read_part(json: &Json) -> Option<Part> {
    Some(Part {
        field: number(json.get("Field"))? as usize,
        is_descending: flag(json.get("Desc"))?,
        is_text: flag(json.get("Text"))?,
    })
}

fn text(json: &Json) -> Option<String> {
    match json {
        Json::Null => Some(String::new()),
        Json::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// None of them is negative.
fn number(json: &Json) -> Option<u64> {
    match json {
        Json::Null => Some(0),
        Json::Number(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

fn flag(json: &Json) -> Option<bool> {
    match json {
        Json::Null => Some(false),
        Json::Bool(flag) => Some(*flag),
        _ => None,
    }
}

fn list<R>(json: &Json, read: impl Fn(&Json) -> Option<R>) -> Option<Vec<R>> {
    match json {
        Json::Null => Some(Vec::new()),
        Json::List(values) => values.iter().map(read).collect(),
        _ => None,
    }
}

fn check_name(name: &str) -> Result<(), String> {
    let is_right = (1..=MAX_NAME).contains(&name.len()) && !name.contains('\0');
    is_right
        .then_some(())
        .ok_or_else(|| format!("wrong name: \"{name}\""))
}

/// Whether a key starts with a field as it is, so that the records with one of its values are together.
fn leads(parts: &[Part], field: usize) -> bool {
    let first = parts.first();
    first.is_some_and(|part| part.field == field && !part.is_text)
}

/// A definition, with everything that can be worked out from it. The records are rows: a value for each field that
/// is still there, in order.
pub struct Schema {
    pub definition: Definition,
    /// Where the field of each place of a row is in the definition.
    pub live: Vec<usize>,
    pub primary: Key,
    pub indexes: Vec<Key>,
    /// Place of the serial field.
    pub serial: Option<usize>,
    /// How the records of each version are read. The current one is also how they are written.
    decoders: RefCell<BTreeMap<u16, Rc<Decoder>>>,
}

/// Key made of some fields of a row.
pub struct Key {
    pub fields: Vec<key::Field>,
    pub places: Vec<usize>,
}

struct Decoder {
    layout: Layout,
    /// For each place of a row, where it is in the record, or what it is if it is not there.
    sources: Vec<Result<usize, Value>>,
}

impl Key {
    pub fn encode(&self, row: &[Value]) -> Result<Vec<u8>, Error> {
        let values: Vec<_> = self.places.iter().map(|&at| row[at].clone()).collect();
        key::encode(&self.fields, &values)
    }

    pub fn has_null(&self, row: &[Value]) -> bool {
        self.places.iter().any(|&at| row[at] == Value::Null)
    }
}

impl Schema {
    /// The definition must be right.
    pub fn new(definition: Definition) -> Self {
        let fields = &definition.fields;
        let is_live = |&at: &usize| fields[at].dropped == 0;
        let live: Vec<_> = (0..fields.len()).filter(is_live).collect();
        let key = |parts: &[Part]| {
            let place = |part: &Part| live.iter().position(|&at| at == part.field);
            Key {
                places: parts.iter().filter_map(place).collect(),
                fields: parts
                    .iter()
                    .map(|part| key::Field {
                        name: fields[part.field].name.clone(),
                        kind: fields[part.field].kind,
                        is_descending: part.is_descending,
                        is_nullable: fields[part.field].is_nullable,
                        is_text: part.is_text,
                    })
                    .collect(),
            }
        };
        Self {
            primary: key(&definition.key),
            indexes: definition
                .indexes
                .iter()
                .map(|index| key(&index.parts))
                .collect(),
            serial: live.iter().position(|&at| fields[at].is_serial),
            live,
            definition,
            decoders: RefCell::default(),
        }
    }

    /// The field of each place of a row.
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.live.iter().map(|&at| &self.definition.fields[at])
    }

    /// The tables that the fields refer to, and the place of each field.
    pub fn references(&self) -> impl Iterator<Item = (usize, &Reference)> {
        let fields = self.fields().enumerate();
        fields.filter_map(|(place, field)| Some((place, field.reference.as_ref()?)))
    }

    /// Key that starts with a field that refers to another table: `None` if it is the primary one.
    pub fn leading(&self, place: usize) -> Option<usize> {
        let field = self.live[place];
        if leads(&self.definition.key, field) {
            return None;
        }
        let mut indexes = self.definition.indexes.iter();
        indexes.position(|index| leads(&index.parts, field))
    }

    pub fn encode(&self, row: &[Value]) -> Result<Vec<u8>, Error> {
        let decoder = self.decoder(self.definition.version)?;
        decoder.layout.encode(row)
    }

    pub fn decode(&self, record: &[u8]) -> Result<Vec<Value>, Error> {
        let decoder = self.decoder(record::version(record)?)?;
        let read = |source: &Result<usize, Value>| match source {
            Ok(place) => decoder.layout.decode_field(record, *place),
            Err(default) => Ok(default.clone()),
        };
        decoder.sources.iter().map(read).collect()
    }

    fn decoder(&self, version: u16) -> Result<Rc<Decoder>, Error> {
        if let Some(decoder) = self.decoders.borrow().get(&version) {
            return Ok(decoder.clone());
        }
        if !(1..=self.definition.version).contains(&version) {
            return Err(Error::Corrupt(
                "a record is of a version that does not exist",
            ));
        }
        let fields = self.definition.fields.iter().enumerate();
        let there: Vec<_> = fields.filter(|(_, field)| field.is_in(version)).collect();
        let source = |at: &usize| match there.iter().position(|(other, _)| other == at) {
            Some(place) => Ok(Ok(place)),
            None => self.definition.fields[*at].default_value().map(Err),
        };
        let sources = self.live.iter().map(source).collect::<Result<_, Error>>()?;
        let field = |(_, field): &(usize, &Field)| record::Field {
            name: field.name.clone(),
            kind: field.kind,
            is_nullable: field.is_nullable,
        };
        let layout = Layout::new(version, there.iter().map(field).collect());
        let decoder = Rc::new(Decoder { layout, sources });
        self.decoders.borrow_mut().insert(version, decoder.clone());
        Ok(decoder)
    }
}
