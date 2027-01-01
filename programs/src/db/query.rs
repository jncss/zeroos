//! Searches: which records, in which order, and what to do with them.

use super::{
    Error, Value,
    database::{Changes, Database, View},
    fields::{Record, Values},
    key,
    pages::PageId,
    table::{Mode, Table, search_values},
    tree::Cursor,
};
use alloc::{boxed::Box, string::String, vec::Vec};
use core::mem;

/// Where a search is done: in the database, by itself, or as a part of something else.
pub trait Place {
    #[doc(hidden)]
    fn look(&mut self, f: &mut dyn FnMut(&View) -> Result<(), Error>) -> Result<(), Error>;
}

/// The same, where records can also be changed.
pub trait ChangePlace: Place {
    #[doc(hidden)]
    fn alter(&mut self, f: &mut dyn FnMut(&mut Changes) -> Result<(), Error>) -> Result<(), Error>;
}

impl Place for &mut Database {
    fn look(&mut self, f: &mut dyn FnMut(&View) -> Result<(), Error>) -> Result<(), Error> {
        self.read(|view| f(view))
    }
}

impl ChangePlace for &mut Database {
    fn alter(&mut self, f: &mut dyn FnMut(&mut Changes) -> Result<(), Error>) -> Result<(), Error> {
        self.change(|changes| f(changes))
    }
}

impl Place for &View<'_> {
    fn look(&mut self, f: &mut dyn FnMut(&View) -> Result<(), Error>) -> Result<(), Error> {
        f(self)
    }
}

impl Place for &mut Changes<'_> {
    fn look(&mut self, f: &mut dyn FnMut(&View) -> Result<(), Error>) -> Result<(), Error> {
        f(&self.view())
    }
}

impl ChangePlace for &mut Changes<'_> {
    fn alter(&mut self, f: &mut dyn FnMut(&mut Changes) -> Result<(), Error>) -> Result<(), Error> {
        f(self)
    }
}

/// One of the ends of a search.
struct Bound {
    values: Vec<Value>,
    /// The last value is only the beginning of a text.
    is_start: bool,
    /// The records with these values are left out.
    is_open: bool,
}

impl Bound {
    fn encode(&self, fields: &[key::Field]) -> Result<Vec<u8>, Error> {
        let values = search_values(fields, &self.values);
        match self.is_start {
            true => key::encode_start(fields, &values),
            false => key::encode(fields, &values),
        }
    }
}

/// The part of a search that does not depend on the type of the records.
#[derive(Default)]
struct Range {
    index: Option<String>,
    from: Option<Bound>,
    to: Option<Bound>,
    /// Only what goes after a record.
    after: Option<Vec<Value>>,
    is_reversed: bool,
}

impl Range {
    /// Calls `f` with the primary key of each record, until it returns `false`.
    fn walk(
        &self,
        view: &View,
        table: &Table,
        places: &[usize],
        f: &mut dyn FnMut(&[u8]) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        let schema = &table.schema;
        let index = match &self.index {
            None => None,
            Some(name) => {
                let mut indexes = schema.definition.indexes.iter();
                let at = indexes.position(|index| index.name == *name);
                Some(at.ok_or_else(|| Error::NoIndex(name.clone()))?)
            }
        };
        let own = index.map(|at| &schema.indexes[at].fields[..]);
        let root = index.map_or(table.root, |at| table.indexes[at]);
        let fields = [own.unwrap_or_default(), &schema.primary.fields].concat();

        // All the keys from the first one on, and before the second one.
        let mut low = Vec::new();
        if let Some(from) = &self.from {
            low = from.encode(&fields)?;
            if from.is_open {
                match key::after(&low) {
                    Some(after) => low = after,
                    None => return Ok(()),
                }
            }
        }
        let mut high = None;
        if let Some(to) = &self.to {
            let key = to.encode(&fields)?;
            high = if to.is_open {
                Some(key)
            } else {
                key::after(&key)
            };
        }
        if let Some(values) = &self.after {
            let row = table.row(places, values.clone());
            let primary = schema.primary.encode(&row)?;
            let mut key = match index {
                Some(at) => table.entry(&schema.indexes[at], &row, &primary)?.0,
                None => primary,
            };
            if self.is_reversed {
                high = Some(high.map_or(key.clone(), |high| high.min(key)));
            } else {
                key.push(0);
                low = low.max(key);
            }
        }

        let range = (&low[..], high.as_deref());
        walk_between(
            view,
            root,
            own,
            range,
            self.is_reversed,
            &mut |_, primary| f(primary),
        )
    }
}

