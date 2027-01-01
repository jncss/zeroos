//! Changes to the tables of a database without their structs, as the administration page makes them.

use super::{
    db::{
        Database, Error, Kind, Value,
        manage::{Order, Search},
        schema::{Field, Reference},
        structure::IndexField,
    },
    db_tests::{Random, file},
};
use std::collections::BTreeMap;

const PATH: &str = "structure.db";

type Row = BTreeMap<String, Value>;

/// Everything that there is: the definition of each table, and its records.
fn all(db: &mut Database) -> BTreeMap<String, (String, Vec<Row>)> {
    db.read(|view| {
        let mut tables = BTreeMap::new();
        for schema in view.schemas()? {
            let name = &schema.definition.name;
            let names: Vec<_> = schema.fields().map(|field| field.name.clone()).collect();
            let search = Search {
                order: Order::Key,
                is_reversed: false,
                tests: Vec::new(),
            };
            let mut rows = Vec::new();
            view.search(name, &search, None, &mut |found| {
                let row = found.read()?.unwrap();
                rows.push(names.iter().cloned().zip(row).collect());
                Ok(true)
            })?;
            tables.insert(name.clone(), (schema.definition.to_json(), rows));
        }
        Ok(tables)
    })
    .unwrap()
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn serial() -> Field {
    let mut field = Field::new("id", Kind::Int);
    field.is_serial = true;
    field
}

fn nullable(name: &str, kind: Kind) -> Field {
    let mut field = Field::new(name, kind);
    field.is_nullable = true;
    field
}

fn by(name: &str) -> IndexField {
    IndexField {
        name: name.into(),
        is_descending: false,
        is_text: false,
    }
}

fn to(table: &str) -> Option<Reference> {
    Some(Reference {
        table: table.into(),
        is_cascade: true,
    })
}

fn wrong<T>(what: &str) -> Result<T, Error> {
    Err(Error::Definition(what.into()))
}

/// Two tables, `cities` and `people`, and the second refers to the first.
fn open() -> Database {
    let mut db = Database::open(PATH).unwrap();
    db.change(|changes| {
        changes.create_table("cities", vec![Field::new("code", Kind::Text)])?;
        changes.create_table("people", vec![serial()])?;
        changes.add_field("people", Field::new("name", Kind::Text), Value::Null)?;
        changes.add_field("people", nullable("city", Kind::Text), Value::Null)?;
        changes.save_row("cities", None, vec![text("vic")])?;
        for (name, city) in [
            ("Anna", text("vic")),
            ("ànna", Value::Null),
            ("Biel", text("vic")),
        ] {
            changes.save_row("people", None, vec![Value::Int(0), text(name), city])?;
        }
        let added = changes.set_reference("people", "city", to("cities"))?;
        assert_eq!(added.as_deref(), Some("city"));
        Ok(())
    })
    .unwrap();
    db.check().unwrap();
    db
}

#[test]
fn tables_are_made_and_changed() {
    let mut db = open();
    db.change(|changes| {
        // Fields, with what the records from before have.
        changes.add_field(
            "people",
            Field::new("age", Kind::Unsigned),
            Value::Unsigned(7),
        )?;
        changes.add_field("people", Field::new("since", Kind::Int), Value::Null)?;
        changes.set_time("people", "since", true)?;
        changes.rename_field("people", "name", "who")?;
        changes.rename_field("people", "city", "place")?;
        changes.add_index("people", "both", true, &[by("who"), by("age")])?;
        changes.rename_index("people", "city", "place")?;
        changes.rename_table("cities", "places")?;
        changes.rename_table("people", "persons")
    })
    .unwrap();
    db.check().unwrap();
    let tables = all(&mut db);
    assert_eq!(tables.keys().collect::<Vec<_>>(), ["persons", "places"]);
    let rows = &tables["persons"].1;
    let who: Vec<_> = rows.iter().map(|row| row["who"].clone()).collect();
    assert_eq!(who, [text("Anna"), text("ànna"), text("Biel")]);
    assert!(
        rows.iter()
            .all(|row| row["age"] == Value::Unsigned(7) && row["since"] == Value::Int(0))
    );
    db.read(|view| {
        let schema = view.schema("persons")?;
        let (_, reference) = schema.references().next().unwrap();
        assert_eq!(reference.table, "places");
        assert!(
            schema
                .fields()
                .any(|field| field.name == "since" && field.is_time)
        );
        Ok(())
    })
    .unwrap();

    // The index goes with its only field, and the records keep the others.
    db.change(|changes| changes.drop_field("persons", "place"))
        .unwrap();
    db.check().unwrap();
    let (json, rows) = all(&mut db).remove("persons").unwrap();
    assert!(!json.contains(r#""Name":"place","Parts""#) && !rows[0].contains_key("place"));
    db.change(|changes| changes.clear_table("places")).unwrap();
    db.change(|changes| changes.drop_table("places")).unwrap();
    db.change(|changes| changes.clear_table("persons")).unwrap();
    db.check().unwrap();
    // The numbers go on.
    let row = vec![
        Value::Int(0),
        text("New"),
        Value::Unsigned(1),
        Value::Int(1),
    ];
    db.change(|changes| changes.save_row("persons", None, row))
        .unwrap();
    assert_eq!(all(&mut db)["persons"].1[0]["id"], Value::Int(4));
    db.change(|changes| changes.drop_table("persons")).unwrap();
    db.check().unwrap();
    assert!(all(&mut db).is_empty());
    // And there is a table with the same name as one that is gone, in the same transaction.
    db.change(|changes| {
        changes.create_table(
            "a",
            vec![Field::new("x", Kind::Bool), Field::new("y", Kind::Bytes)],
        )?;
        changes.drop_table("a")?;
        changes.create_table("a", vec![serial()])?;
        changes.rename_table("a", "b")?;
        changes.create_table("a", vec![serial()])
    })
    .unwrap();
    db.check().unwrap();
    assert_eq!(all(&mut db).len(), 2);
}

#[test]
fn what_cannot_be_is_refused() {
    let mut db = open();
    let before = all(&mut db);
    let mut refuse =
        |error: Result<(), Error>, f: &dyn Fn(&mut super::db::Changes) -> Result<(), Error>| {
            assert_eq!(db.change(|changes| f(changes)), error);
            assert!(all(&mut db) == before, "nothing has changed");
        };
    refuse(wrong("there is already a table \"people\""), &|changes| {
        changes.create_table("people", vec![serial()])
    });
    refuse(wrong("there is already a table \"people\""), &|changes| {
        changes.rename_table("cities", "people")
    });
    refuse(wrong("wrong name: \"\""), &|changes| {
        changes.rename_table("cities", "")
    });
    refuse(
        wrong("there is no field with the mark \"key\""),
        &|changes| changes.create_table("new", vec![]),
    );
    refuse(Err(Error::NoTable("none".into())), &|changes| {
        changes.drop_table("none")
    });
    refuse(
        wrong("the field \"city\" of \"people\" refers to it"),
        &|changes| changes.drop_table("cities"),
    );
    refuse(Err(Error::InUse("people.city".into())), &|changes| {
        changes.clear_table("cities")
    });
    refuse(wrong("there are two fields \"name\""), &|changes| {
        changes.rename_field("people", "city", "name")
    });
    refuse(wrong("there is no field \"none\""), &|changes| {
        changes.drop_field("people", "none")
    });
    refuse(wrong("\"id\" is in the key of the table"), &|changes| {
        changes.drop_field("people", "id")
    });
    refuse(wrong("there are two fields \"name\""), &|changes| {
        changes.add_field("people", nullable("name", Kind::Int), Value::Null)
    });
    refuse(Err(Error::WrongType("new".into())), &|changes| {
        changes.add_field("people", nullable("new", Kind::Int), text("x"))
    });
    refuse(
        wrong("the field \"name\" cannot be of this type"),
        &|changes| changes.set_time("people", "name", true),
    );
    refuse(wrong("the index needs some field"), &|changes| {
        changes.add_index("people", "new", false, &[])
    });
    refuse(wrong("there are two indexes \"city\""), &|changes| {
        changes.add_index("people", "city", false, &[by("name")])
    });
    refuse(Err(Error::Duplicate("people.city".into())), &|changes| {
        changes.add_index("people", "new", true, &[by("city")])
    });
    refuse(Err(Error::NoIndex("none".into())), &|changes| {
        changes.drop_index("people", "none")
    });
    let needs = "the field \"city\" refers to another table: it needs an index";
    refuse(wrong(needs), &|changes| {
        changes.drop_index("people", "city")
    });
    refuse(Err(Error::NoReference("people.name".into())), &|changes| {
        changes
            .set_reference("people", "name", to("cities"))
            .map(drop)
    });
    refuse(
        wrong("the key of \"people\" is not like the field \"city\""),
        &|changes| {
            changes
                .set_reference("people", "city", to("people"))
                .map(drop)
        },
    );
    refuse(
        wrong("the index \"both\" has \"name\": remove it first"),
        &|changes| {
            changes.add_index("people", "both", false, &[by("name"), by("city")])?;
            changes.drop_field("people", "name")
        },
    );
    db.check().unwrap();

    // Without anything in the field, there is nothing to keep the other table.
    db.change(|changes| {
        changes.clear_table("people")?;
        changes.save_row("people", None, vec![Value::Int(0), text("x"), Value::Null])?;
        changes.clear_table("cities")
    })
    .unwrap();
    db.change(|changes| changes.set_reference("people", "city", None))
        .unwrap();
    db.change(|changes| changes.drop_table("cities")).unwrap();
    db.check().unwrap();
}

/// What the records are like after each change is known from what they were like before.
#[test]
fn any_changes_leave_it_right() {
    let mut random = Random(2027);
    let (mut done, mut refused) = (0, 0);
    for round in 0..12 {
        file::content(PATH).borrow_mut().bytes.clear();
        let mut db = open();
        for step in 0..120 {
            let mut expected = all(&mut db);
            let before = expected.clone();
            let tables: Vec<_> = expected.keys().cloned().collect();
            let mut name = |kind: &str| format!("{kind}{}", random.below(6));
            let (new_table, new_field, new_index) = (name("t"), name("f"), name("i"));
            let table = match tables.len() {
                0 => "none".into(),
                count => tables[random.below(count)].clone(),
            };
            let schema = db.read(|view| view.schema(&table)).ok();
            let fields: Vec<_> = schema
                .iter()
                .flat_map(|schema| schema.fields().cloned())
                .collect();
            let indexes: Vec<_> = schema
                .iter()
                .flat_map(|schema| &schema.definition.indexes)
                .map(|index| index.name.clone())
                .collect();
            let field = match fields.len() {
                0 => Field::new("none", Kind::Int),
                count => fields[random.below(count)].clone(),
            };
            let index = match indexes.len() {
                0 => "none".into(),
                count => indexes[random.below(count)].clone(),
            };
            let kind = [
                Kind::Int,
                Kind::Unsigned,
                Kind::Float,
                Kind::Text,
                Kind::Bytes,
                Kind::Bool,
            ][random.below(6)];
            let other = tables
                .get(random.below(tables.len() + 1))
                .cloned()
                .unwrap_or_default();
            let (flag, number) = (random.below(2) == 0, random.below(50));
            let parts: Vec<_> = (0..1 + random.below(3))
                .map(|_| IndexField {
                    name: fields
                        .get(random.below(fields.len().max(1)))
                        .map_or("none".into(), |field| field.name.clone()),
                    is_descending: random.below(2) == 0,
                    is_text: random.below(4) == 0,
                })
                .collect();
            let value = |field: &Field, number: usize| match field.kind {
                _ if field.is_nullable && number % 5 == 0 => Value::Null,
                Kind::Int => Value::Int(number as i64 - 9),
                Kind::Unsigned => Value::Unsigned(number as u64),
                Kind::Float => Value::Float(number as f64 / 2.0),
                Kind::Text => text(&"xÀy".repeat(number)),
                Kind::Bytes => Value::Bytes(vec![number as u8; number * 40]),
                Kind::Bool => Value::Bool(number % 2 == 0),
            };
            let what = match random.below(18) {
                2 if number >= 15 => 15,
                3 if number >= 25 => 15,
                what => what,
            };
            let result = db.change(|changes| {
                let rows = |expected: &mut BTreeMap<String, (String, Vec<Row>)>,
                            f: &mut dyn FnMut(&mut Row)| {
                    expected
                        .get_mut(&table)
                        .into_iter()
                        .flat_map(|(_, rows)| rows)
                        .for_each(f);
                };
                match what {
                    0 => {
                        changes.create_table(
                            &new_table,
                            vec![Field::new("k", kind), Field::new("l", Kind::Int)],
                        )?;
                        expected.insert(new_table.clone(), Default::default());
                    }
                    1 => {
                        changes.rename_table(&table, &new_table)?;
                        let content = expected.remove(&table).unwrap();
                        expected.insert(new_table.clone(), content);
                    }
                    2 => {
                        changes.drop_table(&table)?;
                        expected.remove(&table);
                    }
                    3 => {
                        changes.clear_table(&table)?;
                        expected.get_mut(&table).unwrap().1.clear();
                    }
                    4 | 5 => {
                        let mut field = Field::new(&new_field, kind);
                        field.is_nullable = flag;
                        let value = value(&field, number);
                        changes.add_field(&table, field, value.clone())?;
                        rows(&mut expected, &mut |row| {
                            drop(row.insert(new_field.clone(), value.clone()))
                        });
                    }
                    6 => {
                        changes.rename_field(&table, &field.name, &new_field)?;
                        rows(&mut expected, &mut |row| {
                            let value = row.remove(&field.name).unwrap();
                            row.insert(new_field.clone(), value);
                        });
                    }
                    7 => {
                        changes.drop_field(&table, &field.name)?;
                        rows(&mut expected, &mut |row| drop(row.remove(&field.name)));
                    }
                    8 => changes.set_time(&table, &field.name, flag)?,
                    9 | 10 => changes.add_index(&table, &new_index, number < 10, &parts)?,
                    11 => changes.rename_index(&table, &index, &new_index)?,
                    12 => changes.drop_index(&table, &index)?,
                    13 | 14 => {
                        let reference = (!other.is_empty()).then(|| Reference {
                            table: other.clone(),
                            is_cascade: flag,
                        });
                        changes.set_reference(&table, &field.name, reference)?;
                    }
                    // Several records at once, or none if one of them cannot be.
                    _ => {
                        for at in 0..number * 2 {
                            let row: Vec<_> = fields
                                .iter()
                                .enumerate()
                                .map(|(place, field)| match field.is_serial {
                                    true => Value::Int(0),
                                    false => value(field, (at * 7 + place * step + number) % 60),
                                })
                                .collect();
                            match changes.save_row(&table, None, row) {
                                Ok(_) | Err(Error::Duplicate(_) | Error::NoReference(_)) => {}
                                Err(error) => return Err(error),
                            }
                        }
                    }
                }
                Ok(())
            });
            db.check().unwrap_or_else(|error| {
                panic!("round {round}, step {step}, change {what}: {error}")
            });
            let after = all(&mut db);
            match result {
                Err(_) => {
                    refused += 1;
                    assert!(after == before, "change {what}");
                }
                Ok(()) if what < 15 => {
                    done += 1;
                    let rows = |tables: BTreeMap<String, (String, Vec<Row>)>| -> Vec<_> {
                        tables
                            .into_iter()
                            .map(|(name, (_, rows))| (name, rows))
                            .collect()
                    };
                    assert!(
                        rows(after) == rows(expected),
                        "round {round}, step {step}, change {what}"
                    );
                }
                Ok(()) => {}
            }
        }
    }
    println!("{done} changes, {refused} refused");
    assert!(done > 400 && refused > 200);
}
