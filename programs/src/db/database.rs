//! The database that the programs see.

use super::{
    Error,
    fields::{Record, Values},
    key,
    pages::{PageId, Pages, Reading, Source, Writing},
    query::Query,
    table::{Mode, Table, search_values},
    tree::{self, Cursor},
};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};
use core::cell::RefCell;

/// How long other programs are waited for.
const TIMEOUT_MS: u32 = 10_000;

/// A database in a file. Several programs can have it open, if it is in `/shared`: while one of them changes something,
/// the others wait.
pub struct Database {
    pages: Pages,
}

impl Database {
    /// Opens the database of a file, or creates it. Only with a name, it is in the folder of the program.
    pub fn open(path: &str) -> Result<Self, Error> {
        let pages = Pages::open(path, TIMEOUT_MS)?;
        Ok(Self { pages })
    }

    /// Makes the table of a struct, or adapts the one that there is: fields and indexes are added, and the indexes that
    /// are no longer there are removed. Fields that are not in the struct stay. It fails if the key or the type of a
    /// field have changed. It has to be called each time that the database is opened, before using the table.
    pub fn prepare<T: Record>(&mut self) -> Result<(), Error> {
        self.change(|changes| changes.prepare::<T>())
    }

    /// Reads several things that no one can change meanwhile.
    pub fn read<R>(&mut self, f: impl FnOnce(&View) -> Result<R, Error>) -> Result<R, Error> {
        let reading = self.pages.read()?;
        let tables = RefCell::default();
        f(&View {
            catalog: reading.root(),
            source: &reading,
            tables: &tables,
        })
    }

    /// Changes several things at once: all of them are saved at the end, or none if `f` returns an error or the power
    /// is cut. This is also much faster than saving them one by one.
    pub fn change<R>(
        &mut self,
        f: impl FnOnce(&mut Changes) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let writing = self.pages.write()?;
        let mut changes = Changes {
            catalog: writing.root(),
            writing,
            tables: RefCell::default(),
        };
        let result = f(&mut changes)?;
        changes.commit()?;
        Ok(result)
    }

    /// Adds a record. Its serial field, if it is 0, gets its number.
    pub fn insert<T: Record>(&mut self, record: &mut T) -> Result<(), Error> {
        self.change(|changes| changes.insert(record))
    }

    /// Changes the record with the same key, which must be there.
    pub fn update<T: Record>(&mut self, record: &T) -> Result<(), Error> {
        self.change(|changes| changes.update(record))
    }

    /// Adds a record, or changes the one with the same key.
    pub fn save<T: Record>(&mut self, record: &mut T) -> Result<(), Error> {
        self.change(|changes| changes.save(record))
    }

    /// The record with this key. If it has several fields, they go in parentheses.
    pub fn get<T: Record>(&mut self, key: impl Values) -> Result<Option<T>, Error> {
        self.read(|view| view.get(key))
    }

    /// Removes the record with this key. Returns `false` if it was not there.
    pub fn remove<T: Record>(&mut self, key: impl Values) -> Result<bool, Error> {
        self.change(|changes| changes.remove::<T>(key))
    }

    /// Starts a search: see `Query`.
    pub fn find<'a, T: Record>(&mut self) -> Query<'a, T, &mut Self> {
        Query::new(self)
    }

    /// Reads the whole file, and checks that everything is right.
    pub fn check(&mut self) -> Result<(), Error> {
        let mut reading = self.pages.read()?;
        let used = check_tables(&reading)?;
        match reading.lost_pages(&used)? {
            0 => Ok(()),
            _ => Err(Error::Corrupt("some pages are lost")),
        }
    }
}

/// What there is in a database at some moment.
pub struct View<'a> {
    pub(super) source: &'a dyn Source,
    pub(super) catalog: PageId,
    /// Those that have been used.
    pub(super) tables: &'a RefCell<BTreeMap<String, Table>>,
}

impl View<'_> {
    pub fn get<T: Record>(&self, key: impl Values) -> Result<Option<T>, Error> {
        let table = self.table(T::TABLE)?;
        let places = table.places(T::COLUMNS)?;
        let key = primary_key(&table, key)?;
        let row = self.row(&table, &key)?;
        row.map(|row| table.read(&places, row)).transpose()
    }

    pub fn find<'a, T: Record>(&self) -> Query<'a, T, &Self> {
        Query::new(self)
    }
}

/// Changes that are not saved yet. If one fails, the others can still be saved, unless the error is from the file.
pub struct Changes<'a> {
    pub(super) writing: Writing<'a>,
    pub(super) catalog: PageId,
    pub(super) tables: RefCell<BTreeMap<String, Table>>,
}