/// Goes through the keys of a tree, from the first one of `range` to those before the second one, and calls `f` with
/// each one and the primary key that it has, until it returns `false`. `own` are the fields of the index, if it is one.
pub(super) fn walk_between(
    view: &View,
    root: PageId,
    own: Option<&[key::Field]>,
    (low, high): (&[u8], Option<&[u8]>),
    is_reversed: bool,
    f: &mut dyn FnMut(&[u8], &[u8]) -> Result<bool, Error>,
) -> Result<(), Error> {
    let mut cursor = Cursor::new(view.source, root);
    let mut is_there = match (is_reversed, high) {
        (false, _) => cursor.seek(low)?,
        (true, Some(high)) => cursor.seek_before(high)?,
        (true, None) => cursor.last()?,
    };
    while is_there && let Some(key) = cursor.key() {
        let is_inside = match is_reversed {
            false => high.is_none_or(|high| key < high),
            true => key >= low,
        };
        if !is_inside {
            break;
        }
        let primary = match own {
            Some(own) => key::decode(own, key)?.1,
            None => key,
        };
        if !f(key, primary)? {
            break;
        }
        is_there = match is_reversed {
            false => cursor.next()?,
            true => cursor.previous()?,
        };
    }
    Ok(())
}

/// A search in a table, which does nothing until it is told what to do with the records:
///
/// ```ignore
/// let clients = db.find::<Client>().by("city").equal("Girona").list()?;
/// ```
///
/// The limits can have only the first fields of the index, and then they are for all the records with them. They follow
/// its order: if it is descending, `from` is the largest value.
pub struct Query<'a, T, P> {
    place: P,
    range: Range,
    filters: Vec<Box<dyn Fn(&T) -> bool + 'a>>,
    limit: usize,
}

impl<'a, T: Record, P: Place> Query<'a, T, P> {
    pub(super) fn new(place: P) -> Self {
        Self {
            place,
            range: Range::default(),
            filters: Vec::new(),
            limit: usize::MAX,
        }
    }

    /// Uses an index, and its order. Otherwise, it is that of the key.
    pub fn by(mut self, index: &str) -> Self {
        self.range.index = Some(index.into());
        self
    }

    /// The records with these values.
    pub fn equal(self, values: impl Values) -> Self {
        self.both(values.values(), false)
    }

    /// The records with a text that starts like this. Of several values, it is the last one.
    pub fn starts_with(self, values: impl Values) -> Self {
        self.both(values.values(), true)
    }

    fn both(mut self, values: Vec<Value>, is_start: bool) -> Self {
        let bound = |values| Bound {
            values,
            is_start,
            is_open: false,
        };
        self.range.from = Some(bound(values.clone()));
        self.range.to = Some(bound(values));
        self
    }

    /// From these values on, with them.
    pub fn from(mut self, values: impl Values) -> Self {
        self.range.from = Some(limit(values, false));
        self
    }

    /// The same, without them.
    pub fn after(mut self, values: impl Values) -> Self {
        self.range.from = Some(limit(values, true));
        self
    }

    /// Up to these values, with them.
    pub fn to(mut self, values: impl Values) -> Self {
        self.range.to = Some(limit(values, false));
        self
    }

    /// The same, without them.
    pub fn before(mut self, values: impl Values) -> Self {
        self.range.to = Some(limit(values, true));
        self
    }

    /// Only those that go after a record in the order of the search, whether it is still there or not. With
    /// `limit`, it gives the next page.
    pub fn after_record(mut self, record: &T) -> Self {
        self.range.after = Some(record.to_values());
        self
    }

    /// From the last one to the first one. What the limits mean does not change.
    pub fn reverse(mut self) -> Self {
        self.range.is_reversed = !self.range.is_reversed;
        self
    }

    /// Only those that `f` says. It works with any field, but all the records between the limits are read.
    pub fn filter(mut self, f: impl Fn(&T) -> bool + 'a) -> Self {
        self.filters.push(Box::new(f));
        self
    }

