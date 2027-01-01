//! The records of the tables and their indexes.
//!
//! The root of the file is the catalog: a tree with the definition of each table, by name. Each table has a tree
//! with its records, by their primary key, and another one for each index. The entries of an index have its
//! fields and then the primary key, without any value: so none of them repeats.

use super::{
    Error, Kind, Value,
    database::{Changes, View},
    fields::{Column, Record},
    key,
    pages::PageId,
    schema::{Definition, Key, Reference, Schema},
    tree::{self, Cursor},
};
use alloc::{
    collections::BTreeSet,
    format,
    rc::Rc,
    string::{String, ToString},
    vec::Vec,
};

/// A table in a transaction. What the definition says of the roots and of the serial field is from before it.
#[derive(Clone)]
pub struct Table {
    pub schema: Rc<Schema>,
    pub root: PageId,
    pub indexes: Vec<PageId>,
    pub serial: i64,
    /// The definition is new.
    pub is_altered: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Insert,
    Update,
    /// One of them: whichever it has to be.
    Save,
}

impl Table {
    pub fn new(definition: Definition) -> Self {
        Self {
            root: definition.root,
            indexes: definition.indexes.iter().map(|index| index.root).collect(),
            serial: definition.serial,
            is_altered: false,
            schema: Rc::new(Schema::new(definition)),
        }
    }

    pub fn name(&self) -> &str {
        &self.schema.definition.name
    }

    /// The definition as it has to be saved, if it has changed.
    pub fn changes(&self) -> Option<Definition> {
        let old = &self.schema.definition;
        let mut new = old.clone();
        (new.root, new.serial) = (self.root, self.serial);
        for (index, root) in new.indexes.iter_mut().zip(&self.indexes) {
            index.root = *root;
        }
        (self.is_altered || new != *old).then_some(new)
    }

    /// For each column of a struct, the place of its field.
    pub fn places(&self, columns: &[Column]) -> Result<Vec<usize>, Error> {
        let place = |column: &Column| {
            let name = column.name();
            let is_it = |place: &usize| {
                let field = self.schema.live[*place];
                self.schema.definition.fields[field].name == name
            };
            let place = (0..self.schema.live.len()).find(is_it);
            place.ok_or_else(|| {
                let table = self.name();
                Error::Definition(format!("\"{table}\" has no field \"{name}\""))
            })
        };
        columns.iter().map(place).collect()
    }

    /// Record of the table as one of the program.
    pub fn read<T: Record>(&self, places: &[usize], mut row: Vec<Value>) -> Result<T, Error> {
        let take = |&place: &usize| core::mem::replace(&mut row[place], Value::Null);
        T::from_values(places.iter().map(take).collect())
    }

    /// The opposite. The fields that the program does not know have nothing, or 0.
    pub fn row(&self, places: &[usize], values: Vec<Value>) -> Vec<Value> {
        let empty = self.schema.fields().map(|field| match field.is_nullable {
            true => Value::Null,
            false => zero(field.kind),
        });
        let mut row: Vec<_> = empty.collect();
        for (&place, value) in places.iter().zip(values) {
            row[place] = value;
        }
        row
    }

    /// Entry of an index, and how much of it are its own fields.
    pub fn entry(
        &self,
        index: &Key,
        row: &[Value],
        primary: &[u8],
    ) -> Result<(Vec<u8>, usize), Error> {
        let mut entry = index.encode(row)?;
        let size = entry.len();
        entry.extend(primary);
        Ok((entry, size))
    }

    pub fn duplicate(&self, key: &Key) -> Error {
        let names: Vec<_> = key.fields.iter().map(|field| field.name.as_str()).collect();
        Error::Duplicate(format!("{}.{}", self.name(), names.join("+")))
    }

    /// Name of a field, with that of the table.
    pub fn field_name(&self, place: usize) -> String {
        let field = self.schema.fields().nth(place);
        let field = field.map_or("", |field| &field.name);
        format!("{}.{field}", self.name())
    }
}

