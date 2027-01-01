//! The tables of the databases, as the programs use them.

use super::{
    db::{Database, Error, Record, Value, json::Json, schema::Definition},
    db_tests::{Random, file},
    time::Time,
};
use crate::record;
use std::collections::BTreeMap;

const PATH: &str = "tables.db";

record! {
    /// With everything that a field can have.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Client in "clients" {
        pub id: i64 => key serial,
        pub name: String => index(text) index("city_name", text, 2),
        pub city: Option<String> => index("city_name", 1),
        /// Nobody else can have it.
        pub email: Option<String> => unique,
        pub zone: u8 => index(descending),
        pub score: f32,
        pub is_active: bool,
        pub photo: Vec<u8>,
        pub since: Time,
    }
}

record! {
    #[derive(Clone, Debug, PartialEq)]
    struct Invoice in "invoices" {
        year: u16 => key(descending),
        number: u32 => key,
        client: i64 => index references("clients"),
        r#type: String,
    }
}

record! {
    #[derive(Clone, Debug, PartialEq)]
    struct Line in "lines" {
        id: i64 => key serial,
        text: String,
        parent: Option<i64> => index references("lines", cascade),
        client: Option<i64> => index references("clients", cascade),
    }
}

fn client(name: &str, city: Option<&str>) -> Client {
    Client {
        id: 0,
        name: name.into(),
        city: city.map(String::from),
        email: None,
        zone: 1,
        score: 0.5,
        is_active: true,
        photo: vec![1, 0, 2],
        since: Time {
            unix_ms: 1_800_000_000_123,
        },
    }
}

fn open() -> Database {
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<Client>().unwrap();
    db.prepare::<Invoice>().unwrap();
    db.prepare::<Line>().unwrap();
    db
}

fn names(list: Vec<Client>) -> Vec<String> {
    list.into_iter().map(|client| client.name).collect()
}

#[test]
fn records_are_kept() {
    let mut db = open();
    let mut anna = client("Anna", Some("Vic"));
    db.insert(&mut anna).unwrap();
    assert_eq!(anna.id, 1);
    let mut db = open();
    assert_eq!(db.get(1).unwrap(), Some(anna.clone()));
    assert_eq!(db.get::<Client>(2_u8).unwrap(), None);
    assert_eq!(db.get::<Client>("1"), Err(Error::WrongType("id".into())));
    assert_eq!(
        db.insert(&mut anna),
        Err(Error::Duplicate("clients.id".into()))
    );

    anna.city = None;
    db.update(&anna).unwrap();
    assert_eq!(db.get(1).unwrap(), Some(anna.clone()));
    let missing = Client {
        id: 7,
        ..anna.clone()
    };
    assert_eq!(db.update(&missing), Err(Error::NotFound));
    let mut other = missing;
    db.save(&mut other).unwrap();
    other.name = "Biel".into();
    db.save(&mut other).unwrap();
    let mut new = client("Carla", None);
    db.save(&mut new).unwrap();
    // The numbers go on from the largest one, even if it is removed.
    assert_eq!(new.id, 8);
    assert!(db.remove::<Client>(8).unwrap());
    assert!(!db.remove::<Client>(8).unwrap());
    new.id = 0;
    db.insert(&mut new).unwrap();
    assert_eq!(new.id, 9);
    assert_eq!(names(db.find().list().unwrap()), ["Anna", "Biel", "Carla"]);

    let mut last = Client {
        id: i64::MAX,
        ..new
    };
    db.insert(&mut last).unwrap();
    last.id = 0;
    assert_eq!(db.insert(&mut last), Err(Error::SerialFull));
    assert_eq!(last.id, 0);
    db.check().unwrap();
}

#[test]
fn keys_can_have_several_fields() {
    let mut db = open();
    db.insert(&mut client("Anna", None)).unwrap();
    for (year, number) in [(2026, 2), (2027, 1), (2026, 1)] {
        let r#type = "normal".into();
        db.insert(&mut Invoice {
            year,
            number,
            client: 1,
            r#type,
        })
        .unwrap();
    }
    let found = db.get::<Invoice>((2026, 2)).unwrap().unwrap();
    assert_eq!((found.year, found.number), (2026, 2));
    assert_eq!(
        db.get::<Invoice>(2026),
        Err(Error::WrongType("number".into()))
    );
    let too_many = db.get::<Invoice>((2026, 2, 3));
    assert!(matches!(too_many, Err(Error::WrongType(_))));
    let list = db.find::<Invoice>().list().unwrap();
    let list: Vec<_> = list.iter().map(|one| (one.year, one.number)).collect();
    assert_eq!(list, [(2027, 1), (2026, 1), (2026, 2)]);
    assert_eq!(db.find::<Invoice>().equal(2026).count().unwrap(), 2);
    // No number of this type can be negative.
    assert!(db.find::<Invoice>().equal(-1).count().is_err());
    let json = open_definition("invoices");
    assert!(json.contains("\"Name\":\"type\""), "{json}");
    db.check().unwrap();
}