    /// No more than these.
    pub fn limit(mut self, count: usize) -> Self {
        self.limit = count;
        self
    }

    /// All the records. If there can be many, `each` or `limit` need less memory.
    pub fn list(self) -> Result<Vec<T>, Error> {
        let mut list = Vec::new();
        self.each(|record| list.push(record))?;
        Ok(list)
    }

    /// Calls `f` with each record. Meanwhile, no other program can change the database.
    pub fn each(mut self, mut f: impl FnMut(T)) -> Result<(), Error> {
        let (range, filters, limit) = (self.range, self.filters, self.limit);
        self.place
            .look(&mut |view| scan(view, &range, &filters, limit, &mut |_, record| f(record)))
    }

    pub fn first(self) -> Result<Option<T>, Error> {
        Ok(self.limit(1).list()?.pop())
    }

    /// How many there are. The records are only read if there is a `filter`.
    pub fn count(mut self) -> Result<usize, Error> {
        let (range, filters, limit) = (self.range, self.filters, self.limit);
        let mut count = 0;
        self.place.look(&mut |view| {
            count = 0;
            if !filters.is_empty() {
                return scan(view, &range, &filters, limit, &mut |_, _| count += 1);
            }
            let table = view.table(T::TABLE)?;
            let places = table.places(T::COLUMNS)?;
            range.walk(view, &table, &places, &mut |_| {
                let is_inside = count < limit;
                count += usize::from(is_inside);
                Ok(is_inside)
            })
        })?;
        Ok(count)
    }

    /// Changes each record with `f`, and returns how many there were. All of them are read before, so none is changed
    /// twice. Their key cannot change.
    pub fn update(mut self, mut f: impl FnMut(&mut T)) -> Result<usize, Error>
    where
        P: ChangePlace,
    {
        let (range, filters, limit) = (self.range, self.filters, self.limit);
        let mut count = 0;
        self.place.alter(&mut |changes| {
            let mut list = Vec::new();
            scan(
                &changes.view(),
                &range,
                &filters,
                limit,
                &mut |primary, record| {
                    list.push((primary.to_vec(), record));
                },
            )?;
            count = list.len();
            for (primary, mut record) in list {
                f(&mut record);
                let table = changes.view().table(T::TABLE)?;
                let row = table.row(&table.places(T::COLUMNS)?, record.to_values());
                let key = &table.schema.primary;
                if key.encode(&row)? != primary {
                    return Err(Error::WrongType(key.fields[0].name.clone()));
                }
                changes.store(T::TABLE, T::COLUMNS, record.to_values(), Mode::Update)?;
            }
            Ok(())
        })?;
        Ok(count)
    }

    /// Removes the records, and returns how many there were, without those that are removed in cascade. If others refer to
    /// any of them, none is removed.
    pub fn remove(mut self) -> Result<usize, Error>
    where
        P: ChangePlace,
    {
        let (range, filters, limit) = (self.range, self.filters, self.limit);
        let mut count = 0;
        self.place.alter(&mut |changes| {
            let mut keys = Vec::new();
            scan::<T>(
                &changes.view(),
                &range,
                &filters,
                limit,
                &mut |primary, _| {
                    keys.push(primary.to_vec());
                },
            )?;
            count = keys.len();
            changes.remove_all(T::TABLE, mem::take(&mut keys))
        })?;
        Ok(count)
    }
}

fn limit(values: impl Values, is_open: bool) -> Bound {
    Bound {
        values: values.values(),
        is_start: false,
        is_open,
    }
}

/// Calls `f` with each record and its primary key.
fn scan<T: Record>(
    view: &View,
    range: &Range,
    filters: &[Box<dyn Fn(&T) -> bool + '_>],
    limit: usize,
    f: &mut dyn FnMut(&[u8], T),
) -> Result<(), Error> {
    let table = view.table(T::TABLE)?;
    let places = table.places(T::COLUMNS)?;
    let mut count = 0;
    range.walk(view, &table, &places, &mut |primary| {
        if count >= limit {
            return Ok(false);
        }
        let record: T = table.read(&places, view.sure_row(&table, primary)?)?;
        if filters.iter().all(|filter| filter(&record)) {
            count += 1;
            f(primary, record);
        }
        Ok(count < limit)
    })
}
