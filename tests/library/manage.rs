//! The databases, as the administration page uses them: without the structs of their tables.

use super::{
    db::{
        Database, Error, Value, View, checksum,
        manage::{Order, Search, Test, simplified},
        structure::IndexField,
    },
    db_tests::{Random, file},
    time::Time,
};
use crate::record;

const PATH: &str = "manage.db";
const PAGE: usize = 4096;

record! {
    #[derive(Clone, Debug, PartialEq)]
    struct Shop in "shops" {
        id: i64 => key serial,
        name: String,
    }
}

record! {
    #[derive(Clone, Debug, PartialEq)]
    struct Sale in "sales" {
        place: String => key(descending),
        number: u32 => key,
        name: String => index(text),
        amount: Option<f64> => index(descending) index("amount_name", 1),
        r#type: Option<String> => index("amount_name", text, 2),
        shop: Option<i64> => index references("shops", cascade),
        since: Time,
    }
}

const NAMES: [&str; 6] = ["", "Anna", "ànna", "ANNA B", "Biel", "b"];

fn sale(random: &mut Random) -> Sale {
    Sale {
        place: ["a", "b", "c", ""][random.below(4)].into(),
        number: random.below(200) as u32,
        name: NAMES[random.below(6)].into(),
        amount: [None, Some(-1.5), Some(0.0), Some(7.25)][random.below(4)],
        r#type: [None, Some("x".into()), Some("Y".into())][random.below(3)].clone(),
        shop: [None, Some(1), Some(2)][random.below(3)],
        since: Time { unix_ms: 1_000 },
    }
}

/// A database with two shops and some sales.
fn open(random: &mut Random) -> Database {
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<Shop>().unwrap();
    db.prepare::<Sale>().unwrap();
    db.change(|changes| {
        for name in ["one", "two"] {
            let name = name.into();
            changes.insert(&mut Shop { id: 0, name })?;
        }
        for _ in 0..500 {
            changes.save(&mut sale(random))?;
        }
        Ok(())
    })
    .unwrap();
    db
}

fn key_only() -> Search {
    Search {
        order: Order::Key,
        is_reversed: false,
        tests: Vec::new(),
    }
}

/// What a search gives, asked for in pieces as the page does: the key and the values of each record.
fn all(view: &View, search: &Search, piece: usize) -> Vec<(Vec<u8>, Vec<Value>)> {
    let mut list = Vec::new();
    let mut after: Option<Vec<u8>> = None;
    loop {
        let mut left = piece;
        let mut last = None;
        let result = view.search("sales", search, after.as_deref(), &mut |found| {
            assert_eq!(found.is_right()?, found.read()?.is_some());
            if let Some(row) = found.read()? {
                list.push((found.key.to_vec(), row));
            }
            last = Some(found.position.to_vec());
            left -= 1;
            Ok(left > 0)
        });
        result.unwrap();
        match last {
            Some(last) if left == 0 => after = Some(last),
            _ => return list,
        }
    }
}

type Rule = Box<dyn Fn(&Sale) -> bool>;