fn open_definition(name: &str) -> String {
    use super::db::{
        pages::{Pages, Source},
        tree,
    };
    let mut pages = Pages::open(PATH, 0).unwrap();
    let reading = pages.read().unwrap();
    let definition = tree::get(&reading, reading.root(), name.as_bytes());
    String::from_utf8(definition.unwrap().unwrap()).unwrap()
}

#[test]
fn searches_follow_the_indexes() {
    let mut db = open();
    db.change(|changes| {
        for (name, city) in [
            ("Òscar", Some("Vic")),
            ("anna", Some("Olot")),
            ("Anna", Some("Vic")),
            ("Àngels", Some("Vic")),
            ("Biel", None),
            ("Annabel", Some("Olot")),
        ] {
            changes.insert(&mut client(name, city))?;
        }
        Ok(())
    })
    .unwrap();
    let mut find =
        |f: &dyn Fn(super::db::Query<Client, &mut Database>) -> Result<Vec<Client>, Error>| {
            names(f(db.find()).unwrap())
        };
    assert_eq!(
        find(&|all| all.by("name").list()),
        ["Àngels", "anna", "Anna", "Annabel", "Biel", "Òscar"]
    );
    assert_eq!(
        find(&|all| all.by("name").equal("ANNÀ").list()),
        ["anna", "Anna"]
    );
    assert_eq!(
        find(&|all| all.by("name").starts_with("ann").list()),
        ["anna", "Anna", "Annabel"]
    );
    assert_eq!(
        find(&|all| all.by("name").from("anna").before("biel").list()),
        ["anna", "Anna", "Annabel"]
    );
    assert_eq!(
        find(&|all| all.by("name").after("anna").to("biel").list()),
        ["Annabel", "Biel"]
    );
    assert_eq!(
        find(&|all| all.by("name").after("anna").reverse().list()),
        ["Òscar", "Biel", "Annabel"]
    );
    assert_eq!(
        find(&|all| all.by("name").to("anna").reverse().list()),
        ["Anna", "anna", "Àngels"]
    );
    assert_eq!(
        find(&|all| all.by("city_name").equal("Vic").list()),
        ["Àngels", "Anna", "Òscar"]
    );
    assert_eq!(
        find(&|all| all.by("city_name").equal(("Vic", "oscar")).list()),
        ["Òscar"]
    );
    assert_eq!(
        find(&|all| all.by("city_name").starts_with(("Vic", "an")).list()),
        ["Àngels", "Anna"]
    );
    assert_eq!(
        find(&|all| all.by("city_name").equal(None::<&str>).list()),
        ["Biel"]
    );
    assert_eq!(
        find(&|all| all.filter(|one| one.id > 2).filter(|one| one.id < 5).list()),
        ["Anna", "Àngels"]
    );
    assert_eq!(
        find(&|all| all.reverse().limit(2).list()),
        ["Annabel", "Biel"]
    );
    assert_eq!(find(&|all| all.limit(0).list()), [""; 0]);
    assert_eq!(find(&|all| all.from(3).to(4).list()), ["Anna", "Àngels"]);

    // By pages, in both directions, also from one that is no longer there.
    for is_reversed in [false, true] {
        let search = |db: &mut Database, last: Option<&Client>| {
            let mut all = db.find::<Client>().by("city_name").limit(2);
            if is_reversed {
                all = all.reverse();
            }
            if let Some(last) = last {
                all = all.after_record(last);
            }
            all.list().unwrap()
        };
        let mut seen = Vec::new();
        let mut page = search(&mut db, None);
        while let Some(last) = page.last().cloned() {
            seen.extend(names(page));
            page = search(&mut db, Some(&last));
        }
        let mut expected = ["Biel", "anna", "Annabel", "Àngels", "Anna", "Òscar"];
        if is_reversed {
            expected.reverse();
        }
        assert_eq!(seen, expected);
    }
    assert_eq!(db.find::<Client>().count().unwrap(), 6);
    assert_eq!(db.find::<Client>().limit(4).count().unwrap(), 4);
    assert_eq!(
        db.find::<Client>()
            .filter(|one| one.city.is_none())
            .count()
            .unwrap(),
        1
    );
    assert_eq!(
        db.find::<Client>()
            .by("name")
            .first()
            .unwrap()
            .unwrap()
            .name,
        "Àngels"
    );
    assert_eq!(
        db.find::<Client>().by("shoe").count(),
        Err(Error::NoIndex("shoe".into()))
    );
    assert!(
        db.find::<Client>()
            .by("zone")
            .starts_with("x")
            .count()
            .is_err()
    );

    let count = db
        .find::<Client>()
        .by("city_name")
        .equal("Olot")
        .update(|one| one.city = Some("Vic".into()));
    assert_eq!(count.unwrap(), 2);
    assert_eq!(
        db.find::<Client>()
            .by("city_name")
            .equal("Vic")
            .count()
            .unwrap(),
        5
    );
    let changed = db.find::<Client>().update(|one| one.id += 1);
    assert_eq!(changed, Err(Error::WrongType("id".into())));
    assert_eq!(
        db.find::<Client>()
            .by("name")
            .starts_with("an")
            .limit(3)
            .remove()
            .unwrap(),
        3
    );
    assert_eq!(
        names(db.find().list().unwrap()),
        ["Òscar", "Biel", "Annabel"]
    );
    db.check().unwrap();
}

