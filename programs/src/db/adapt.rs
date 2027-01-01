//! Makes the tables that the structs of the programs need, or changes those that there are.

use super::{
    Error, Value,
    database::Changes,
    fields::{Choice, Column, Mark},
    pages::PageId,
    schema::{Definition, Field, Index, Part, Reference, Schema},
    table::{Table, zero},
    tree::{self, Cursor},
};
use alloc::{collections::BTreeSet, format, rc::Rc, string::String, vec::Vec};

/// Bytes of the entries of a new index that are sorted in memory, as it is much faster to add them in order.
const SORTED: usize = 1 << 20;

/// Parts of a key, with the position that the struct gives them.
#[derive(Default)]
struct Parts(Vec<(u32, Part)>);

impl Parts {
    fn add(&mut self, field: usize, choices: &[Choice]) {
        let mut part = Part {
            field,
            is_descending: false,
            is_text: false,
        };
        let mut position = 0;
        for choice in choices {
            match choice {
                Choice::Descending => part.is_descending = true,
                Choice::Text => part.is_text = true,
                Choice::Position(number) => position = *number,
            }
        }
        // Those without a position go first, in the order of the struct.
        let before = self.0.iter().rposition(|(other, _)| *other <= position);
        self.0
            .insert(before.map_or(0, |at| at + 1), (position, part));
    }

    fn into_list(self) -> Vec<Part> {
        self.0.into_iter().map(|(_, part)| part).collect()
    }
}

/// The table that a struct needs.
fn wanted(name: &str, columns: &[Column]) -> Result<Definition, Error> {
    let mut fields = Vec::new();
    let mut key = Parts::default();
    let mut indexes: Vec<(&str, bool, Parts)> = Vec::new();
    for (at, column) in columns.iter().enumerate() {
        let mut field = Field::new(column.name(), column.kind);
        (field.is_nullable, field.is_time) = (column.is_nullable, column.is_time);
        for mark in column.marks {
            match mark {
                Mark::Key(choices) => key.add(at, choices),
                Mark::Serial => field.is_serial = true,
                Mark::References(table, is_cascade) => {
                    field.reference = Some(Reference {
                        table: (*table).into(),
                        is_cascade: *is_cascade,
                    });
                }
                Mark::Was(_) => {}
                Mark::Index(index, choices) | Mark::Unique(index, choices) => {
                    let is_unique = matches!(mark, Mark::Unique(..));
                    let index = if index.is_empty() {
                        column.name()
                    } else {
                        index
                    };
                    let found = indexes.iter().position(|(other, ..)| *other == index);
                    let found = found.unwrap_or_else(|| {
                        indexes.push((index, is_unique, Parts::default()));
                        indexes.len() - 1
                    });
                    if indexes[found].1 != is_unique {
                        let text = format!("the index \"{index}\" is unique only in some fields");
                        return Err(Error::Definition(text));
                    }
                    indexes[found].2.add(at, choices);
                }
            }
        }
        fields.push(field);
    }
    let index = |(name, is_unique, parts): (&str, bool, Parts)| Index {
        name: name.into(),
        is_unique,
        parts: parts.into_list(),
        root: 0,
    };
    Ok(Definition {
        name: name.into(),
        version: 1,
        fields,
        key: key.into_list(),
        root: 0,
        indexes: indexes.into_iter().map(index).collect(),
        serial: 0,
    })
}

/// Names that the fields had before, each one with the column that has it now.
fn old_names(columns: &[Column]) -> impl Iterator<Item = (&'static str, &Column)> {
    columns.iter().flat_map(|column| {
        let old = column.marks.iter().filter_map(|mark| match mark {
            Mark::Was(name) => Some(*name),
            _ => None,
        });
        old.map(move |name| (name, column))
    })
}

/// Gives the fields, and the indexes that are called like them, their new names.
fn rename(new: &mut Definition, wanted: &Definition, columns: &[Column]) {
    for (old, column) in old_names(columns) {
        let name = column.name();
        if new.field(name).is_some() {
            continue;
        }
        let Some(at) = new.field(old) else {
            continue;
        };
        new.fields[at].name = name.into();
        let has = |definition: &Definition, name| {
            definition
                .indexes
                .iter()
                .position(|index| index.name == name)
        };
        let is_free = has(new, name).is_none() && has(wanted, old).is_none();
        if let Some(at) = has(new, old)
            && is_free
            && has(wanted, name).is_some()
        {
            new.indexes[at].name = name.into();
        }
    }
}