/// What a field has when nothing else is known.
pub fn zero(kind: Kind) -> Value {
    match kind {
        Kind::Int => Value::Int(0),
        Kind::Unsigned => Value::Unsigned(0),
        Kind::Float => Value::Float(0.0),
        Kind::Text => Value::Text(String::new()),
        Kind::Bytes => Value::Bytes(Vec::new()),
        Kind::Bool => Value::Bool(false),
    }
}

/// Values to look for, with the type of the fields: any number will do if it is one of theirs.
pub fn search_values(fields: &[key::Field], values: &[Value]) -> Vec<Value> {
    let convert = |(at, value): (usize, &Value)| {
        let kind = fields.get(at).map(|field| field.kind);
        match (kind, value) {
            (Some(Kind::Unsigned), Value::Int(number)) => {
                u64::try_from(*number).map_or(value.clone(), Value::Unsigned)
            }
            (Some(Kind::Int), Value::Unsigned(number)) => {
                i64::try_from(*number).map_or(value.clone(), Value::Int)
            }
            (Some(Kind::Float), Value::Int(number)) => Value::Float(*number as f64),
            (Some(Kind::Float), Value::Unsigned(number)) => Value::Float(*number as f64),
            _ => value.clone(),
        }
    };
    values.iter().enumerate().map(convert).collect()
}

