//! Shows the board in Home Assistant, through an MQTT server: how long it has been running, and a
//! switch for its green LED. They appear there by themselves.
//!
//! The first time, it creates the file "/data/mqtt/mqtt.txt". Write the address of the server there,
//! and its user and password if it has them, and start the program again.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use programs::{
    Error, file,
    mqtt::{Client, Options},
    net,
    pin::{BOARD_LED, Output},
    println, uptime_ms,
};

programs::program!(main);

// Each board needs a name of its own.
const TEMPLATE: &str = "server=\nname=zeroos\nuser=\npassword=\n";

fn main() -> Result<(), Error> {
    let settings = match file::read("mqtt.txt") {
        Err(Error::NotFound) => {
            file::write("mqtt.txt", TEMPLATE)?;
            TEMPLATE.into()
        }
        content => content?,
    };
    let settings = String::from_utf8_lossy(&settings);
    let (server, name) = (value(&settings, "server"), value(&settings, "name"));
    if server.is_empty() || name.is_empty() {
        println!("Write the server and the name in /data/mqtt/mqtt.txt");
        return Ok(());
    }

    net::wait(60_000)?;
    let status = format!("{name}/status");
    // If the connection is lost, the program ends with an error, and the kernel starts it again.
    let mut client = Client::open(&Options {
        user: value(&settings, "user"),
        password: value(&settings, "password"),
        // What the others will see if the board is unplugged.
        farewell: Some((&status, "offline")),
        ..Options::new(server, name)
    })?;
    println!("Connected to {server}");

    // This is how Home Assistant finds out what there is. The server keeps what is sent with
    // "retain", for when Home Assistant starts later.
    let common = format!(
        r#""availability_topic":"{status}","device":{{"identifiers":["{name}"],"name":"{name}"}}"#
    );
    client.retain(
        &format!("homeassistant/switch/{name}/led/config"),
        format!(
            r#"{{"name":"LED","unique_id":"{name}_led","state_topic":"{name}/led","command_topic":"{name}/led/set",{common}}}"#
        ),
    )?;
    client.retain(
        &format!("homeassistant/sensor/{name}/uptime/config"),
        format!(
            r#"{{"name":"Uptime","unique_id":"{name}_uptime","state_topic":"{name}/uptime","unit_of_measurement":"min",{common}}}"#
        ),
    )?;

    let mut led = Output::open(BOARD_LED, false)?;
    client.subscribe(&format!("{name}/led/set"))?;
    client.retain(&format!("{name}/led"), "OFF")?;
    client.retain(&status, "online")?;
    let mut next = 0;
    loop {
        if uptime_ms() >= next {
            let minutes = uptime_ms() / 60_000;
            client.retain(&format!("{name}/uptime"), format!("{minutes}"))?;
            next = uptime_ms() + 60_000;
        }
        // Orders for the LED. It also keeps the connection alive, so it goes instead of "sleep_ms".
        if let Some(message) = client.receive(1000)? {
            let is_on = message.text() == "ON";
            led.set(is_on);
            let state = if is_on { "ON" } else { "OFF" };
            client.retain(&format!("{name}/led"), state)?;
        }
    }
}

/// What a line such as "server=192.168.1.10" says.
fn value<'a>(settings: &'a str, key: &str) -> &'a str {
    let mut lines = settings.lines().filter_map(|line| line.split_once('='));
    let line = lines.find(|(name, _)| *name == key);
    line.map_or("", |(_, value)| value.trim())
}
