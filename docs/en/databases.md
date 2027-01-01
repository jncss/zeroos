# Databases

[ZeroOS](../../README.md) · **English** · [Català](../ca/databases.md) · [Español](../es/databases.md)

For data that grows, or that has to be looked for, a program can have a database in a file. It is a part of the
library, and there is nothing to install or to start. Each table has the records of a struct:

    use programs::{db::{Database, Error}, record, time::Time};

    record! {
        #[derive(Clone, Debug)]
        pub struct Client in "clients" {
            pub id: i64 => key serial,
            pub name: String => index(text),
            pub city: Option<String> => index,
            pub email: String => unique,
            pub since: Time,
        }
    }

    let mut db = Database::open("shop.db")?;    // or creates it
    db.prepare::<Client>()?;                    // makes the table, or adapts it

In the folder of the program the database is only for it. In `/shared`, as in `/shared/shop.db`, several programs can
use the same one at once: while one of them changes something, the others wait, 10 seconds at most.

## The fields

They can be whole numbers, `f32`, `f64`, `bool`, `String`, `Vec<u8>` and `Time`. With `Option`, they can also have
nothing. After the `=>`, each one can have some marks:

| Mark                               | What it does                                                                     |
|------------------------------------|----------------------------------------------------------------------------------|
| `key`                              | The key, different in each record. If several fields have it, they are the key together |
| `serial`                           | If it is 0 when it is saved, it gets the next number                             |
| `index`                            | The records can be looked for, and sorted, by this field                         |
| `unique`                           | The same, and two records cannot have the same value                             |
| `references("clients")`            | It is the key of a record of that table, which cannot be removed while this one is there. It also needs `index` |
| `references("clients", cascade)`   | The same, but this one is removed with the other one                             |
| `was("phone")`                     | The name that the field had before, so that it keeps what it has                 |

With `index(text)`, capital letters and accents do not matter; with `index(descending)`, the largest go first. An
index of several fields has a name, the same in all of them, such as `index("city_name")`. A number, as in
`index("city_name", 2)`, puts them in another order than that of the struct.

When the struct changes, `prepare` adapts the table: it adds the fields and the indexes that are missing, and removes
the indexes that are no longer there. The new fields have 0, or nothing, in the records that there were. The fields that
are no longer in the struct are kept. The key and the types of the fields cannot change.

## Saving and looking for records

    db.insert(&mut anna)?;                      // if its id was 0, now it has its number
    let client: Option<Client> = db.get(7)?;
    db.update(&anna)?;                          // it must be there
    db.save(&mut anna)?;                        // whether it is there or not
    db.remove::<Client>(7)?;                    // false if it was not there

To look for several of them, `find` uses an index, or the key if there is no `by`. The records come in its order:

    let list = db.find::<Client>().by("city").equal("Girona").list()?;
    let count = db.find::<Client>().by("name").starts_with("an").count()?;
    let last = db.find::<Client>().reverse().first()?;
    db.find::<Client>().by("city").from("A").before("M").each(|client| println!("{client:?}"))?;
    let page = db.find::<Client>().by("name").after_record(&anna).limit(20).list()?;
    db.find::<Client>().filter(|client| client.email.is_empty()).remove()?;
    db.find::<Client>().by("city").equal("Vic").update(|client| client.city = None)?;

`equal`, `from`, `after`, `to` and `before` can have several values, for the keys and the indexes of several fields:
`equal(("Girona", "Anna"))`, or only the first ones. `filter` works with any field, but it reads all the other records:
in large tables, use an index first.

## Everything or nothing

By itself, each change is saved on the card before it returns. With `change`, several are saved at once:

    db.change(|changes| {
        changes.insert(&mut anna)?;
        changes.insert(&mut invoice)?;
        Ok(())
    })?;

If the power is cut, or the function returns an error, none of them is there: `Error::Cancelled` is for that. It is also
much faster than saving them one by one. In the same way, `read` lets a program read several things that nobody
can change meanwhile.

## Limits

A key can have 1024 bytes, and a record, 16 MiB. The file can have up to 4 GiB, and does not get smaller when records are
removed: their place is used again. A program with a database takes up some 300 KiB more.

## In the browser

The [administration page](administration.md) opens any database of the card: in "Files", press its name to see its records, look
for them and change them, and to change its tables. "New database" makes one. Programs look for the tables and the fields by
their names: if one is renamed or removed there, `prepare` makes it again, empty.

## On the computer

The files are those of [goisam](https://github.com/jncss/goisam), a database for Go programs. Its tool shows them,
checks them, and can recover what is left in a damaged one:

    make files GET=database/clients.db
    goisam show build/files/database/clients.db

Programs in Go for the board, made with [zeroos-go](https://github.com/jncss/zeroos-go), can use goisam too, and share a file in `/shared` with
those in Rust.

The `database` example saves some clients, and measures how long it takes.