impl View<'_> {
    pub(super) fn find_table(&self, name: &str) -> Result<Option<Table>, Error> {
        if let Some(table) = self.tables.borrow().get(name) {
            return Ok(Some(table.clone()));
        }
        let Some(definition) = tree::get(self.source, self.catalog, name.as_bytes())? else {
            return Ok(None);
        };
        let definition = Definition::from_json(&definition)?;
        if definition.name != name {
            return Err(Error::Corrupt("a table has the name of another one"));
        }
        let table = Table::new(definition);
        self.tables.borrow_mut().insert(name.into(), table.clone());
        Ok(Some(table))
    }

    pub(super) fn table(&self, name: &str) -> Result<Table, Error> {
        let table = self.find_table(name)?;
        table.ok_or_else(|| Error::NoTable(name.into()))
    }

    /// Those that have just been made are only in `tables`, and not in the catalog.
    pub(super) fn all_tables(&self) -> Result<Vec<Table>, Error> {
        let mut names = BTreeSet::new();
        for name in self.tables.borrow().keys() {
            names.insert(name.clone());
        }
        let mut cursor = Cursor::new(self.source, self.catalog);
        let mut is_there = cursor.first()?;
        while is_there {
            let name = cursor.key().unwrap_or_default().to_vec();
            let name = String::from_utf8(name);
            names.insert(name.map_err(|_| Error::Corrupt("wrong name of a table"))?);
            is_there = cursor.next()?;
        }
        names.iter().map(|name| self.table(name)).collect()
    }

    /// Record with this primary key.
    pub(super) fn row(&self, table: &Table, primary: &[u8]) -> Result<Option<Vec<Value>>, Error> {
        let record = tree::get(self.source, table.root, primary)?;
        record
            .map(|record| table.schema.decode(&record))
            .transpose()
    }

    /// One that an index, or another record, says that is there.
    pub(super) fn sure_row(&self, table: &Table, primary: &[u8]) -> Result<Vec<Value>, Error> {
        let missing = Error::Corrupt("an index has a record that does not exist");
        self.row(table, primary)?.ok_or(missing)
    }

    /// Whether another record has the same fields in an index.
    pub(super) fn is_taken(&self, root: PageId, entry: &[u8], size: usize) -> Result<bool, Error> {
        let own = &entry[..size];
        let mut cursor = Cursor::new(self.source, root);
        let mut is_there = cursor.seek(own)?;
        while is_there && let Some(other) = cursor.key().filter(|other| other.starts_with(own)) {
            if other != entry {
                return Ok(true);
            }
            is_there = cursor.next()?;
        }
        Ok(false)
    }

    /// Checks that the record that a field refers to exists. A record can refer to itself.
    pub(super) fn check_reference(
        &self,
        table: &Table,
        (place, reference): (usize, &Reference),
        row: &[Value],
        primary: &[u8],
    ) -> Result<(), Error> {
        let value = &row[place];
        if *value == Value::Null {
            return Ok(());
        }
        let target = self.table(&reference.table)?;
        let key = key::encode(&target.schema.primary.fields, core::slice::from_ref(value))?;
        let is_itself = reference.table == table.name() && key == primary;
        match is_itself || tree::contains(self.source, target.root, &key)? {
            true => Ok(()),
            false => Err(Error::NoReference(table.field_name(place))),
        }
    }

    /// Primary keys of the records that have a value in a field that refers to another table.
    fn referring(&self, table: &Table, place: usize, value: &Value) -> Result<Vec<Vec<u8>>, Error> {
        let schema = &table.schema;
        let index = schema.leading(place);
        let (root, fields) = match index {
            Some(index) => (table.indexes[index], &schema.indexes[index].fields),
            None => (table.root, &schema.primary.fields),
        };
        let start = key::encode(fields, core::slice::from_ref(value))?;
        let mut found = Vec::new();
        let mut cursor = Cursor::new(self.source, root);
        let mut is_there = cursor.seek(&start)?;
        while is_there && let Some(key) = cursor.key().filter(|key| key.starts_with(&start)) {
            let primary = match index {
                Some(_) => key::decode(fields, key)?.1,
                None => key,
            };
            found.push(primary.into());
            is_there = cursor.next()?;
        }
        Ok(found)
    }

    /// Everything that has to be removed with some records, which exist: also those that refer to them in cascade, and
    /// those that refer to these. Each one has the name of its table. It fails if others refer to any of them.
    pub(super) fn with_cascade(
        &self,
        name: &str,
        keys: Vec<Vec<u8>>,
    ) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let mut referring = Vec::new();
        for table in self.all_tables()? {
            for (place, reference) in table.schema.references() {
                referring.push((table.clone(), place, reference.clone()));
            }
        }
        let mut seen = BTreeSet::new();
        let mut list: Vec<(String, Vec<u8>)> = Vec::new();
        for key in keys {
            if seen.insert((name.to_string(), key.clone())) {
                list.push((name.into(), key));
            }
        }
        // These cannot stay, but something else may remove them.
        let mut blockers = Vec::new();
        let mut at = 0;
        while let Some((name, key)) = list.get(at).cloned() {
            at += 1;
            let mut referring = referring
                .iter()
                .filter(|(_, _, reference)| reference.table == name)
                .peekable();
            if referring.peek().is_none() {
                continue;
            }
            let target = self.table(&name)?;
            let row = self.sure_row(&target, &key)?;
            let value = &row[target.schema.primary.places[0]];
            for (table, place, reference) in referring {
                for key in self.referring(table, *place, value)? {
                    let item = (table.name().to_string(), key);
                    if !reference.is_cascade {
                        blockers.push((item, table.field_name(*place)));
                    } else if seen.insert(item.clone()) {
                        list.push(item);
                    }
                }
            }
        }
        match blockers.into_iter().find(|(item, _)| !seen.contains(item)) {
            Some((_, field)) => Err(Error::InUse(field)),
            None => Ok(list),
        }
    }
}

