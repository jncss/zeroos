//! Changes to what the tables are like, without structs: the administration page makes them in those of any file. They are
//! the ones of goisam, and leave the same in the file.

use super::{
    Error, Value,
    database::{Changes, View},
    key,
    pages::PageId,
    schema::{Definition, Field, Index, Part, Reference, Schema},
    table::{Table, zero},
    tree::{self, Cursor},
};
use alloc::{format, rc::Rc, string::String, vec, vec::Vec};

/// Field of a new index.
pub struct IndexField {
    pub name: String,
    pub is_descending: bool,
    /// Capital letters and accents make no difference.
    pub is_text: bool,
}

fn wrong<T>(what: String) -> Result<T, Error> {
    Err(Error::Definition(what))
}

fn field_of(definition: &Definition, name: &str) -> Result<usize, Error> {
    let missing = || Error::Definition(format!("there is no field \"{name}\""));
    definition.field(name).ok_or_else(missing)
}

fn index_of(definition: &Definition, name: &str) -> Result<usize, Error> {
    let found = definition
        .indexes
        .iter()
        .position(|index| index.name == name);
    found.ok_or_else(|| Error::NoIndex(name.into()))
}

/// Trees of a table whose indexes are still the same.
fn trees_of(table: &Table) -> Vec<Option<PageId>> {
    table.indexes.iter().copied().map(Some).collect()
}

impl View<'_> {
    /// Whether some record has a value in a field that refers to another table. The nulls are together in its index.
    fn is_used(&self, table: &Table, place: usize) -> Result<bool, Error> {
        let schema = &table.schema;
        let (root, fields) = match schema.leading(place) {
            Some(index) => (table.indexes[index], &schema.indexes[index].fields),
            None => (table.root, &schema.primary.fields),
        };
        let mut cursor = Cursor::new(self.source, root);
        if !cursor.first()? || !fields[0].is_nullable {
            return Ok(cursor.key().is_some());
        }
        let null = key::encode(fields, &[Value::Null])?;
        if !cursor.key().is_some_and(|key| key.starts_with(&null)) {
            return Ok(true);
        }
        match key::after(&null) {
            Some(after) => cursor.seek(&after),
            None => Ok(false),
        }
    }
}