#[test]
fn unique_values_do_not_repeat() {
    let mut db = open();
    let with_email = |email: Option<&str>| Client {
        email: email.map(String::from),
        ..client("Anna", None)
    };
    db.insert(&mut with_email(Some("a@example.com"))).unwrap();
    db.insert(&mut with_email(None)).unwrap();
    db.insert(&mut with_email(None)).unwrap(); // nothing can repeat
    let mut repeated = with_email(Some("a@example.com"));
    let error = Error::Duplicate("clients.email".into());
    assert_eq!(db.insert(&mut repeated), Err(error.clone()));
    assert_eq!(repeated.id, 0);
    repeated.id = 2;
    assert_eq!(db.update(&repeated), Err(error.clone()));
    repeated.id = 1;
    db.update(&repeated).unwrap();
    // An error of this kind does not undo the other changes, unless it is returned.
    db.change(|changes| {
        changes.insert(&mut with_email(Some("b@example.com")))?;
        assert_eq!(
            changes.insert(&mut with_email(Some("b@example.com"))),
            Err(Error::Duplicate("clients.email".into()))
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(db.find::<Client>().count().unwrap(), 4);
    let result: Result<(), _> = db.change(|changes| {
        changes.find::<Client>().remove()?;
        assert_eq!(changes.find::<Client>().count()?, 0);
        Err(Error::Cancelled)
    });
    assert_eq!(result, Err(Error::Cancelled));
    assert_eq!(db.find::<Client>().count().unwrap(), 4);
    db.check().unwrap();
}

#[test]
fn records_that_others_refer_to() {
    let mut db = open();
    for name in ["Anna", "Biel", "Carla"] {
        db.insert(&mut client(name, None)).unwrap();
    }
    let mut invoice = Invoice {
        year: 2027,
        number: 1,
        client: 9,
        r#type: String::new(),
    };
    assert_eq!(
        db.insert(&mut invoice),
        Err(Error::NoReference("invoices.client".into()))
    );
    invoice.client = 2;
    db.insert(&mut invoice).unwrap();
    let in_use = Error::InUse("invoices.client".into());
    assert_eq!(db.remove::<Client>(2), Err(in_use.clone()));
    assert_eq!(db.find::<Client>().remove(), Err(in_use));
    assert_eq!(db.find::<Client>().count().unwrap(), 3);

    let mut line = |parent, client| {
        let mut line = Line {
            id: 0,
            text: "x".into(),
            parent,
            client,
        };
        db.insert(&mut line).map(|_| line.id)
    };
    assert_eq!(line(None, Some(1)), Ok(1));
    assert_eq!(line(Some(1), None), Ok(2));
    assert_eq!(line(Some(2), Some(3)), Ok(3));
    assert_eq!(line(None, Some(3)), Ok(4));
    // One can refer to itself, but not to one that does not exist yet.
    assert_eq!(
        line(Some(6), None),
        Err(Error::NoReference("lines.parent".into()))
    );
    let mut itself = Line {
        id: 5,
        text: String::new(),
        parent: Some(5),
        client: None,
    };
    db.insert(&mut itself).unwrap();
    assert!(db.remove::<Client>(1).unwrap());
    let left = db.find::<Line>().list().unwrap();
    assert_eq!(left.iter().map(|line| line.id).collect::<Vec<_>>(), [4, 5]);
    assert!(db.remove::<Line>(5).unwrap());
    db.find::<Invoice>().remove().unwrap();
    assert_eq!(db.find::<Client>().remove().unwrap(), 2);
    assert_eq!(db.find::<Line>().count().unwrap(), 0);
    db.check().unwrap();
}

/// The same tables, as they were or as they will be.
mod versions {
    use super::*;

    record! {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Old in "things" {
            pub id: i64 => key serial,
            pub label: String => index,
            pub size: u32 => index,
            pub extra: String,
        }
    }

    record! {
        #[derive(Clone, Debug, PartialEq)]
        pub struct New in "things" {
            pub id: i64 => key serial,
            pub price: f64,
            pub name: String => unique was("label"),
            pub owner: Option<i64> => index references("things"),
            pub size: u32,
            pub bytes: Vec<u8>,
        }
    }

    record! {
        pub struct OtherKey in "things" { pub label: String => key }
    }

    record! {
        pub struct OtherType in "things" { pub id: i64 => key serial, pub size: String }
    }

    record! {
        pub struct NotSerial in "things" { pub id: i64 => key }
    }

    record! {
        pub struct SizeOnly in "things" { pub id: i64 => key serial, pub size: u32 => references("things") index }
    }
}

#[test]
fn tables_follow_their_structs() {
    use versions::*;
    let mut db = Database::open(PATH).unwrap();
    assert_eq!(
        db.find::<Old>().count(),
        Err(Error::NoTable("things".into()))
    );
    db.prepare::<Old>().unwrap();
    for (label, size) in [("a", 3), ("b", 2), ("b", 1)] {
        let mut old = Old {
            id: 0,
            label: label.into(),
            size,
            extra: "extra".into(),
        };
        db.insert(&mut old).unwrap();
    }
    let before = open_definition("things");
    // What does not go with the table changes nothing.
    assert_eq!(
        db.prepare::<New>(),
        Err(Error::Duplicate("things.name".into()))
    );
    for error in [
        db.prepare::<OtherKey>(),
        db.prepare::<OtherType>(),
        db.prepare::<NotSerial>(),
        db.prepare::<SizeOnly>(),
    ] {
        assert!(matches!(error, Err(Error::Definition(_))), "{error:?}");
    }
    assert_eq!(open_definition("things"), before);
    db.check().unwrap();

    db.find::<Old>()
        .from(3)
        .update(|old| old.label = "c".into())
        .unwrap();
    db.prepare::<New>().unwrap();
    let definition = open_definition("things");
    db.prepare::<New>().unwrap();
    assert_eq!(open_definition("things"), definition);
    db.check().unwrap();
    let list = db.find::<New>().by("name").reverse().list().unwrap();
    let expected = New {
        id: 3,
        price: 0.0,
        name: "c".into(),
        owner: None,
        size: 1,
        bytes: vec![],
    };
    assert_eq!(list[0], expected);
    assert_eq!(
        db.find::<New>().by("size").count(),
        Err(Error::NoIndex("size".into()))
    );
    // What the struct does not have stays, and is empty in the new ones.
    let mut new = New {
        id: 0,
        owner: Some(1),
        name: "d".into(),
        ..expected
    };
    db.insert(&mut new).unwrap();
    db.find::<New>().update(|one| one.price = 1.5).unwrap();
    db.check().unwrap();
    db.prepare::<Old>().unwrap();
    let extra: Vec<_> = db
        .find::<Old>()
        .list()
        .unwrap()
        .into_iter()
        .map(|old| (old.extra, old.label))
        .collect();
    // The old program does not know that its field has another name.
    let text = |text: &str| text.to_string();
    assert_eq!(
        extra,
        [
            (text("extra"), text("")),
            (text("extra"), text("")),
            (text("extra"), text("")),
            (text(""), text("")),
        ]
    );
    db.check().unwrap();
    db.prepare::<New>().unwrap();
    assert_eq!(db.get::<New>(4).unwrap().unwrap().name, "d");
    db.check().unwrap();
}

#[test]
fn definitions_are_those_of_goisam() {
    let text =
        r#" {"a" : [1, -2,null, true ,false, []], "b\n\u00e0\ud83d\ude00\"" : {"c":"\/<"} } "#;
    let json = Json::parse(text).unwrap();
    let mut written = String::new();
    json.write(&mut written);
    assert_eq!(
        written,
        r#"{"a":[1,-2,null,true,false,[]],"b\u000aà😀\"":{"c":"/<"}}"#
    );
    assert_eq!(Json::parse(&written), Some(json));
    for wrong in [
        "",
        "{",
        "[1",
        "[1,]",
        "{\"a\"}",
        "1.5",
        "\"",
        "\"\\u12\"",
        "\"\\ud800\"",
        "\"\\ud800\\u0041\"",
        "\"\\udc00\"",
        "[] 1",
        "\"\\u00é\"",
    ] {
        assert_eq!(Json::parse(wrong), None, "{wrong}");
    }
    assert_eq!(Json::parse(&"[".repeat(100_000)), None);

    let json = r#"{"Name":"x","Version":2,"Fields":[{"Name":"id","Kind":1,"Serial":true,"Added":1},{"Name":"old","Kind":4,"Nullable":true,"Added":1,"Dropped":2},{"Name":"new","Kind":4,"Default":"AAAAAgAAAGhp","Added":2},{"Name":"up","Kind":1,"Ref":"x","Cascade":true,"Added":1}],"Key":[{"Field":0}],"Root":3,"Indexes":[{"Name":"new","Unique":true,"Parts":[{"Field":2,"Desc":true,"Text":true}],"Root":4},{"Name":"up","Parts":[{"Field":3}],"Root":5}],"Serial":7}"#;
    let definition = Definition::from_json(json.as_bytes()).unwrap();
    assert_eq!(definition.to_json(), json);
    let schema = super::db::schema::Schema::new(definition);
    // Of version 1: id, old and up.
    let record = [
        &[1, 0, 2][..],
        &5_i64.to_le_bytes(),
        &9_i64.to_le_bytes(),
        &[0; 4],
    ]
    .concat();
    let row = schema.decode(&record).unwrap();
    assert_eq!(
        row,
        [Value::Int(5), Value::Text("hi".into()), Value::Int(9)]
    );
    // Of version 2, without the field that was dropped.
    let text = [&2_u32.to_le_bytes()[..], b"ho"].concat();
    let record = [
        &[2, 0, 0][..],
        &5_i64.to_le_bytes(),
        &9_i64.to_le_bytes(),
        &text,
    ]
    .concat();
    assert_eq!(schema.decode(&record).unwrap()[1], Value::Text("ho".into()));
    for (old, new) in [
        ("\"Version\":2", "\"Version\":1"),
        ("\"Version\":2", "\"Version\":65536"),
        ("\"Kind\":1,\"Serial\"", "\"Kind\":9,\"Serial\""),
        ("\"Field\":0", "\"Field\":1"),
        ("\"Field\":0", "\"Field\":9"),
        ("\"Field\":0", "\"Field\":-1"),
        ("\"Field\":3", "\"Field\":2"),
        ("\"Name\":\"new\",\"Kind\"", "\"Name\":\"id\",\"Kind\""),
        ("\"Name\":\"up\",\"Parts\"", "\"Name\":\"new\",\"Parts\""),
        ("AAAAAgAAAGhp", "AAAA"),
        ("AAAAAgAAAGhp", "!"),
        ("\"Root\":3", "\"Root\":\"3\""),
        ("\"Key\":[{\"Field\":0}]", "\"Key\":null"),
    ] {
        assert!(json.contains(old), "{old}");
        let wrong = json.replacen(old, new, 1);
        assert!(Definition::from_json(wrong.as_bytes()).is_err(), "{new}");
    }
}

record! {
    #[derive(Clone, Debug, PartialEq)]
    struct Customer in "clients" {
        id: i64 => key serial,
        name: String => index(text),
        city: Option<String> => index,
        notes: String,
    }
}

record! {
    #[derive(Clone, Debug, PartialEq)]
    struct Reading in "readings" {
        sensor: String => key(1),
        at: Time => key(2, descending),
        value: f64,
        good: bool,
        raw: Vec<u8>,
        client: i64 => index references("clients"),
    }
}

#[test]
fn a_database_of_goisam_is_used_as_it_is() {
    let original = include_bytes!("../db/goisam.db").to_vec();
    file::content(PATH).borrow_mut().bytes = original.clone();
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<Customer>().unwrap();
    db.prepare::<Reading>().unwrap();
    assert!(
        file::content(PATH).borrow().bytes == original,
        "nothing had to change"
    );
    db.check().unwrap();
    assert_eq!(
        db.find::<Customer>()
            .by("name")
            .equal("angels")
            .first()
            .unwrap()
            .unwrap()
            .id,
        1
    );
    let kitchen = db.find::<Reading>().equal("kitchen").list().unwrap();
    assert_eq!(kitchen.len(), 21);
    assert!(kitchen.is_sorted_by(|a, b| a.at > b.at));
    let last = &kitchen[0];
    assert_eq!(
        (last.at.unix_ms, last.value, &last.raw[..]),
        (1_800_000_000_000 + 40 * 60_000, 19.5, &[40, 0, 255][..])
    );
    assert_eq!(
        db.remove::<Customer>(1),
        Err(Error::InUse("readings.client".into()))
    );
    let mut new = Customer {
        id: 0,
        name: "Carla".into(),
        city: None,
        notes: String::new(),
    };
    db.insert(&mut new).unwrap();
    assert_eq!(new.id, 3);
    db.check().unwrap();
}

/// Random changes, compared with a map.
#[test]
fn tables_keep_what_a_map_keeps() {
    let mut random = Random(4_321);
    let mut db = open();
    let mut map: BTreeMap<i64, Client> = BTreeMap::new();
    for round in 0..150 {
        let mut new = map.clone();
        let is_kept = random.below(5) > 0;
        let result = db.change(|changes| {
            for _ in 0..random.below(60) {
                let id = 1 + random.below(400) as i64;
                let email = (random.below(3) == 0).then(|| format!("{}", random.below(50)));
                let mut one = Client {
                    id,
                    email: email.clone(),
                    zone: random.below(5) as u8,
                    photo: vec![7; random.below(300)],
                    ..client(
                        ["Anna", "ànna", "Biel"][random.below(3)],
                        [None, Some("Vic"), Some("Olot")][random.below(3)],
                    )
                };
                let is_taken = email.is_some()
                    && new
                        .values()
                        .any(|other| other.email == email && other.id != id);
                let duplicate = |field: &str| Err(Error::Duplicate(format!("clients.{field}")));
                match random.below(4) {
                    0 => assert_eq!(changes.remove::<Client>(id)?, new.remove(&id).is_some()),
                    1 => {
                        let result = changes.update(&one);
                        match new.contains_key(&id) {
                            false => assert_eq!(result, Err(Error::NotFound)),
                            true if is_taken => assert_eq!(result, duplicate("email")),
                            true => {
                                result?;
                                new.insert(id, one);
                            }
                        }
                    }
                    2 => {
                        let result = changes.insert(&mut one);
                        if new.contains_key(&id) {
                            assert_eq!(result, duplicate("id"));
                        } else if is_taken {
                            assert_eq!(result, duplicate("email"));
                        } else {
                            result?;
                            new.insert(id, one);
                        }
                    }
                    _ if is_taken => assert_eq!(changes.save(&mut one), duplicate("email")),
                    _ => {
                        changes.save(&mut one)?;
                        new.insert(id, one);
                    }
                }
            }
            match is_kept {
                true => Ok(()),
                false => Err(Error::Cancelled),
            }
        });
        assert_eq!(result.is_ok(), is_kept);
        if is_kept {
            map = new;
        }
        if round % 10 == 0 {
            db.check().unwrap();
        }
        let all: Vec<_> = map.values().cloned().collect();
        assert!(db.find::<Client>().list().unwrap() == all);
        // By zone, which is descending, with the limits at random.
        let (from, to) = (random.below(5) as u8, random.below(5) as u8);
        let mut expected: Vec<_> = all
            .iter()
            .filter(|one| one.zone <= from && one.zone > to)
            .cloned()
            .collect();
        expected.sort_by_key(|one| (u8::MAX - one.zone, one.id));
        let search = |db: &mut Database, is_reversed| {
            let mut search = db.find::<Client>().by("zone").from(from).before(to);
            if is_reversed {
                search = search.reverse();
            }
            search.list().unwrap()
        };
        assert!(search(&mut db, false) == expected);
        expected.reverse();
        assert!(search(&mut db, true) == expected);
    }
    db.check().unwrap();
}

#[test]
fn errors_halfway_undo_everything() {
    let mut db = open();
    db.insert(&mut client("Anna", None)).unwrap();
    let start = file::content(PATH).borrow().bytes.clone();
    for writes in 0.. {
        file::content(PATH).borrow_mut().bytes.clone_from(&start);
        let mut db = Database::open(PATH).unwrap();
        file::WRITES_LEFT.set(writes);
        let result = db.change(|changes| {
            changes.insert(&mut client("Biel", Some("Vic")))?;
            changes
                .find::<Client>()
                .equal(1)
                .update(|one| one.name = "Carla".into())
        });
        file::WRITES_LEFT.set(usize::MAX);
        let mut db = Database::open(PATH).unwrap();
        db.check().unwrap();
        let list = names(db.find().list().unwrap());
        if result.is_ok() {
            assert_eq!(list, ["Carla", "Biel"]);
            assert!(writes > 3);
            break;
        }
        assert_eq!(list, ["Anna"]);
    }
}

#[test]
fn damaged_tables_give_errors() {
    let mut db = open();
    for number in 0..30 {
        db.insert(&mut client(&format!("{number}"), Some("Vic")))
            .unwrap();
        db.insert(&mut Line {
            id: 0,
            text: "x".into(),
            parent: None,
            client: Some(1 + number),
        })
        .unwrap();
    }
    let original = file::content(PATH).borrow().bytes.clone();
    let mut random = Random(77);
    let mut wrong = 0;
    for _ in 0..3_000 {
        let mut bytes = original.clone();
        let page = 2 + random.below(bytes.len() / 4096 - 2);
        let content = &mut bytes[page * 4096..][..4096];
        if content[4] == 0 || content[4] > 3 {
            continue; // it is not in use
        }
        // Something in the cells, with a right checksum.
        let start = u32::from_le_bytes(content[8..12].try_into().unwrap()) as usize;
        for _ in 0..1 + random.below(4) {
            content[start + random.below(4088 - start)] = random.next() as u8;
        }
        let sum = super::db::checksum(&[&(page as u64).to_le_bytes(), &content[4..]]);
        content[..4].copy_from_slice(&sum.to_le_bytes());
        file::content(PATH).borrow_mut().bytes = bytes;
        let Ok(mut db) = Database::open(PATH) else {
            continue;
        };
        wrong += usize::from(db.check().is_err());
        let _ = db.prepare::<Client>();
        let _ = db.prepare::<versions::Old>();
        let _ = db
            .find::<Client>()
            .by("city_name")
            .equal("Vic")
            .update(|one| one.zone += 1);
        let _ = db.find::<Client>().remove();
        let _ = db.insert(&mut client("Anna", None));
    }
    assert!(wrong > 500, "{wrong}");
}

#[test]
fn what_is_too_large_is_refused() {
    let mut db = open();
    let mut long = client(&"a".repeat(2_000), None);
    assert_eq!(db.insert(&mut long), Err(Error::KeyTooLarge));
    long.name.truncate(900);
    long.photo = vec![3; 300_000];
    db.insert(&mut long).unwrap();
    assert!(db.get(1).unwrap() == Some(long.clone()));
    long.photo = vec![3; 16 << 20];
    assert_eq!(db.update(&long), Err(Error::ValueTooLarge));
    assert_eq!(
        db.find::<Client>()
            .by("name")
            .starts_with("a".repeat(900))
            .count()
            .unwrap(),
        1
    );
    assert_eq!(
        db.find::<Client>()
            .by("name")
            .equal("a".repeat(2_000))
            .count()
            .unwrap(),
        0
    );
    db.check().unwrap();
    assert_eq!(Client::TABLE, "clients");
}

/// Things that are less usual.
mod unusual {
    use super::*;

    record! {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Ticket in "tickets" {
            pub code: String => key,
            pub number: i64 => serial,
            pub place: Option<u8> => index(descending),
            pub text: String => index(text),
        }
    }

    record! {
        pub struct Employee in "employees" {
            pub id: i64 => key,
            /// Those that are in charge cannot be removed by themselves.
            pub chief: Option<i64> => index references("employees"),
            pub office: Option<i64> => index references("employees", cascade),
        }
    }

    record! {
        #[derive(Debug)]
        pub struct Before in "late" { pub id: i64 => key serial, pub other: i64 => index, pub old: Option<i64> }
    }

    record! {
        #[derive(Debug)]
        pub struct Later in "late" {
            pub id: i64 => key serial,
            pub other: i64 => index references("late"),
            pub new: Option<i64> => was("old"),
        }
    }

    record! {
        pub struct OldBack in "late" {
            pub id: i64 => key serial,
            pub other: i64 => index references("late"),
            pub old: Option<i64> => index references("late"),
        }
    }

    record! {
        pub struct OnlyText in "text" {
            pub id: String => key,
            pub other: Option<String> => index(text) references("text"),
        }
    }
}

#[test]
fn numbers_outside_of_the_key() {
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<unusual::Ticket>().unwrap();
    let ticket = |code: &str, place| unusual::Ticket {
        code: code.into(),
        number: 0,
        place,
        text: "a".repeat(900),
    };
    let mut one = ticket("one", Some(3));
    db.save(&mut one).unwrap();
    db.insert(&mut ticket("two", None)).unwrap();
    // It keeps its number.
    let mut again = ticket("one", Some(4));
    db.save(&mut again).unwrap();
    assert_eq!((one.number, again.number), (1, 1));
    db.update(&ticket("two", None)).unwrap();
    assert_eq!(db.get::<unusual::Ticket>("two").unwrap().unwrap().number, 2);
    // In descending order, what is empty goes last, and nothing goes after it.
    fn places(search: super::db::Query<unusual::Ticket, &mut Database>) -> Vec<Option<u8>> {
        let list = search.by("place").list().unwrap();
        list.into_iter().map(|ticket| ticket.place).collect()
    }
    assert_eq!(places(db.find()), [Some(4), None]);
    assert_eq!(places(db.find().after(4)), [None]);
    assert_eq!(places(db.find().after(None::<u8>)), []);
    assert_eq!(places(db.find().to(None::<u8>)), [Some(4), None]);
    // The limits still count after a record.
    assert_eq!(
        places(db.find().from(None::<u8>).after_record(&again)),
        [None]
    );
    let first = ticket("", Some(9));
    assert_eq!(
        places(db.find().from(None::<u8>).after_record(&first)),
        [None]
    );
    assert_eq!(
        places(db.find().to(4).reverse().after_record(&ticket("two", None))),
        [Some(4)]
    );
    db.check().unwrap();
}

#[test]
fn removing_all_that_refer_to_each_other() {
    use unusual::Employee;
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<Employee>().unwrap();
    for (id, chief, office) in [
        (1, None, None),
        (2, Some(1), None),
        (3, Some(2), Some(1)),
        (4, None, Some(3)),
    ] {
        db.insert(&mut Employee { id, chief, office }).unwrap();
    }
    let in_use = Error::InUse("employees.chief".into());
    assert_eq!(db.remove::<Employee>(1), Err(in_use.clone()));
    assert_eq!(db.remove::<Employee>(2), Err(in_use));
    assert_eq!(db.find::<Employee>().to(2).remove().unwrap(), 2);
    assert_eq!(db.find::<Employee>().count().unwrap(), 0);
    db.check().unwrap();
}

#[test]
fn references_can_be_added_later() {
    use unusual::*;
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<Before>().unwrap();
    db.insert(&mut Before {
        id: 0,
        other: 1,
        old: Some(5),
    })
    .unwrap();
    db.insert(&mut Before {
        id: 0,
        other: 7,
        old: None,
    })
    .unwrap();
    assert_eq!(
        db.prepare::<Later>(),
        Err(Error::NoReference("late.other".into()))
    );
    let error = "the field \"other\" refers to another table: it needs an index";
    assert_eq!(
        db.prepare::<OnlyText>(),
        Err(Error::Definition(error.into()))
    );
    db.find::<Before>()
        .equal(2)
        .update(|one| one.other = 1)
        .unwrap();
    db.prepare::<Later>().unwrap();
    assert_eq!(db.get::<Later>(1).unwrap().unwrap().new, Some(5));
    assert_eq!(
        db.remove::<Later>(1),
        Err(Error::InUse("late.other".into()))
    );
    // An older program puts its field back, and it refers to another record.
    db.prepare::<OldBack>().unwrap();
    db.find::<OldBack>()
        .equal(1)
        .update(|one| one.old = Some(2))
        .unwrap();
    assert_eq!(db.remove::<Later>(2), Err(Error::InUse("late.old".into())));
    db.prepare::<Later>().unwrap();
    assert!(db.remove::<Later>(2).unwrap());
    db.check().unwrap();
}

#[test]
fn large_indexes_are_made_in_parts() {
    record! {
        struct Plain in "large" { id: u32 => key, text: String }
    }
    record! {
        struct Indexed in "large" { id: u32 => key, text: String => unique }
    }
    let mut db = Database::open(PATH).unwrap();
    db.prepare::<Plain>().unwrap();
    db.change(|changes| {
        for id in 0..4_000 {
            // Not in order.
            let text = format!("{:08}{}", id * 7_919 % 4_001, "x".repeat(600));
            changes.insert(&mut Plain { id, text })?;
        }
        Ok(())
    })
    .unwrap();
    db.prepare::<Indexed>().unwrap();
    db.check().unwrap();
    let list = db.find::<Indexed>().by("text").list().unwrap();
    assert!(list.len() == 4_000 && list.is_sorted_by(|a, b| a.text < b.text));
}

#[test]
fn failures_halfway_are_not_saved() {
    use super::db::{
        pages::{Pages, Source},
        tree,
    };
    let mut db = open();
    db.insert(&mut client("Anna", None)).unwrap();
    // Without its entry in the last index, the record cannot be removed whole.
    let definition = Definition::from_json(open_definition("clients").as_bytes()).unwrap();
    let mut pages = Pages::open(PATH, 0).unwrap();
    let mut writing = pages.write().unwrap();
    let root = writing.root();
    tree::clear(&mut writing, &mut { definition.indexes[3].root }).unwrap();
    let empty = Definition {
        indexes: definition
            .indexes
            .iter()
            .cloned()
            .map(|mut index| {
                index.root *= u64::from(index.name != "zone");
                index
            })
            .collect(),
        ..definition
    };
    let mut root = root;
    tree::put(
        &mut writing,
        &mut root,
        b"clients",
        empty.to_json().as_bytes(),
    )
    .unwrap();
    writing.set_root(root);
    writing.commit().unwrap();
    assert!(db.check().is_err());
    let before = file::content(PATH).borrow().bytes.clone();
    let result = db.change(|changes| {
        assert!(matches!(
            changes.remove::<Client>(1),
            Err(Error::Corrupt(_))
        ));
        Ok(())
    });
    assert_eq!(result, Err(Error::Broken));
    assert!(file::content(PATH).borrow().bytes == before);
}