impl Changes<'_> {
    #[doc(hidden)]
    pub fn view(&self) -> View<'_> {
        View {
            source: &self.writing,
            catalog: self.catalog,
            tables: &self.tables,
        }
    }

    pub fn prepare<T: Record>(&mut self) -> Result<(), Error> {
        self.adapt(T::TABLE, T::COLUMNS)
    }

    pub fn insert<T: Record>(&mut self, record: &mut T) -> Result<(), Error> {
        self.put(record, Mode::Insert)
    }

    pub fn update<T: Record>(&mut self, record: &T) -> Result<(), Error> {
        let values = record.to_values();
        self.store(T::TABLE, T::COLUMNS, values, Mode::Update)?;
        Ok(())
    }

    pub fn save<T: Record>(&mut self, record: &mut T) -> Result<(), Error> {
        self.put(record, Mode::Save)
    }

    fn put<T: Record>(&mut self, record: &mut T, mode: Mode) -> Result<(), Error> {
        let mut values = record.to_values();
        let serial = self.store(T::TABLE, T::COLUMNS, values.clone(), mode)?;
        if let Some((column, value)) = serial {
            values[column] = value;
            *record = T::from_values(values)?;
        }
        Ok(())
    }

    pub fn get<T: Record>(&self, key: impl Values) -> Result<Option<T>, Error> {
        self.view().get(key)
    }

    pub fn remove<T: Record>(&mut self, key: impl Values) -> Result<bool, Error> {
        let view = self.view();
        let table = view.table(T::TABLE)?;
        let key = primary_key(&table, key)?;
        let is_there = tree::contains(view.source, table.root, &key)?;
        if is_there {
            self.remove_all(T::TABLE, [key].into())?;
        }
        Ok(is_there)
    }

    pub fn find<'a, T: Record>(&mut self) -> Query<'a, T, &mut Self> {
        Query::new(self)
    }

    fn commit(mut self) -> Result<(), Error> {
        for table in core::mem::take(self.tables.get_mut()).into_values() {
            if let Some(definition) = table.changes() {
                let json = definition.to_json();
                let name = definition.name.as_bytes();
                tree::put(&mut self.writing, &mut self.catalog, name, json.as_bytes())?;
            }
        }
        self.writing.set_root(self.catalog);
        self.writing.commit()
    }
}

fn primary_key(table: &Table, key: impl Values) -> Result<Vec<u8>, Error> {
    let (fields, values) = (&table.schema.primary.fields, key.values());
    if let Some(missing) = fields.get(values.len()) {
        return Err(Error::WrongType(missing.name.clone()));
    }
    key::encode(fields, &search_values(fields, &values))
}

/// Checks the trees, the records and the indexes of all the tables, and returns the pages that they use.
fn check_tables(reading: &Reading) -> Result<BTreeSet<PageId>, Error> {
    let tables = RefCell::default();
    let view = View {
        source: reading,
        catalog: reading.root(),
        tables: &tables,
    };
    let mut used = BTreeSet::new();
    tree::check(reading, view.catalog, &mut used)?;
    for table in view.all_tables()? {
        let schema = &table.schema;
        let count = tree::check(reading, table.root, &mut used)?.entries;
        for &root in &table.indexes {
            if tree::check(reading, root, &mut used)?.entries != count {
                return Err(Error::Corrupt(
                    "an index does not have as many records as its table",
                ));
            }
        }
        let mut cursor = Cursor::new(reading, table.root);
        let mut is_there = cursor.first()?;
        while is_there && let Some(primary) = cursor.key() {
            let row = schema.decode(&cursor.value()?.unwrap_or_default())?;
            if schema.primary.encode(&row)? != primary {
                return Err(Error::Corrupt("a record is not where its key says"));
            }
            for (at, index) in schema.indexes.iter().enumerate() {
                let (entry, size) = table.entry(index, &row, primary)?;
                if !tree::contains(reading, table.indexes[at], &entry)? {
                    return Err(Error::Corrupt("a record is missing from an index"));
                }
                let is_unique = schema.definition.indexes[at].is_unique && !index.has_null(&row);
                if is_unique && view.is_taken(table.indexes[at], &entry, size)? {
                    return Err(table.duplicate(index));
                }
            }
            for reference in schema.references() {
                view.check_reference(&table, reference, &row, primary)?;
            }
            is_there = cursor.next()?;
        }
    }
    Ok(used)
}