impl Changes<'_> {
    /// Does something that leaves the tables wrong if it fails halfway: then, this cannot be saved.
    pub(super) fn all_or_nothing<R>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let result = f(self);
        if result.is_err() {
            self.writing.spoil();
        }
        result
    }

    /// Saves a record. What can be wrong with it is found before anything is changed. Returns what has been put in the
    /// serial field if it was 0, with its column.
    pub(super) fn store(
        &mut self,
        name: &str,
        columns: &[Column],
        values: Vec<Value>,
        mode: Mode,
    ) -> Result<Option<(usize, Value)>, Error> {
        let table = self.view().table(name)?;
        let places = table.places(columns)?;
        let row = table.row(&places, values);
        let (row, blank) = self.store_row(table, row, &|place| places.contains(&place), mode)?;
        let column = |place| places.iter().position(|&other| other == place);
        Ok(blank.and_then(|place| Some((column(place)?, row[place].clone()))))
    }

    /// The same, with a whole row. If there is already a record, what `is_known` does not say stays as it was. Returns
    /// the row as it is saved, and the place of the serial field if it was 0.
    pub(super) fn store_row(
        &mut self,
        mut table: Table,
        mut row: Vec<Value>,
        is_known: &dyn Fn(usize) -> bool,
        mode: Mode,
    ) -> Result<(Vec<Value>, Option<usize>), Error> {
        let view = self.view();
        let schema = table.schema.clone();
        let blank = schema.serial.filter(|&place| row[place] == Value::Int(0));

        let old = match mode {
            Mode::Insert => None,
            _ => view.row(&table, &schema.primary.encode(&row)?)?,
        };
        match &old {
            Some(old) => {
                let unknown = (0..row.len()).filter(|&place| !is_known(place));
                for place in unknown.chain(blank) {
                    row[place] = old[place].clone();
                }
            }
            None if mode == Mode::Update => return Err(Error::NotFound),
            None => {
                if let Some(place) = blank {
                    let next = table.serial.checked_add(1);
                    row[place] = Value::Int(next.ok_or(Error::SerialFull)?);
                }
            }
        }

        let max_key = tree::max_key(view.source.page_size());
        let primary = schema.primary.encode(&row)?;
        let record = schema.encode(&row)?;
        if record.len() > tree::MAX_VALUE {
            return Err(Error::ValueTooLarge);
        }
        if primary.len() > max_key {
            return Err(Error::KeyTooLarge);
        }
        if old.is_none() && tree::contains(view.source, table.root, &primary)? {
            return Err(table.duplicate(&schema.primary));
        }
        let mut entries = Vec::new();
        for (at, index) in schema.indexes.iter().enumerate() {
            let (new, size) = table.entry(index, &row, &primary)?;
            let old = old.as_ref().map(|old| table.entry(index, old, &primary));
            let old = old.transpose()?.map(|(old, _)| old);
            if old.as_ref() == Some(&new) {
                continue;
            }
            if new.len() > max_key {
                return Err(Error::KeyTooLarge);
            }
            let is_unique = schema.definition.indexes[at].is_unique && !index.has_null(&row);
            if is_unique && view.is_taken(table.indexes[at], &new, size)? {
                return Err(table.duplicate(index));
            }
            entries.push((at, old, new));
        }
        for reference in schema.references() {
            view.check_reference(&table, reference, &row, &primary)?;
        }

        if let Some(Value::Int(serial)) = schema.serial.map(|place| &row[place]) {
            table.serial = table.serial.max(*serial);
        }
        self.all_or_nothing(|changes| {
            tree::put(&mut changes.writing, &mut table.root, &primary, &record)?;
            for (at, old, new) in entries {
                let root = &mut table.indexes[at];
                if let Some(old) = old {
                    remove_entry(changes, root, &old)?;
                }
                tree::put(&mut changes.writing, root, &new, &[])?;
            }
            changes.set_table(table);
            Ok(())
        })?;
        Ok((row, blank))
    }

    /// Removes records that exist, and those that refer to them in cascade. It fails if others do.
    pub(super) fn remove_all(&mut self, name: &str, keys: Vec<Vec<u8>>) -> Result<(), Error> {
        let list = self.view().with_cascade(name, keys)?;
        self.all_or_nothing(|changes| {
            for (name, primary) in list {
                let view = changes.view();
                let mut table = view.table(&name)?;
                let row = view.sure_row(&table, &primary)?;
                let schema = table.schema.clone();
                for (index, root) in schema.indexes.iter().zip(&mut table.indexes) {
                    let mut entry = index.encode(&row)?;
                    entry.extend(&primary);
                    remove_entry(changes, root, &entry)?;
                }
                tree::remove(&mut changes.writing, &mut table.root, &primary)?;
                changes.set_table(table);
            }
            Ok(())
        })
    }

    pub(super) fn set_table(&mut self, table: Table) {
        let name = table.name().into();
        self.tables.get_mut().insert(name, table);
    }
}

fn remove_entry(changes: &mut Changes, root: &mut PageId, entry: &[u8]) -> Result<(), Error> {
    match tree::remove(&mut changes.writing, root, entry)? {
        true => Ok(()),
        false => Err(Error::Corrupt("a record is missing from an index")),
    }
}