impl Changes<'_> {
    /// Makes a table that only has its key, with these fields. The others are added later.
    pub fn create_table(&mut self, name: &str, fields: Vec<Field>) -> Result<(), Error> {
        self.check_free(name)?;
        let part = |field| Part {
            field,
            is_descending: false,
            is_text: false,
        };
        let definition = Definition {
            name: name.into(),
            version: 1,
            key: (0..fields.len()).map(part).collect(),
            fields,
            root: 0,
            indexes: Vec::new(),
            serial: 0,
        };
        definition.validate().map_err(Error::Definition)?;
        self.add_table(definition)
    }

    fn check_free(&self, name: &str) -> Result<(), Error> {
        match self.view().find_table(name)? {
            Some(_) => wrong(format!("there is already a table \"{name}\"")),
            None => Ok(()),
        }
    }

    /// The fields that refer to it, also those of other tables, go with its new name.
    pub fn rename_table(&mut self, old: &str, name: &str) -> Result<(), Error> {
        let table = self.view().table(old)?;
        if old == name {
            return Ok(());
        }
        self.check_free(name)?;
        let mut renamed = Vec::new();
        for mut other in self.view().all_tables()? {
            let mut new = other.schema.definition.clone();
            let is_it = new.name == table.name();
            if is_it {
                new.name = name.into();
            }
            let references = new
                .fields
                .iter_mut()
                .filter_map(|field| field.reference.as_mut());
            for reference in references.filter(|reference| reference.table == old) {
                reference.table = name.into();
            }
            if new != other.schema.definition {
                new.validate().map_err(Error::Definition)?;
                other.schema = Rc::new(Schema::new(new));
                other.is_altered = true;
                renamed.push(other);
            }
        }
        self.all_or_nothing(|changes| {
            changes.forget(old)?;
            renamed
                .into_iter()
                .for_each(|table| changes.set_table(table));
            Ok(())
        })
    }

    /// Takes a table out of the catalog. Its trees stay.
    fn forget(&mut self, name: &str) -> Result<(), Error> {
        self.tables.get_mut().remove(name);
        // It is not there yet if it has just been made.
        tree::remove(&mut self.writing, &mut self.catalog, name.as_bytes())?;
        Ok(())
    }

    /// Removes all the records at once, unless those of other tables refer to some of them, even if it is in cascade.
    /// The serial field goes on from the same number.
    pub fn clear_table(&mut self, name: &str) -> Result<(), Error> {
        let view = self.view();
        let mut table = view.table(name)?;
        for other in view.all_tables()? {
            for (place, reference) in other.schema.references() {
                let is_other = other.name() != name && reference.table == name;
                if is_other && view.is_used(&other, place)? {
                    return Err(Error::InUse(other.field_name(place)));
                }
            }
        }
        self.all_or_nothing(|changes| {
            changes.clear_trees(&mut table)?;
            changes.set_table(table);
            Ok(())
        })
    }

    fn clear_trees(&mut self, table: &mut Table) -> Result<(), Error> {
        let trees = [&mut table.root].into_iter().chain(&mut table.indexes);
        for root in trees {
            tree::clear(&mut self.writing, root)?;
        }
        Ok(())
    }

    /// Removes a table with its records, unless another one refers to it.
    pub fn drop_table(&mut self, name: &str) -> Result<(), Error> {
        let view = self.view();
        let mut table = view.table(name)?;
        for (schema, place, _) in view.references_to(name)? {
            let other = &schema.definition.name;
            if other != name {
                let field = schema.fields().nth(place).map_or("", |field| &field.name);
                return wrong(format!("the field \"{field}\" of \"{other}\" refers to it"));
            }
        }
        self.all_or_nothing(|changes| {
            changes.clear_trees(&mut table)?;
            changes.forget(name)
        })
    }

    /// Changes the definition of a table without touching its indexes.
    fn redefine(
        &mut self,
        table: &str,
        f: impl FnOnce(&mut Definition) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let table = self.view().table(table)?;
        let mut new = table.schema.definition.clone();
        f(&mut new)?;
        let trees = trees_of(&table);
        self.alter(table, new, &trees, Vec::new())
    }

    /// Adds a field. The records that there are have `value` in it: if it cannot be null, something is needed.
    pub fn add_field(&mut self, table: &str, mut field: Field, value: Value) -> Result<(), Error> {
        self.redefine(table, |new| {
            new.next_version()?;
            field.added = new.version;
            match value {
                Value::Null if field.is_nullable => {}
                Value::Null => field.set_default(zero(field.kind))?,
                value => field.set_default(value)?,
            }
            new.fields.push(field);
            Ok(())
        })
    }

    /// The indexes keep their names, also those that are called like it.
    pub fn rename_field(&mut self, table: &str, old: &str, name: &str) -> Result<(), Error> {
        self.redefine(table, |new| {
            let at = field_of(new, old)?;
            new.fields[at].name = name.into();
            Ok(())
        })
    }

    /// Tells whether the numbers of a field are dates. They do not change.
    pub fn set_time(&mut self, table: &str, field: &str, is_time: bool) -> Result<(), Error> {
        self.redefine(table, |new| {
            let at = field_of(new, field)?;
            new.fields[at].is_time = is_time;
            Ok(())
        })
    }

    /// Drops a field, and the indexes that have nothing else. It cannot be in the key, nor in an index with others.
    pub fn drop_field(&mut self, table: &str, name: &str) -> Result<(), Error> {
        let table = self.view().table(table)?;
        let mut new = table.schema.definition.clone();
        let at = field_of(&new, name)?;
        let has = |parts: &[Part]| parts.iter().any(|part| part.field == at);
        if has(&new.key) {
            return wrong(format!("\"{name}\" is in the key of the table"));
        }
        let (mut trees, mut dropped) = (Vec::new(), Vec::new());
        for (index, &tree) in core::mem::take(&mut new.indexes)
            .into_iter()
            .zip(&table.indexes)
        {
            match has(&index.parts) {
                true if index.parts.len() > 1 => {
                    let index = index.name;
                    return wrong(format!(
                        "the index \"{index}\" has \"{name}\": remove it first"
                    ));
                }
                true => dropped.push(tree),
                false => {
                    new.indexes.push(index);
                    trees.push(Some(tree));
                }
            }
        }
        new.next_version()?;
        new.fields[at].dropped = new.version;
        self.alter(table, new, &trees, dropped)
    }

    /// Adds an index, with all the records.
    pub fn add_index(
        &mut self,
        table: &str,
        name: &str,
        is_unique: bool,
        fields: &[IndexField],
    ) -> Result<(), Error> {
        if fields.is_empty() {
            return wrong("the index needs some field".into());
        }
        let table = self.view().table(table)?;
        let mut new = table.schema.definition.clone();
        let part = |field: &IndexField| {
            Ok(Part {
                field: field_of(&new, &field.name)?,
                is_descending: field.is_descending,
                is_text: field.is_text,
            })
        };
        let parts = fields.iter().map(part).collect::<Result<_, Error>>()?;
        new.indexes.push(Index {
            name: name.into(),
            is_unique,
            parts,
            root: 0,
        });
        let mut trees = trees_of(&table);
        trees.push(None);
        self.alter(table, new, &trees, Vec::new())
    }

    pub fn rename_index(&mut self, table: &str, old: &str, name: &str) -> Result<(), Error> {
        self.redefine(table, |new| {
            let at = index_of(new, old)?;
            new.indexes[at].name = name.into();
            Ok(())
        })
    }

    /// It cannot be the one that a field needs to refer to another table.
    pub fn drop_index(&mut self, table: &str, name: &str) -> Result<(), Error> {
        let table = self.view().table(table)?;
        let mut new = table.schema.definition.clone();
        let at = index_of(&new, name)?;
        new.indexes.remove(at);
        let mut trees = trees_of(&table);
        trees.remove(at);
        let dropped = vec![table.indexes[at]];
        self.alter(table, new, &trees, dropped)
    }

    /// Makes a field refer to a table, or to none. All its values must be there. It needs an index that starts with
    /// the field: if there is none, it is added, and its name is returned.
    pub fn set_reference(
        &mut self,
        table: &str,
        field: &str,
        reference: Option<Reference>,
    ) -> Result<Option<String>, Error> {
        let table = self.view().table(table)?;
        let mut new = table.schema.definition.clone();
        let at = field_of(&new, field)?;
        let mut trees = trees_of(&table);
        let mut added = None;
        if reference.is_some() && !new.is_indexed(at) {
            let is_free = |name: &String| new.indexes.iter().all(|index| index.name != *name);
            let others = (2..).map(|number| format!("{field}_{number}"));
            let name = [String::from(field)]
                .into_iter()
                .chain(others)
                .find(is_free);
            let name = name.unwrap_or_default();
            new.indexes.push(Index {
                name: name.clone(),
                is_unique: false,
                parts: vec![Part {
                    field: at,
                    is_descending: false,
                    is_text: false,
                }],
                root: 0,
            });
            trees.push(None);
            added = Some(name);
        }
        new.fields[at].reference = reference;
        self.alter(table, new, &trees, Vec::new())?;
        Ok(added)
    }
}