/// Changes the fields into those that are wanted. The ones that the struct does not have stay.
fn adapt_fields(new: &mut Definition, wanted: &Definition) -> Result<(), Error> {
    let wrong = |what: String| Err(Error::Definition(what));
    let mut is_added = false;
    for field in &wanted.fields {
        let name = &field.name;
        let Some(at) = new.field(name) else {
            if field.is_serial {
                return wrong(format!(
                    "\"{name}\" cannot be added to the table, as it is serial"
                ));
            }
            if !is_added {
                new.next_version()?;
                is_added = true;
            }
            let mut field = field.clone();
            field.added = new.version;
            if !field.is_nullable {
                field.set_default(zero(field.kind))?;
            }
            new.fields.push(field);
            continue;
        };
        let old = &mut new.fields[at];
        if old.kind != field.kind || old.is_nullable != field.is_nullable {
            return wrong(format!(
                "the type of \"{name}\" is another one in the table"
            ));
        }
        if old.is_serial != field.is_serial {
            return wrong(format!("\"{name}\" is serial only in one of them"));
        }
        old.reference = field.reference.clone();
        old.is_time = field.is_time;
    }
    Ok(())
}

/// Changes the indexes into those that are wanted. Returns the trees of those that are left, which are 0 for the new ones,
/// and of those that no longer are. The ones with fields that the struct does not have stay.
fn adapt_indexes(
    new: &mut Definition,
    wanted: &Definition,
    columns: &[Column],
    trees: &[PageId],
) -> (Vec<Option<PageId>>, Vec<PageId>) {
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    let indexes = core::mem::take(&mut new.indexes);
    for (index, &tree) in indexes.into_iter().zip(trees) {
        let parts = new.describe(&index.parts);
        let same_name = wanted.indexes.iter().find(|other| other.name == index.name);
        let is_same = same_name.is_some_and(|other| {
            other.is_unique == index.is_unique && wanted.describe(&other.parts) == parts
        });
        let is_known = parts.iter().all(|(name, ..)| {
            wanted.field(name).is_some() || old_names(columns).any(|(old, _)| old == *name)
        });
        if is_same || same_name.is_none() && !is_known {
            kept.push(Some(tree));
            new.indexes.push(index);
        } else {
            dropped.push(tree);
        }
    }
    for index in &wanted.indexes {
        if new.indexes.iter().any(|other| other.name == index.name) {
            continue;
        }
        let mut index = index.clone();
        for part in &mut index.parts {
            let name = &wanted.fields[part.field].name;
            part.field = new.field(name).unwrap_or(usize::MAX); // it has just been added
        }
        kept.push(None);
        new.indexes.push(index);
    }
    (kept, dropped)
}

