//! Clients in a database: saves some of them, looks for them, and measures how long it takes.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{
    db::{Database, Error},
    println, record, uptime_ms,
};

programs::program!(main);

record! {
    /// A record of the table "clients".
    struct Client in "clients" {
        /// If it is 0, it gets the next number.
        id: i64 => key serial,
        /// They can be looked for without minding capital letters or accents.
        name: String => index(text),
        city: Option<String> => index,
        visits: u32,
    }
}

const NAMES: [&str; 5] = ["Àngels", "Biel", "Carla", "Òscar", "Zoe"];
const CITIES: [&str; 3] = ["Girona", "Olot", "Vic"];

fn main() -> Result<(), Error> {
    // It is created the first time, in the folder of this program, /data/database. Several programs can use the
    // same one if it is in /shared.
    let mut db = Database::open("clients.db")?;
    // Makes the table, or adapts it if the struct has changed.
    db.prepare::<Client>()?;
    println!("There are {} clients", db.find::<Client>().count()?);

    // By itself, each change is saved before it returns.
    let start = uptime_ms();
    for number in 0..10 {
        db.insert(&mut new_client(number))?;
    }
    println!("Saving one takes {} ms", (uptime_ms() - start) / 10);

    // All of them or none, even if the power is cut. And much faster.
    let start = uptime_ms();
    db.change(|changes| {
        for number in 0..500 {
            changes.insert(&mut new_client(number))?;
        }
        Ok(())
    })?;
    println!("Saving 500 at once takes {} ms", uptime_ms() - start);

    let start = uptime_ms();
    let search = db.find::<Client>().by("name").starts_with("angels 1");
    let list = search.limit(3).list()?;
    println!("Looking for 3 of them takes {} ms:", uptime_ms() - start);
    for client in list {
        let city = client.city.as_deref().unwrap_or("nowhere");
        println!("{}: {}, from {city}", client.id, client.name);
    }

    let start = uptime_ms();
    let search = db.find::<Client>().by("city").equal("Vic");
    let count = search.update(|client| client.visits += 1)?;
    println!(
        "Changing the {count} of Vic takes {} ms",
        uptime_ms() - start
    );

    // So that it does not grow each time.
    let count = db
        .find::<Client>()
        .filter(|client| client.visits > 1)
        .remove()?;
    println!("Removed: {count}");

    let start = uptime_ms();
    db.check()?;
    println!(
        "Everything is right; checking it takes {} ms",
        uptime_ms() - start
    );
    Ok(())
}

fn new_client(number: usize) -> Client {
    Client {
        id: 0,
        name: format!("{} {number}", NAMES[number % NAMES.len()]),
        city: CITIES.get(number % 4).map(|&city| city.into()), // some have none
        visits: 0,
    }
}
