//! Tables whose structs are not known: the administration page of the board shows and changes those of any file. This
//! part is for the kernel, which also has the engine.
//!
//! Records are told apart by their primary key, as it is in the file. Their position is their entry in the index that
//! is used, or the same key without one.

use super::{
    Error, Value,
    database::{Changes, View},
    fold::fold,
    key,
    query::walk_between,
    schema::{Reference, Schema},
    table::{Mode, Table},
    tree,
};
use alloc::{rc::Rc, string::String, vec::Vec};
use core::cmp::Ordering::{self, Equal, Greater, Less};

/// What the value of a field has to be like. Apart from the first two, null is not like any of them, but it is different.
pub enum Test {
    Null,
    NotNull,
    Different(Value),
    /// How it can be compared with a value: with one of these results.
    Compared(Value, &'static [Ordering]),
    /// Part of a text, or how it starts. They must come from `simplified`.
    Contains(String),
    StartsWith(String),
}

impl Test {
    pub const EQUAL: &'static [Ordering] = &[Equal];
    pub const LESS: &'static [Ordering] = &[Less];
    pub const UP_TO: &'static [Ordering] = &[Less, Equal];
    pub const MORE: &'static [Ordering] = &[Greater];
    pub const FROM: &'static [Ordering] = &[Greater, Equal];

    fn holds(&self, value: &Value) -> bool {
        match (self, value) {
            (Self::Null, _) => *value == Value::Null,
            (Self::NotNull, _) => *value != Value::Null,
            (Self::Different(other), _) => compare(value, other) != Some(Equal),
            (Self::Compared(other, results), _) => {
                compare(value, other).is_some_and(|result| results.contains(&result))
            }
            (Self::Contains(part), Value::Text(text)) => fold(text).contains(part),
            (Self::StartsWith(start), Value::Text(text)) => fold(text).starts_with(start),
            _ => false,
        }
    }