fn condition(random: &mut Random) -> ((usize, Test), Rule) {
    let text = |text: &str| Value::Text(text.into());
    let amount = [-1.5, 0.0, 7.25, 3.0][random.below(4)];
    let name = NAMES[random.below(6)];
    let start = ["an", "ÀNN", "b", "na"][random.below(4)];
    let simple = simplified(start);
    match random.below(12) {
        0 => (
            (0, Test::Compared(text("b"), Test::EQUAL)),
            Box::new(|sale| sale.place == "b"),
        ),
        1 => (
            (1, Test::Compared(Value::Unsigned(100), Test::LESS)),
            Box::new(|sale| sale.number < 100),
        ),
        2 => (
            (1, Test::Compared(Value::Unsigned(50), Test::FROM)),
            Box::new(|sale| sale.number >= 50),
        ),
        3 => (
            (2, Test::Compared(text(name), Test::EQUAL)),
            Box::new(move |sale| sale.name == name),
        ),
        4 => (
            (2, Test::Different(text(name))),
            Box::new(move |sale| sale.name != name),
        ),
        5 => (
            (2, Test::Contains(simple.clone())),
            Box::new(move |sale| simplified(&sale.name).contains(&simple)),
        ),
        6 => (
            (2, Test::StartsWith(simple.clone())),
            Box::new(move |sale| simplified(&sale.name).starts_with(&simple)),
        ),
        7 => (
            (3, Test::Compared(Value::Float(amount), Test::EQUAL)),
            Box::new(move |sale| sale.amount == Some(amount)),
        ),
        8 => (
            (3, Test::Compared(Value::Float(amount), Test::UP_TO)),
            Box::new(move |sale| sale.amount.is_some_and(|other| other <= amount)),
        ),
        9 => (
            (3, Test::Different(Value::Float(amount))),
            Box::new(move |sale| sale.amount != Some(amount)),
        ),
        10 => ((4, Test::Null), Box::new(|sale| sale.r#type.is_none())),
        _ => ((5, Test::NotNull), Box::new(|sale| sale.shop.is_some())),
    }
}

#[test]
fn searches_find_what_they_should() {
    let mut random = Random(77);
    let mut db = open(&mut random);
    let sales = db.find::<Sale>().list().unwrap();
    db.read(|view| {
        for _ in 0..400 {
            let (mut tests, mut rules) = (Vec::new(), Vec::new());
            for _ in 0..random.below(4) {
                let (test, rule) = condition(&mut random);
                tests.push(test);
                rules.push(rule);
            }
            let indexes = ["name", "amount", "amount_name", "shop"];
            let order = match random.below(6) {
                0 => Order::Key,
                1 => Order::Any,
                other => Order::Index(indexes[other - 2].into()),
            };
            let mut search = Search {
                order,
                is_reversed: false,
                tests,
            };
            let found = all(view, &search, 1 + random.below(60));
            let fits = |sale: &&Sale| rules.iter().all(|rule| rule(sale));
            assert_eq!(found.len(), sales.iter().filter(fits).count());
            let mut keys: Vec<_> = found.iter().map(|(key, _)| key.clone()).collect();
            search.is_reversed = true;
            let mut reversed = all(view, &search, 1 + random.below(60));
            reversed.reverse();
            assert!(found == reversed, "both ways give the same");
            keys.sort();
            keys.dedup();
            assert_eq!(keys.len(), found.len(), "none of them comes twice");
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_best_index_is_chosen() {
    let mut db = open(&mut Random(5));
    let equal = |place, value| (place, Test::Compared(value, Test::EQUAL));
    let text = |text: &str| Value::Text(text.into());
    db.read(|view| {
        let order = |tests| {
            let order = Order::Any;
            let search = Search {
                order,
                is_reversed: false,
                tests,
            };
            view.order_of("sales", &search)
        };
        assert_eq!(order(vec![])?, None);
        assert_eq!(order(vec![(2, Test::NotNull)])?, None);
        let at = order(vec![equal(2, text("b"))])?.unwrap();
        let schema = view.schema("sales")?;
        assert_eq!(schema.definition.indexes[at].name, "name");
        let both = vec![equal(4, text("x")), equal(3, Value::Float(0.0))];
        let at = order(both)?.unwrap();
        assert_eq!(schema.definition.indexes[at].name, "amount_name");
        // The key is as good, and does not need anything else to be read.
        assert_eq!(order(vec![equal(0, text("a")), equal(2, text("b"))])?, None);
        let mut search = key_only();
        search.order = Order::Index("other".into());
        let missing = view.order_of("sales", &search);
        assert_eq!(missing, Err(Error::NoIndex("other".into())));
        assert_eq!(
            view.schema("other").err(),
            Some(Error::NoTable("other".into()))
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn records_are_changed_without_their_struct() {
    let mut random = Random(9);
    let mut db = open(&mut random);
    let before = db.find::<Sale>().count().unwrap();
    let (key, mut row) = db
        .read(|view| Ok(all(view, &key_only(), 50)[3].clone()))
        .unwrap();
    row[2] = Value::Text("Changed".into());
    row[4] = Value::Null;
    let same = db.change(|changes| changes.save_row("sales", Some(&key), row.clone()));
    assert_eq!(same.unwrap(), key);
    let read = db.read(|view| view.record("sales", &key)).unwrap();
    assert_eq!(read.unwrap().1, row);
    assert_eq!(db.find::<Sale>().by("name").equal("changed").count(), Ok(1));
    db.check().unwrap();

    // The key cannot change, and what is wrong is refused without leaving anything done.
    let mut change = |key: Option<&[u8]>, place: usize, value: Value| {
        let mut row = row.clone();
        row[place] = value;
        db.change(|changes| changes.save_row("sales", key, row))
    };
    let wrong = |field: &str| Err(Error::WrongType(field.into()));
    assert_eq!(
        change(Some(&key), 1, Value::Unsigned(7_000)),
        wrong("place")
    );
    assert_eq!(change(Some(&key), 3, Value::Int(1)), wrong("amount"));
    assert_eq!(change(Some(&key), 2, Value::Null), wrong("name"));
    let missing = Err(Error::NoReference("sales.shop".into()));
    assert_eq!(change(Some(&key), 5, Value::Int(9)), missing);
    let taken = Err(Error::Duplicate("sales.place+number".into()));
    assert_eq!(change(None, 2, Value::Text("New".into())), taken);
    let new = change(None, 1, Value::Unsigned(7_000)).unwrap();
    assert_ne!(new, key);
    assert_eq!(db.find::<Sale>().count(), Ok(before + 1));

    let remove = |db: &mut Database| db.change(|changes| changes.remove_row("sales", &new));
    assert_eq!(remove(&mut db), Ok(()));
    assert_eq!(remove(&mut db), Err(Error::NotFound));
    let update = db.change(|changes| {
        let mut row = row.clone();
        row[1] = Value::Unsigned(7_000);
        changes.save_row("sales", Some(&new), row)
    });
    assert_eq!(update, Err(Error::NotFound));
    db.check().unwrap();
}

#[test]
fn the_serial_field_gets_its_number_and_references_are_known() {
    let mut db = open(&mut Random(3));
    let shop = |id, name: &str| vec![Value::Int(id), Value::Text(name.into())];
    let key = db.change(|changes| changes.save_row("shops", None, shop(0, "three")));
    let key = key.unwrap();
    assert_eq!(db.get::<Shop>(3).unwrap().unwrap().name, "three");
    db.read(|view| {
        let references = view.references_to("shops")?;
        let [(schema, place, reference)] = &references[..] else {
            panic!("there is one reference");
        };
        assert_eq!((&schema.definition.name[..], *place), ("sales", 5));
        assert!(reference.is_cascade);
        assert!(view.references_to("sales")?.is_empty());
        Ok(())
    })
    .unwrap();
    let of_one = db.find::<Sale>().by("shop").equal(1_i64).count().unwrap();
    let before = db.find::<Sale>().count().unwrap();
    assert!(of_one > 0);
    let mut first = None;
    db.read(|view| {
        view.search("shops", &key_only(), None, &mut |found| {
            first = Some(found.key.to_vec());
            Ok(false)
        })
    })
    .unwrap();
    db.change(|changes| {
        let first = first.unwrap();
        assert_eq!(changes.view().count_cascade("shops", &key), Ok(1));
        assert_eq!(
            changes.view().count_cascade("shops", &first),
            Ok(1 + of_one)
        );
        changes.remove_row("shops", &key)?;
        changes.remove_row("shops", &first)
    })
    .unwrap();
    assert_eq!(db.find::<Sale>().count(), Ok(before - of_one));
    db.check().unwrap();
}

/// Whatever is wrong with a file, it gives an error: this also runs inside the kernel, where a panic would stop
/// the board.
#[test]
fn damaged_files_do_not_stop_it() {
    let mut random = Random(123);
    drop(open(&mut random));
    let original = file::content(PATH).borrow().bytes.clone();
    for _ in 0..3_000 {
        let mut bytes = original.clone();
        for _ in 0..1 + random.below(4) {
            let at = match random.below(3) {
                0 => random.below(300),
                1 => PAGE * random.below(original.len() / PAGE) + random.below(40),
                _ => random.below(bytes.len()),
            };
            bytes[at] = random.below(256) as u8;
            // As if it had been written like this: otherwise, hardly anything would get past the checksums.
            let id = (at / PAGE) as u64;
            if id >= 2 && random.below(4) > 0 {
                let page = &mut bytes[at / PAGE * PAGE..][..PAGE];
                let sum = checksum(&[&id.to_le_bytes(), &page[4..]]);
                page[..4].copy_from_slice(&sum.to_le_bytes());
            }
        }
        if random.below(10) == 0 {
            bytes.truncate(random.below(original.len()));
            bytes.push(1); // an empty one would be a new database
        }
        file::content(PATH).borrow_mut().bytes = bytes;
        let Ok(mut db) = Database::open(PATH) else {
            continue;
        };
        let _ = db.read(|view| {
            for schema in view.schemas()? {
                let table = &schema.definition.name;
                view.search(table, &key_only(), None, &mut |found| found.is_right())?;
                view.references_to(table)?;
            }
            Ok(())
        });
        let _ = db.change(|changes| {
            let row = vec![Value::Int(0), Value::Text("new".into())];
            let key = changes.save_row("shops", None, row)?;
            changes.remove_row("shops", &key)
        });
        let _ = match random.below(7) {
            0 => db.change(|changes| changes.drop_table("sales")),
            1 => db.change(|changes| changes.clear_table("shops")),
            2 => db.change(|changes| changes.rename_table("shops", "other")),
            3 => db.change(|changes| changes.drop_field("sales", "shop")),
            4 => db.change(|changes| changes.rename_field("sales", "name", "who")),
            5 => db.change(|changes| changes.drop_index("sales", "amount_name")),
            _ => {
                let field = IndexField {
                    name: "since".into(),
                    is_descending: false,
                    is_text: false,
                };
                db.change(|changes| changes.add_index("sales", "since", false, &[field]))
            }
        };
    }
}