impl Changes<'_> {
    pub(super) fn adapt(&mut self, name: &str, columns: &[Column]) -> Result<(), Error> {
        let wanted = wanted(name, columns)?;
        wanted.validate().map_err(Error::Definition)?;
        let Some(table) = self.view().find_table(name)? else {
            return self.add_table(wanted);
        };

        let old = &table.schema.definition;
        let mut new = old.clone();
        rename(&mut new, &wanted, columns);
        if new.describe(&new.key) != wanted.describe(&wanted.key) {
            return Err(Error::Definition(
                "the key is another one in the table".into(),
            ));
        }
        adapt_fields(&mut new, &wanted)?;
        // An older program has put this one back. The struct would always leave it empty.
        for (name, _) in old_names(columns) {
            if let Some(at) = new.field(name) {
                new.fields[at].reference = None;
            }
        }
        let (trees, dropped) = adapt_indexes(&mut new, &wanted, columns, &table.indexes);
        self.alter(table, new, &trees, dropped)
    }

    /// The definition must be right, and there must be no table with its name.
    pub(super) fn add_table(&mut self, definition: Definition) -> Result<(), Error> {
        self.check_targets(&definition)?;
        let mut table = Table::new(definition);
        table.is_altered = true;
        self.set_table(table);
        Ok(())
    }

    /// Changes what a table is like. `trees` has those of the indexes, where the new ones have none, and `dropped`, those
    /// of the indexes that are gone.
    pub(super) fn alter(
        &mut self,
        mut table: Table,
        new: Definition,
        trees: &[Option<PageId>],
        dropped: Vec<PageId>,
    ) -> Result<(), Error> {
        let old = table.schema.clone();
        if new == old.definition {
            return Ok(());
        }
        new.validate().map_err(Error::Definition)?;
        self.check_targets(&new)?;

        table.schema = Rc::new(Schema::new(new));
        table.is_altered = true;
        table.indexes = trees.iter().map(|tree| tree.unwrap_or(0)).collect();
        self.all_or_nothing(|changes| {
            for mut tree in dropped {
                tree::clear(&mut changes.writing, &mut tree)?;
            }
            let added = trees.iter().enumerate().filter(|(_, tree)| tree.is_none());
            for (at, _) in added {
                changes.fill(&mut table, at)?;
            }
            changes.set_table(table.clone());
            changes.check_new_references(&table, &old)
        })
    }

    /// Checks that the tables that the fields refer to have the key that they need.
    fn check_targets(&self, definition: &Definition) -> Result<(), Error> {
        let live = definition.fields.iter().filter(|field| field.dropped == 0);
        for field in live {
            let Some(Reference { table, .. }) = &field.reference else {
                continue;
            };
            let target = match *table == definition.name {
                true => None,
                false => Some(self.view().find_table(table)?.ok_or_else(|| {
                    Error::Definition(format!("the table \"{table}\" must be made before"))
                })?),
            };
            let target = target
                .as_ref()
                .map_or(definition, |table| &table.schema.definition);
            let is_right = match &target.key[..] {
                [part] => target.fields[part.field].kind == field.kind,
                _ => false,
            };
            if !is_right {
                let name = &field.name;
                let text = format!("the key of \"{table}\" is not like the field \"{name}\"");
                return Err(Error::Definition(text));
            }
        }
        Ok(())
    }

    /// Checks the fields that did not refer to the same table before, in all the records.
    fn check_new_references(&self, table: &Table, old: &Schema) -> Result<(), Error> {
        let is_new = |(place, reference): &(usize, &Reference)| {
            let before = old.definition.fields.get(table.schema.live[*place]);
            let before = before.and_then(|field| field.reference.as_ref());
            before.is_none_or(|before| before.table != reference.table)
        };
        let references: Vec<_> = table.schema.references().filter(is_new).collect();
        if references.is_empty() {
            return Ok(());
        }
        let view = self.view();
        let mut cursor = Cursor::new(view.source, table.root);
        let mut is_there = cursor.first()?;
        while is_there && let Some(primary) = cursor.key() {
            let row = table.schema.decode(&cursor.value()?.unwrap_or_default())?;
            for reference in &references {
                view.check_reference(table, *reference, &row, primary)?;
            }
            is_there = cursor.next()?;
        }
        Ok(())
    }

    /// Puts all the records in a new index.
    fn fill(&mut self, table: &mut Table, at: usize) -> Result<(), Error> {
        let schema = table.schema.clone();
        let index = &schema.indexes[at];
        let is_unique = schema.definition.indexes[at].is_unique;
        let mut next = Some(Vec::new());
        while let Some(start) = next.take() {
            let mut entries = BTreeSet::new();
            let mut size = 0;
            let view = self.view();
            let max_key = tree::max_key(view.source.page_size());
            let mut cursor = Cursor::new(view.source, table.root);
            let mut is_there = cursor.seek(&start)?;
            while is_there && let Some(primary) = cursor.key() {
                if size > SORTED {
                    next = Some(primary.into());
                    break;
                }
                let row: Vec<Value> = schema.decode(&cursor.value()?.unwrap_or_default())?;
                let (entry, own) = table.entry(index, &row, primary)?;
                if entry.len() > max_key {
                    return Err(Error::KeyTooLarge);
                }
                size += entry.len() + size_of::<(Vec<u8>, usize)>();
                let must_differ = is_unique && !index.has_null(&row);
                entries.insert((entry, must_differ.then_some(own)));
                is_there = cursor.next()?;
            }
            drop(cursor);
            for (entry, own) in entries {
                if let Some(own) = own
                    && self.view().is_taken(table.indexes[at], &entry, own)?
                {
                    return Err(table.duplicate(index));
                }
                tree::put(&mut self.writing, &mut table.indexes[at], &entry, &[])?;
            }
        }
        Ok(())
    }
}