    /// The only value that it admits, if there is one.
    fn only(&self) -> Option<&Value> {
        match self {
            Self::Compared(value, [Equal]) => Some(value),
            _ => None,
        }
    }
}

/// A text without capital letters nor accents, as `Test` compares them.
pub fn simplified(text: &str) -> String {
    fold(text)
}

/// `None` if they are not of the same type, or one of them is not a number.
fn compare(value: &Value, other: &Value) -> Option<Ordering> {
    match (value, other) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Unsigned(a), Value::Unsigned(b)) => Some(a.cmp(b)),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
        (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
        (Value::Bytes(a), Value::Bytes(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

pub enum Order {
    Key,
    Index(String),
    /// That of the index, or the key, that leaves the fewest records to be read.
    Any,
}

pub struct Search {
    pub order: Order,
    pub is_reversed: bool,
    /// All of them have to hold. Each one has the place of its field.
    pub tests: Vec<(usize, Test)>,
}

/// A record that a search finds. It has not been read yet.
pub struct Found<'a> {
    view: &'a View<'a>,
    table: &'a Table,
    tests: &'a [(usize, Test)],
    pub key: &'a [u8],
    pub position: &'a [u8],
}

impl Found<'_> {
    /// Its values, unless it is not like the search wants it.
    pub fn read(&self) -> Result<Option<Vec<Value>>, Error> {
        let row = self.view.sure_row(self.table, self.key)?;
        let mut tests = self.tests.iter();
        Ok(tests
            .all(|(place, test)| test.holds(&row[*place]))
            .then_some(row))
    }

    /// Only whether it is like the search wants it.
    pub fn is_right(&self) -> Result<bool, Error> {
        Ok(self.tests.is_empty() || self.read()?.is_some())
    }
}

impl View<'_> {
    /// Those of all the tables, by name.
    pub fn schemas(&self) -> Result<Vec<Rc<Schema>>, Error> {
        let tables = self.all_tables()?;
        Ok(tables.into_iter().map(|table| table.schema).collect())
    }

    pub fn schema(&self, table: &str) -> Result<Rc<Schema>, Error> {
        Ok(self.table(table)?.schema)
    }

    /// The index that a search uses: where it is among those of the table, or `None` for the key.
    pub fn order_of(&self, table: &str, search: &Search) -> Result<Option<usize>, Error> {
        let schema = self.schema(table)?;
        match &search.order {
            Order::Key => Ok(None),
            Order::Index(name) => {
                let mut indexes = schema.definition.indexes.iter();
                let index = indexes.position(|index| index.name == *name);
                index.map(Some).ok_or_else(|| Error::NoIndex(name.clone()))
            }
            Order::Any => {
                let mut best = (None, known(&schema.primary.places, search).len());
                for (at, index) in schema.indexes.iter().enumerate() {
                    let count = known(&index.places, search).len();
                    if count > best.1 {
                        best = (Some(at), count);
                    }
                }
                Ok(best.0)
            }
        }
    }

    /// Calls `f` with each record that may be like a search wants it, until it returns `false`. With a position,
    /// only with those that go after it.
    pub fn search(
        &self,
        table: &str,
        search: &Search,
        after: Option<&[u8]>,
        f: &mut dyn FnMut(Found) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        let index = self.order_of(table, search)?;
        let table = &self.table(table)?;
        let schema = &table.schema;
        let (key, root) = match index {
            Some(at) => (&schema.indexes[at], table.indexes[at]),
            None => (&schema.primary, table.root),
        };
        let start = key::encode(&key.fields, &known(&key.places, search))?;
        let (mut low, mut high) = (start.clone(), key::after(&start));
        match after {
            Some(after) if search.is_reversed => {
                high = Some(high.map_or(after.into(), |high| high.min(after.into())));
            }
            Some(after) => low = low.max([after, &[0]].concat()),
            None => {}
        }
        let own = index.map(|_| &key.fields[..]);
        let range = (&low[..], high.as_deref());
        let is_reversed = search.is_reversed;
        walk_between(self, root, own, range, is_reversed, &mut |position, key| {
            f(Found {
                view: self,
                table,
                tests: &search.tests,
                key,
                position,
            })
        })
    }

    /// A record, as it is in the file and as its values.
    #[allow(clippy::type_complexity)]
    pub fn record(&self, table: &str, key: &[u8]) -> Result<Option<(Vec<u8>, Vec<Value>)>, Error> {
        let table = self.table(table)?;
        let Some(record) = tree::get(self.source, table.root, key)? else {
            return Ok(None);
        };
        let row = table.schema.decode(&record)?;
        Ok(Some((record, row)))
    }

    /// How many records are removed with one, which must exist, with it.
    pub fn count_cascade(&self, table: &str, key: &[u8]) -> Result<usize, Error> {
        Ok(self.with_cascade(table, [key.into()].into())?.len())
    }

    /// The fields of all the tables that refer to this one. Each one has its table, and its place there.
    pub fn references_to(&self, table: &str) -> Result<Vec<(Rc<Schema>, usize, Reference)>, Error> {
        let mut found = Vec::new();
        for schema in self.schemas()? {
            for (place, reference) in schema.references() {
                if reference.table == table {
                    found.push((schema.clone(), place, reference.clone()));
                }
            }
        }
        Ok(found)
    }
}

/// The values of the first fields of a key, as far as the search only admits one of each.
fn known(places: &[usize], search: &Search) -> Vec<Value> {
    let only = |place: &usize| {
        let mut tests = search.tests.iter().filter(|(other, _)| other == place);
        tests.find_map(|(_, test)| test.only().cloned())
    };
    places.iter().map_while(only).collect()
}

impl Changes<'_> {
    /// Saves a record with all its values: a new one or, with a key, instead of the one that has it, which cannot
    /// change. If the serial field is 0, it gets its number. Returns the key.
    pub fn save_row(
        &mut self,
        table: &str,
        key: Option<&[u8]>,
        row: Vec<Value>,
    ) -> Result<Vec<u8>, Error> {
        let table = self.view().table(table)?;
        let schema = table.schema.clone();
        let mode = match key {
            Some(key) if schema.primary.encode(&row)? != key => {
                return Err(Error::WrongType(schema.primary.fields[0].name.clone()));
            }
            Some(_) => Mode::Update,
            None => Mode::Insert,
        };
        let (row, _) = self.store_row(table, row, &|_| true, mode)?;
        schema.primary.encode(&row)
    }

    /// Removes a record, and those that refer to it in cascade.
    pub fn remove_row(&mut self, table: &str, key: &[u8]) -> Result<(), Error> {
        let view = self.view();
        let root = view.table(table)?.root;
        match tree::contains(view.source, root, key)? {
            true => self.remove_all(table, [key.into()].into()),
            false => Err(Error::NotFound),
        }
    }
}
