//! Starts the kernel in the emulator in several situations, and checks what it says and what it
//! leaves on the card: "make test".
//!
//! QEMU does not have the Wi-Fi chip. In some of the tests, the kernel uses a cable instead (see
//! `src/cable.rs`), with a made-up router at the other end.

extern crate alloc;

#[allow(dead_code)]
#[path = "../src/dhcp.rs"]
mod dhcp;
#[allow(dead_code)]
#[path = "../src/dns.rs"]
mod dns;
#[allow(dead_code)]
#[path = "../src/mdns.rs"]
mod mdns;
#[allow(dead_code)]
#[path = "../src/net.rs"]
mod net;
#[allow(dead_code)]
#[path = "../src/ntp.rs"]
mod ntp;
#[allow(dead_code)]
#[path = "../src/probe.rs"]
mod probe;
#[path = "../src/services.rs"]
mod services;
#[allow(dead_code)]
#[path = "../src/tcp.rs"]
mod tcp;

#[path = "emulator/browser.rs"]
mod browser;
#[path = "emulator/network.rs"]
mod network;
#[path = "emulator/router.rs"]
mod router;

use router::Router;
use std::{
    env, fs,
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const KERNEL: &str = "build/kernel8.img";
const CARD: &str = "build/sd.img";
const DIRECTORY: &str = "build/test";
/// Where the partition starts, as `mtools` wants it.
const PARTITION: &str = "@@1M";

type Check = Result<(), String>;

/// A test: its name and what it does with a directory for its files.
type Test = (&'static str, fn(&str) -> Check);

const TESTS: [Test; 21] = [
    ("programs run, fail alone and keep their files", programs),
    (
        "programs made outside the project run, unless they are for another version",
        outside,
    ),
    (
        "wrong settings are told and do not stop the board",
        wrong_settings,
    ),
    ("programs cannot use what the settings take away", limits),
    ("programs in Lua are like the others", scripts),
    ("programs with a directory survive power cuts", interrupted),
    (
        "programs share a folder, which is emptied at each start",
        temporary,
    ),
    ("programs use the shared folder, and only that one", shared),
    ("programs change the same file by turns", turns),
    ("programs use the SPI bus", spi),
    (
        "programs encrypt with the processor of the board",
        encrypted,
    ),
    ("the serial port has colours if they are asked for", colors),
    ("without a card, the kernel starts", no_card),
    (
        "programs use the network, and are reached through it",
        network::programs,
    ),
    (
        "a program attends to many clients at once, and a slow one does not stop it",
        network::clients,
    ),
    (
        "the computer manages the programs and their files",
        network::computer,
    ),
    (
        "the computer updates the kernel, and a wrong one does not stay",
        network::kernel,
    ),
    (
        "the places of the kernels grow on an old card, if there is room",
        network::old_card,
    ),
    (
        "the computer changes the settings, if they work",
        network::settings,
    ),
    ("the administration page works in a browser", browser::page),
    (
        "the network tools of the page work in a browser",
        browser::network,
    ),
];

fn main() {
    let only = env::args().nth(1).unwrap_or_default();
    let _ = fs::remove_dir_all(DIRECTORY);
    // They mostly wait: they can all be done at once.
    let tests: Vec<_> = TESTS
        .into_iter()
        .enumerate()
        .filter(|(_, (name, _))| name.contains(&only))
        .map(|(number, (name, test))| {
            let directory = format!("{DIRECTORY}/{number}");
            fs::create_dir_all(&directory).unwrap();
            (name, thread::spawn(move || test(&directory)))
        })
        .collect();
    let mut failures = 0;
    for (name, test) in tests {
        match test
            .join()
            .unwrap_or(Err("the test itself has failed".into()))
        {
            Ok(()) => println!("emulator: {name} ... ok"),
            Err(error) if error == browser::MISSING => {
                println!("emulator: {name} ... skipped: {error}");
            }
            Err(error) => {
                failures += 1;
                println!("emulator: {name} ... FAILED\n{error}\n");
            }
        }
    }
    if failures > 0 {
        println!("emulator: {failures} failed; what the board said is in {DIRECTORY}");
        std::process::exit(1);
    }
    let _ = fs::remove_dir_all(DIRECTORY);
}

fn programs(directory: &str) -> Check {
    let card = new_card(
        directory,
        "programs.startup=hello,storage,intruder,broken,missing\n",
    );
    let intruder = format!("{directory}/intruder.elf");
    fs::write(&intruder, make_intruder()).unwrap();
    copy(&card, &intruder, "programs/intruder.elf");
    copy(&card, "Makefile", "programs/broken.elf");
    copy(&card, "build/examples/storage.elf", "programs/storage.elf");

    let mut board = Board::start(directory, "first", Some(&card));
    // It waits for the network for half a minute.
    board.wait(60, "start", "without network")?;
    board.expect("      ", "start", "4 of 4 cores")?;
    board.expect("      ", "hello |", "Hello, world!")?;
    board.expect("      ", "hello", "ended with code 0")?;
    board.expect("      ", "storage |", "I have been started 1 times")?;
    board.expect("ERROR ", "missing", "not found")?;
    board.expect("ERROR ", "broken", "")?;
    board.expect("WARN  ", "intruder", "starting it again in 1 s")?;
    board.expect("WARN  ", "intruder", "starting it again in 8 s")?;
    board.expect("ERROR ", "wifi", "the chip does not answer")?;
    board.expect_not("FATAL ")?;
    // The log is saved every second.
    thread::sleep(Duration::from_secs(2));
    // As if it was unplugged.
    drop(board);
    check_card(directory, &card)?;

    let mut board = Board::start(directory, "second", Some(&card));
    board.wait(20, "storage |", "I have been started 2 times")?;
    board.wait(20, "log", "number 2")?;
    drop(board);
    check_card(directory, &card)?;
    let log = read(&card, "system/logs/log-00.txt")?;
    let parts = [
        "log 1\n",
        "hello  | Hello, world!\n",
        "ERROR  missing  not found\n",
        "without network\n",
    ];
    match parts.iter().find(|part| !log.contains(**part)) {
        Some(part) => Err(format!("the log does not have {part:?}:\n{log}")),
        None => Ok(()),
    }
}

fn spi(directory: &str) -> Check {
    let card = new_card(directory, "programs.startup=spi\n");
    copy(&card, "build/examples/spi.elf", "programs/spi.elf");
    let mut board = Board::start(directory, "board", Some(&card));
    // There is nothing connected: what matters is that the transfer ends. There is no test for PWM,
    // as QEMU does not have it.
    board.wait(30, "spi |", "It has not come back")?;
    board.wait(10, "spi", "ended with code 0")?;
    board.expect_not("FATAL ")
}

fn outside(directory: &str) -> Check {
    let image = build_outside("outside", None)?;

    let mut newer = image.clone();
    let owner = image.windows(8).position(|part| part == b"ZeroOS\0\0");
    let version = owner.ok_or("the program does not have its version")? + 8;
    newer[version] = 200;
    let card = new_card(directory, "programs.startup=outside,newer\n");
    for (name, image) in [("outside", image), ("newer", newer)] {
        let file = format!("{directory}/{name}.elf");
        fs::write(&file, image).unwrap();
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let mut board = Board::start(directory, "board", Some(&card));
    board.wait(20, "outside |", "Hello, world!")?;
    board.wait(20, "outside", "ended with code 0")?;
    board.wait(20, "newer", "update the kernel (system calls 200")?;
    board.expect("ERROR ", "newer", "it was built for a newer ZeroOS")?;
    board.expect_not("FATAL ")
}

/// Tries everything that can be taken away, and tells how much of it is forbidden. Then it starts
/// another program with the result.
const CURIOUS: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use programs::{Error, file, i2c, net, pin, println, process, spi};
programs::program!(main);

fn count<const N: usize>(errors: [Option<Error>; N]) -> usize {
    errors.iter().filter(|error| **error == Some(Error::Forbidden)).count()
}

fn main() -> Result<(), Error> {
    let network = count([
        net::wait(0).err(),
        net::resolve("192.168.1.1").err(),
        net::Connection::open("192.168.1.1", 80).err(),
        net::Listener::open(8000).err(),
    ]);
    let pins = count([
        pin::Input::open(17, pin::Pull::None).err(),
        pin::Output::open(pin::BOARD_LED, true).err(),
        pin::Pwm::open(18, 50).err(),
        i2c::Device::open(0x48).err(),
        spi::Device::open(0, 1_000_000, 0).err(),
    ]);
    let files = count([
        file::read("/config.txt").err(),
        file::read("/PROGRAMS//free.elf").err(),
        file::list("/").err(),
    ]);
    // Its own files are always there.
    file::write("own.txt", "mine")?;
    assert_eq!(file::read("own.txt")?, b"mine");
    assert_eq!(file::list("")?.len(), 1);
    assert_eq!(file::read("/settings.txt").err(), Some(Error::Forbidden));

    let parent = process::arguments();
    println!("{parent}forbidden: {network} {pins} {files}");
    if parent.is_empty() {
        let parent = alloc::format!("from {network} {pins} {files}, ");
        match process::start("/programs/free.elf", &parent) {
            Ok(child) => drop(child.wait()?),
            Err(error) => println!("no other program: {error}"),
        }
    }
    Ok(())
}
"#;

/// There is no network in the emulator: the connection is the one that was recorded for the tests of
/// the library. Here it has the real processor, and the stack of a program.
const ENCRYPTED: &str = r#"
#![no_std]
#![no_main]
#![allow(dead_code)]
extern crate alloc;
use alloc::{string::String, vec::Vec};
use programs::{Error, println, random, uptime_ms};
programs::program!(main);

#[path = "HERE/programs/src/base64.rs"]
mod base64;
#[path = "HERE/programs/src/calendar.rs"]
mod calendar;
#[path = "HERE/programs/src/tls/mod.rs"]
mod tls;

mod time {
    pub struct Time { pub unix_ms: u64 }
    impl Time {
        pub fn wait(_: u32) -> Result<Self, super::Error> { Err(super::Error::Timeout) }
    }
}

mod net {
    use super::*;
    pub struct Connection { pub arriving: Vec<u8>, pub timeout_ms: u32 }
    impl Connection {
        pub fn open(_: &str, _: u16) -> Result<Self, Error> { Err(Error::Refused) }
        pub fn send(&mut self, _: &[u8]) -> Result<(), Error> { Ok(()) }
        pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
            let count = self.arriving.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.arriving[..count]);
            self.arriving.drain(..count);
            Ok(count)
        }
    }
}

fn main() -> Result<(), Error> {
    let (a, b) = (random::bytes::<300>()?, random::bytes::<300>()?);
    let same = a.iter().zip(&b).filter(|(a, b)| a == b).count();
    println!("random: {}", same < 30 && a[256..] != [0; 44]);

    let recordings = [
        include_str!("HERE/tests/tls/recording-chacha.txt"),
        include_str!("HERE/tests/tls/recording-gcm.txt"),
    ];
    let authorities = include_str!("HERE/tests/tls/certificates.txt");
    for recording in recordings {
        let digits = recording.lines().next().unwrap().as_bytes().chunks(2);
        let text = |two| core::str::from_utf8(two).unwrap();
        let arriving = digits.map(|two| u8::from_str_radix(text(two), 16).unwrap()).collect();
        let start = tls::Start {
            random: [[7; 32], [8; 32], [9; 32]],
            now: 1_800_000_000,
            authorities: tls::authorities::Authorities(authorities.split("\n\n").next().unwrap()),
        };
        let before = uptime_ms();
        let connection = net::Connection { arriving, timeout_ms: 1000 };
        let mut connection = tls::Connection::start(connection, "server.test", start)?;
        let took = uptime_ms() - before;
        let (mut all, mut buffer) = (Vec::new(), [0; 100]);
        while let Ok(count @ 1..) = connection.receive(&mut buffer) {
            all.extend(&buffer[..count]);
        }
        println!("agreed in {took} ms: {}", String::from_utf8(all).unwrap().replace('\n', " "));
    }
    Ok(())
}
"#;

fn encrypted(directory: &str) -> Check {
    let here = env::current_dir().unwrap();
    let source = ENCRYPTED.replace("HERE", here.to_str().unwrap());
    let image = build_outside("encrypted", Some(&source))?;
    let card = new_card(directory, "programs.startup=encrypted\n");
    let file = format!("{directory}/encrypted.elf");
    fs::write(&file, image).unwrap();
    copy(&card, &file, "programs/encrypted.elf");
    let mut board = Board::start(directory, "board", Some(&card));
    board.wait(40, "encrypted", "ended with code 0")?;
    board.expect("      ", "encrypted |", "random: true")?;
    let count = board.output().matches(" ms: first second").count();
    match count {
        2 => board.expect_not("FATAL "),
        _ => board.fail("first second, twice"),
    }
}

fn limits(directory: &str) -> Check {
    let image = build_outside("curious", Some(CURIOUS))?;
    let card = new_card(
        directory,
        "programs.startup=free,offline,closed\nprograms.no-network=OFFLINE,wrong\n\
         programs.no-pins=offline\nprograms.no-files=closed\n",
    );
    for name in ["free", "offline", "closed"] {
        let file = format!("{directory}/{name}.elf");
        fs::write(&file, &image).unwrap();
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let mut board = Board::start(directory, "board", Some(&card));
    for name in ["free", "offline", "closed"] {
        board.wait(20, name, "ended with code 0")?;
    }
    board.expect("      ", "free |", "forbidden: 0 0 0")?;
    board.expect("      ", "free |", "from 0 0 0, forbidden: 0 0 0")?;
    board.expect("      ", "offline |", "forbidden: 4 5 0")?;
    // The other one could use everything, but not for this one.
    board.expect("      ", "free |", "from 4 5 0, forbidden: 4 5 0")?;
    board.expect("      ", "closed |", "forbidden: 0 0 3")?;
    board.expect(
        "      ",
        "closed |",
        "no other program: the program is not allowed to use it",
    )?;
    board.expect("WARN  ", "programs", "wrong has limits in the settings")?;
    board.expect_not("FATAL ")
}

/// In the place of Lua, which is not in this project: tells what it has to run and what it can do. Then it ends as the
/// program says.
const INTERPRETER: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use alloc::string::String;
use programs::{Error, exit, file, pin, println, process};
programs::program!(main);

fn main() -> Result<(), Error> {
    let arguments = process::arguments();
    println!("run [{arguments}]");
    let Some(path) = arguments.split(' ').next().filter(|path| !path.is_empty()) else {
        return Ok(());
    };
    let text = String::from_utf8(file::read(path)?).unwrap();
    println!("text: {}", text.trim());
    println!("it cannot be written: {:?}", file::write(path, "x").err());
    println!("others: {:?}, pins: {:?}", file::read("/programs/plain.lua").err(), pin::Output::open(17, false).err());
    let count = file::read("count.txt").map_or(0, |text| text.len());
    file::append("count.txt", "x")?;
    println!("before: {count}");
    match text.trim() {
        "fail" if count == 0 => exit(3),
        "project" => {
            let module = file::read("/programs/garden/parts/valve.lua").map(|text| String::from_utf8(text).unwrap());
            let outside = ["/programs/garden/../../settings.txt", "/programs/gardens/main.lua"];
            println!("its module: {module:?}, outside: {:?}", outside.map(|path| file::read(path).err()));
        }
        "start" => {
            let child = process::start("/programs/plain.lua", "from another")?;
            println!("the other: {:?}", child.wait()?);
            file::write("/tmp/own.lua", "own")?;
            println!("its own: {:?}", process::start("/tmp/own.lua", "")?.wait()?);
            println!("missing: {:?}", process::start("/tmp/missing.lua", "").err());
            file::write("/shared/two words.lua", "own")?;
            println!("with spaces: {:?}", process::start("/shared/two words.lua", "").err());
        }
        _ => {}
    }
    Ok(())
}
"#;

fn scripts(directory: &str) -> Check {
    let image = build_outside("lua", Some(INTERPRETER))?;
    let interpreter = format!("{directory}/lua.elf");
    fs::write(&interpreter, image).unwrap();
    let card = new_card(
        directory,
        "programs.startup=plain,closed,failing,starting,both,lua,garden\nprograms.no-files=closed,garden\n\
         programs.no-pins=closed\n",
    );
    let add = |name: &str, text: &str| {
        let file = format!("{directory}/script.lua");
        fs::write(&file, text).unwrap();
        copy(&card, &file, &format!("programs/{name}"));
    };
    add("plain.lua", "plain");
    add("closed.LUA", "closed");
    add("failing.lua", "fail");
    add("starting.lua", "start");
    add("both.lua", "never");
    add("bad name.lua", "never");
    copy(&card, "build/examples/hello.elf", "programs/both.elf");
    // With a directory of their own.
    for name in ["garden", "garden/parts", "both", "plain", "empty"] {
        create_directory(&card, &format!("programs/{name}"));
    }
    add("garden/main.lua", "project");
    add("garden/parts/valve.lua", "valve");
    add("both/main.lua", "never");
    add("plain/main.lua", "never");

    // Without what runs them.
    let mut board = Board::start(directory, "first", Some(&card));
    board.wait(20, "plain", "programs/lua.elf is missing")?;
    board.wait(20, "both |", "Hello, world!")?;
    board.expect("WARN  ", "programs", "both.lua is not used")?;
    board.expect("WARN  ", "programs", "bad name.lua: a name can only have")?;
    board.expect(
        "WARN  ",
        "programs",
        "both is not used, as there is also both.elf",
    )?;
    board.expect(
        "WARN  ",
        "programs",
        "plain is not used, as there is also plain.lua",
    )?;
    board.expect("WARN  ", "programs", "empty: main.lua is missing")?;
    drop(board);

    copy(&card, &interpreter, "programs/lua.elf");
    let mut board = Board::start(directory, "second", Some(&card));
    for name in [
        "plain", "closed", "failing", "starting", "both", "lua", "garden",
    ] {
        board.wait(20, name, "ended with code 0")?;
    }
    for (name, text) in [
        ("plain", "run [/programs/plain.lua]"),
        ("plain", "text: plain"),
        ("plain", "it cannot be written: Some(Forbidden)"),
        ("plain", "others: None, pins: None"),
        // It can read itself, and nothing else.
        ("closed", "text: closed"),
        ("closed", "others: Some(Forbidden), pins: Some(Forbidden)"),
        // It can read all its directory, and nothing else.
        ("garden", "run [/programs/garden/main.lua]"),
        ("garden", "it cannot be written: Some(Forbidden)"),
        ("garden", "others: Some(Forbidden), pins: None"),
        (
            "garden",
            "its module: Ok(\"valve\"), outside: [Some(NotFound), Some(Forbidden)]",
        ),
        ("failing", "before: 1"),
        ("starting", "the other: Code(0)"),
        ("starting", "its own: Code(0)"),
        ("starting", "missing: Some(NotFound)"),
        ("starting", "with spaces: Some(Invalid)"),
        ("plain", "run [/programs/plain.lua from another]"),
        ("own", "run [/tmp/own.lua]"),
        // It uses the directory of the one that starts it.
        ("own", "before: 1"),
        ("both", "Hello, world!"),
        ("lua", "run []"),
    ] {
        board.expect("      ", &format!("{name} |"), text)?;
    }
    board.expect("WARN  ", "failing", "ended with code 3; starting it again")?;
    board.expect_not("FATAL ")?;
    drop(board);
    if read(&card, "data/closed/count.txt")? != "x" {
        return Err("what closed.lua has saved is not in its directory".into());
    }
    if read(&card, "data/garden/count.txt")? != "x" {
        return Err("what the project has saved is not in its directory".into());
    }
    check_card(directory, &card)
}

/// What a power cut can leave half done when a project is replaced. Those that had two names, as they were being
/// renamed, are in the same place of the card with both.
fn interrupted(directory: &str) -> Check {
    let card = new_card(directory, "programs.startup=hello\n");
    copy(&card, "build/examples/hello.elf", "programs/hello.elf");
    let add = |name: &str, text: &str| {
        create_directory(&card, &format!("programs/{name}"));
        let file = format!("{directory}/main.lua");
        fs::write(&file, text).unwrap();
        copy(&card, &file, &format!("programs/{name}/main.lua"));
    };
    // The new one was not complete.
    add("writing", "old");
    add(".new-writing", "new");
    // Neither has the name.
    add(".old-between", "old");
    add(".new-between", "new");
    // The old one was still there.
    add("ending", "new");
    add(".old-ending", "old");
    // With two names: the old one, when it was leaving its place, and the new one, when it was taking it.
    add("leaving", "old");
    add(".old-leaving", "another");
    add(".new-leaving", "new");
    same_place(&card, "leaving", ".old-leaving");
    add("taking", "new");
    add(".new-taking", "another");
    add(".old-taking", "old");
    same_place(&card, "taking", ".new-taking");

    let mut board = Board::start(directory, "first", Some(&card));
    board.wait(20, "hello", "ended with code 0")?;
    board.expect_not("FATAL ")?;
    drop(board);
    for (name, expected) in [
        ("writing", "old"),
        ("between", "old"),
        ("ending", "new"),
        ("leaving", "old"),
        ("taking", "new"),
    ] {
        let text = read(&card, &format!("programs/{name}/main.lua"))?;
        if text != expected {
            return Err(format!("{name} has {text}, and not {expected}"));
        }
    }
    let output = Command::new("mdir")
        .args([
            "-a",
            "-b",
            "-i",
            &format!("{card}{PARTITION}"),
            "::/programs",
        ])
        .output();
    let left = String::from_utf8(output.unwrap().stdout).unwrap();
    if left.contains("/.") {
        return Err(format!("something is left:\n{left}"));
    }
    // There is nothing lost, nor in two places. The two that were put in the place of others left theirs without a name.
    check_card(directory, &card)
}

/// Gives the second directory of `programs` the place of the first one, whose own is set free.
fn same_place(card: &str, name: &str, other: &str) {
    let path = format!("{card}{PARTITION}");
    let run = |program: &str, arguments: &[&str]| {
        let output = Command::new(program).args(arguments).output().unwrap();
        assert!(output.status.success(), "{program} {arguments:?}");
        output.stdout
    };
    // What it had, so that no cluster is lost.
    run(
        "mdel",
        &["-i", &path, &format!("::/programs/{other}/main.lua")],
    );
    let cluster = |name: &str| {
        let text = String::from_utf8(run(
            "mshowfat",
            &["-i", &path, &format!("::/programs/{name}")],
        ))
        .unwrap();
        let (_, rest) = text.split_once('<').unwrap();
        let end = rest.find(|letter: char| !letter.is_ascii_digit()).unwrap();
        rest[..end].parse::<u32>().unwrap()
    };
    let (from, to) = (cluster(other), cluster(name));
    let mut image = fs::read(card).unwrap();
    let start = 1 << 20;
    let u16_at = |image: &[u8], at: usize| usize::from(image[at]) | usize::from(image[at + 1]) << 8;
    let u32_at = |image: &[u8], at: usize| u16_at(image, at) | u16_at(image, at + 2) << 16;
    let (reserved, tables) = (u16_at(&image, start + 14), usize::from(image[start + 16]));
    let size = u32_at(&image, start + 36);
    for table in 0..tables {
        let entry = start + (reserved + table * size) * 512 + from as usize * 4;
        image[entry..][..4].fill(0);
    }
    let data = start + (reserved + tables * size) * 512;
    let halves = |cluster: u32| ((cluster >> 16) as u16, cluster as u16);
    let mut count = 0;
    for entry in image[data..].chunks_exact_mut(32) {
        let (high, low) = halves(from);
        let is_own = entry[0] != b'.'
            && entry[11] == 0x10
            && entry[20..22] == high.to_le_bytes()
            && entry[26..28] == low.to_le_bytes();
        if is_own {
            let (high, low) = halves(to);
            entry[20..22].copy_from_slice(&high.to_le_bytes());
            entry[26..28].copy_from_slice(&low.to_le_bytes());
            count += 1;
        }
    }
    assert_eq!(count, 1);
    fs::write(card, image).unwrap();
}

/// Leaves something in `/tmp`, and looks at what there is. The one called "closed" cannot.
const SHARING: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use alloc::{format, vec::Vec};
use programs::{Error, file, println, sleep_ms};
programs::program!(main);

fn main() -> Result<(), Error> {
    file::write("own.txt", "mine")?;
    if let Err(error) = file::list("/tmp") {
        assert_eq!(error, Error::Forbidden);
        assert_eq!(file::write("/tmp/closed.txt", "x"), Err(Error::Forbidden));
        assert_eq!(file::read("/tmp/first.txt").err(), Some(Error::Forbidden));
        println!("nothing is shared");
        return Ok(());
    }
    if file::read("first.txt").is_err() {
        file::write("first.txt", "")?;
        file::write("/tmp/first.txt", "from ")?;
        file::append("/TMP//first.txt", "the first")?;
        println!("it is there");
        // The other one has to answer.
        while file::read("/tmp/answer.txt").is_err() {
            sleep_ms(50);
        }
        println!("answer: {}", alloc::string::String::from_utf8_lossy(&file::read("/tmp/answer.txt")?));
        file::remove("/tmp/answer.txt")?;
        for path in ["/tmp", "/tmp/", "/tmp/settings.txt", "/tmp/.hidden", "/tmp/folder/x", "/tmp/../x", "/tmpx", "/x"] {
            assert_eq!(file::write(path, "x"), Err(Error::Forbidden), "{path}");
        }
        let used = file::list("/tmp")?.len();
        let count = (0..300).take_while(|number| file::write(&format!("/tmp/{number}"), "x").is_ok()).count();
        assert_eq!(file::write("/tmp/more", "x"), Err(Error::Full));
        println!("{} files fit", used + count);
        // In its own directory there is still room.
        file::write("more.txt", "x")?;
    } else {
        let names: Vec<_> = file::list("/tmp")?.into_iter().map(|entry| entry.name).collect();
        println!("second start: {names:?}");
    }
    Ok(())
}
"#;

const ANSWERING: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use programs::{Error, file, sleep_ms};
programs::program!(main);

fn main() -> Result<(), Error> {
    for _ in 0..200 {
        if file::read("/tmp/first.txt").is_ok_and(|text| text == b"from the first") {
            return file::write("/tmp/answer.txt", "from the second");
        }
        sleep_ms(50);
    }
    Ok(())
}
"#;

fn temporary(directory: &str) -> Check {
    let card = new_card(
        directory,
        "programs.startup=closed,sharing,answering\nprograms.no-files=closed\n",
    );
    let sharing = build_outside("sharing", Some(SHARING))?;
    let answering = build_outside("answering", Some(ANSWERING))?;
    for (name, image) in [
        ("sharing", &sharing),
        ("closed", &sharing),
        ("answering", &answering),
    ] {
        let file = format!("{directory}/{name}.elf");
        fs::write(&file, image).unwrap();
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let mut board = Board::start(directory, "first", Some(&card));
    board.wait(20, "closed |", "nothing is shared")?;
    board.wait(20, "sharing |", "answer: from the second")?;
    board.wait(30, "sharing |", "256 files fit")?;
    board.wait(20, "sharing", "ended with code 0")?;
    // There was nothing to remove.
    board.expect_not("/tmp emptied")?;
    drop(board);

    // What somebody has put there from a computer goes too, also if it is a folder.
    let partition = format!("{card}{PARTITION}");
    let mut command = Command::new("mmd");
    command.args(["-i", &partition, "::/tmp/folder", "::/tmp/folder/inside"]);
    assert!(command.status().expect("mmd").success());
    copy(&card, "Makefile", "tmp/folder/inside/Makefile");
    let mut board = Board::start(directory, "second", Some(&card));
    board.wait(30, "start", "/tmp emptied: it had 257 files")?;
    board.wait(20, "sharing |", "second start: []")?;
    board.wait(20, "sharing", "ended with code 0")?;
    board.expect_not("FATAL ")?;
    drop(board);
    check_card(directory, &card)?;
    read(&card, "data/sharing/more.txt").map(|_| ())
}

/// Does in `/shared` everything that can be done there, and tries to do it in other places.
const SHARER: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use alloc::{string::String, vec, vec::Vec};
use programs::{Error, file, println};
programs::program!(main);

fn names(path: &str) -> Result<Vec<String>, Error> {
    let mut names: Vec<_> = file::list(path)?.into_iter().map(|entry| entry.name).collect();
    names.sort();
    Ok(names)
}

fn main() -> Result<(), Error> {
    if file::info("/shared").is_err() {
        assert_eq!(file::write("/shared/x", "x"), Err(Error::Forbidden));
        assert_eq!(file::create_directory("/shared/x"), Err(Error::Forbidden));
        println!("it has nothing here");
        return Ok(());
    }
    assert!(names("/shared")?.is_empty());
    assert_eq!(file::create_directory("/shared/Música"), Ok(true));
    assert_eq!(file::create_directory("/shared/música/"), Ok(false));
    assert_eq!(file::create_directory("/shared/no/inside"), Err(Error::NotFound));
    file::write("/shared/Música/.hidden", "a")?;
    file::write("/shared/Música/settings.txt", "b")?;
    file::append("/shared/Música/new song (1).mp3", "first ")?;
    file::append("/shared/Música/new song (1).mp3", "second")?;
    assert_eq!(names("/shared/Música")?, [".hidden", "new song (1).mp3", "settings.txt"]);
    assert_eq!(file::read("/shared/Música/settings.txt")?, b"b");
    let info = file::info("/shared/Música/NEW SONG (1).MP3")?;
    assert_eq!((info.size, info.is_directory), (12, false));
    assert!(file::info("/shared/Música")?.is_directory);
    assert!(file::info("/")?.is_directory);

    assert_eq!(file::remove_directory("/shared/Música"), Err(Error::NotEmpty));
    assert_eq!(file::remove("/shared/Música"), Err(Error::NotAFile));
    file::create_directory("/shared/other")?;
    assert_eq!(file::rename("/shared/Música", "/shared/other"), Err(Error::Exists));
    file::rename("/shared/Música", "/shared/other/songs")?;
    file::write("/shared/list.txt", "old")?;
    file::rename("/shared/other/songs/new song (1).mp3", "/shared/list.txt")?;
    assert_eq!(file::read("/shared/list.txt")?, b"first second");
    // From one of its places to another.
    file::write("mine.txt", "mine")?;
    file::rename("mine.txt", "/tmp/mine.txt")?;
    file::rename("/tmp/mine.txt", "/shared/mine.txt")?;
    assert_eq!(names("")?.len(), 0);

    for path in ["/shared", "/shared/", "/", "/new", "/data", "/data/other", "/programs/x", "/tmp/x", "x", "/sharedx"] {
        assert_eq!(file::create_directory(path), Err(Error::Forbidden), "{path}");
    }
    for path in ["/shared", "/tmp", "/system", "/data/sharer"] {
        assert_eq!(file::remove_directory(path), Err(Error::Forbidden), "{path}");
        assert_eq!(file::rename(path, "/shared/stolen"), Err(Error::Forbidden), "{path}");
    }
    for path in ["/settings.txt", "/programs/sharer.elf", "/config.txt", "/data/other.txt", "/system/trial.txt"] {
        assert_eq!(file::rename("/shared/mine.txt", path), Err(Error::Forbidden), "{path}");
        assert_eq!(file::rename(path, "/shared/mine.txt"), Err(Error::Forbidden), "{path}");
        assert!(matches!(file::info(path), Err(Error::Forbidden | Error::NotFound) | Ok(_)));
    }
    assert_eq!(file::info("/settings.txt").err(), Some(Error::Forbidden));
    assert_eq!(file::rename("/shared/other", "/tmp/other"), Err(Error::NotAFile));
    assert_eq!(file::rename("/shared/other", "/shared/other/inside"), Err(Error::Invalid));
    for path in ["/shared/../settings.txt", "/shared/other/../../settings.txt", "/shared/.."] {
        assert!(file::read(path).is_err(), "{path}");
        assert!(file::write(path, "x").is_err(), "{path}");
        assert!(file::create_directory(path).is_err(), "{path}");
        assert!(file::rename("/shared/mine.txt", path).is_err(), "{path}");
    }
    println!("everything is in its place");

    // Until there is no more space.
    let (before, size) = (file::free_space()?, file::card_size()?);
    assert!(before < size);
    let piece = vec![7_u8; 1 << 20];
    let mut count = 0;
    while file::append("/shared/large.bin", &piece).is_ok() {
        count += 1;
    }
    assert_eq!(file::append("/shared/large.bin", &piece), Err(Error::Full));
    println!("{count} MiB of {} fit, and {} bytes are left", before >> 20, file::free_space()?);
    file::write("mine.txt", "there is still room here")?;
    file::remove("/shared/large.bin")?;
    file::append("/shared/large.bin", &piece)?;
    file::remove("/shared/large.bin")?;
    println!("there is room again");
    Ok(())
}
"#;

fn shared(directory: &str) -> Check {
    let card = new_card(
        directory,
        "programs.startup=closed,sharer\nprograms.no-files=closed\n",
    );
    let file = format!("{directory}/sharer.elf");
    fs::write(&file, build_outside("sharer", Some(SHARER))?).unwrap();
    for name in ["closed", "sharer"] {
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let mut board = Board::start(directory, "board", Some(&card));
    board.wait(20, "closed |", "it has nothing here")?;
    board.wait(20, "sharer |", "everything is in its place")?;
    board.wait(60, "sharer |", "there is room again")?;
    board.wait(20, "sharer", "ended with code 0")?;
    board.expect_not("FATAL ")?;
    drop(board);
    check_card(directory, &card)?;
    let text = read(&card, "shared/list.txt")?;
    match read(&card, "shared/other/songs/.hidden")?.as_str() {
        "a" if text == "first second" => Ok(()),
        other => Err(format!("the files have {text:?} and {other:?}")),
    }
}

/// Changes a file in place, alone and at the same time as copies of itself. Some of them fail when they have it.
const EDITOR: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use alloc::{format, vec, vec::Vec};
use programs::{Error, file::{self, Editable}, println, process::{self, Exit}, sleep_ms, uptime_ms};
programs::program!(main);

const SHARED: &str = "/shared/count.bin";
const WORKERS: u64 = 4;
const TURNS: u64 = 25;

/// Adds one to both ends of a file: without turns, some would be lost.
fn work() -> Result<(), Error> {
    let mut shared = Editable::open(SHARED)?;
    for _ in 0..TURNS {
        let shared = shared.lock_to_write(60_000)?;
        let mut number = [0; 8];
        assert_eq!(shared.read_at(0, &mut number)?, 8);
        let next = (u64::from_le_bytes(number) + 1).to_le_bytes();
        shared.write_at(0, next)?;
        shared.write_at(shared.size()?, next)?;
    }
    Ok(())
}

fn alone() -> Result<(), Error> {
    let own = Editable::open("own.bin")?;
    assert_eq!(own.size()?, 0);
    own.write_at(0, vec![1; 3_000_000])?;
    own.write_at(1_500_001, "here")?;
    let mut content = vec![9; 3_000_100];
    assert_eq!(own.read_at(0, &mut content)?, 3_000_000);
    assert_eq!(content[1_500_000..1_500_006], *b"\x01here\x01");
    assert!(content[1_500_005..3_000_000].iter().all(|&byte| byte == 1));
    own.set_size(10)?;
    own.set_size(2_500_000)?;
    assert_eq!(own.read_at(0, &mut content)?, 2_500_000);
    assert!(content[..10] == [1; 10] && content[10..2_500_000].iter().all(|&byte| byte == 0));
    assert_eq!(own.write_at(2_500_001, "x"), Err(Error::Invalid));
    assert_eq!(own.write_at(usize::MAX, "x"), Err(Error::Invalid));
    assert_eq!(file::info("own.bin")?.size, 2_500_000);

    for path in ["/config.txt", "/programs/editor.elf", "/data/other/x", "/system/trial.txt", "/new", "a/b"] {
        assert_eq!(Editable::open(path).err(), Some(Error::Forbidden), "{path}");
    }
    assert_eq!(Editable::open("/shared").err(), Some(Error::Forbidden));
    // The limits are those of the other files.
    for number in 1..256 {
        Editable::open(&format!("{number}.txt"))?;
    }
    assert_eq!(Editable::open("256.txt").err(), Some(Error::Full));
    Editable::open("255.txt")?.write_at(0, "it was already there")?;
    file::remove("own.bin")?;
    assert_eq!(own.size(), Err(Error::NotFound));
    Ok(())
}

fn main() -> Result<(), Error> {
    match process::arguments().as_str() {
        "work" => return work(),
        "fail" => {
            let mut shared = Editable::open(SHARED)?;
            let _shared = shared.lock_to_write(1000)?;
            println!("I have it");
            sleep_ms(500);
            // SAFETY: none: the kernel has to stop the program.
            unsafe { (8 as *mut u64).write_volatile(1) };
        }
        _ => {}
    }
    alone()?;
    println!("alone, everything works");

    let mut shared = Editable::open(SHARED)?;
    shared.write_at(0, [0; 8])?;
    let me = "/programs/editor.elf";
    let workers = (0..WORKERS).map(|_| process::start(me, "work")).collect::<Result<Vec<_>, _>>()?;
    for worker in workers {
        assert_eq!(worker.wait()?, Exit::Code(0));
    }
    let total = WORKERS * TURNS;
    assert_eq!(shared.size()?, 8 * (total as usize + 1));
    for turn in 0..=total {
        let mut number = [0; 8];
        shared.read_at(8 * turn as usize, &mut number)?;
        assert_eq!(u64::from_le_bytes(number), if turn == 0 { total } else { turn });
    }
    println!("{total} turns, and none is lost");

    let failing = process::start(me, "fail")?;
    sleep_ms(300);
    let start = uptime_ms();
    assert_eq!(shared.lock_to_read(100).err(), Some(Error::Timeout));
    assert!(uptime_ms() - start >= 100);
    drop(shared.lock_to_write(20_000)?);
    assert_eq!(failing.wait()?, Exit::Fault);
    println!("the one that failed has left it");
    Ok(())
}
"#;

fn turns(directory: &str) -> Check {
    let card = new_card(directory, "programs.startup=editor,records,database\n");
    let file = format!("{directory}/editor.elf");
    fs::write(&file, build_outside("editor", Some(EDITOR))?).unwrap();
    copy(&card, &file, "programs/editor.elf");
    copy(&card, "build/examples/records.elf", "programs/records.elf");
    copy(
        &card,
        "build/examples/database.elf",
        "programs/database.elf",
    );
    let mut board = Board::start(directory, "board", Some(&card));
    board.wait(90, "editor |", "alone, everything works")?;
    board.wait(90, "editor |", "100 turns, and none is lost")?;
    board.wait(30, "editor |", "the one that failed has left it")?;
    board.wait(20, "editor", "ended with code 0")?;
    board.wait(30, "records |", "Writing the whole file takes")?;
    board.wait(20, "records", "ended with code 0")?;
    board.wait(30, "database |", "There are 0 clients")?;
    board.wait(30, "database |", "21: Àngels 10, from Vic")?;
    board.wait(30, "database |", "Changing the 127 of Vic")?;
    board.wait(30, "database |", "Everything is right")?;
    board.wait(20, "database", "ended with code 0")?;
    board.expect_not("FATAL ")?;
    drop(board);
    check_card(directory, &card)
}

/// Creates a program as anybody would, but with the library of this project, and builds it. Without
/// `source`, it is left as it is created.
fn build_outside(name: &str, source: Option<&str>) -> Result<Vec<u8>, String> {
    // Inside the project, Cargo would find its configuration, and not only that of the program.
    let directory = env::temp_dir().join(format!("zeroos-test-{}-{name}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let image = build_in(&directory, name, source);
    let _ = fs::remove_dir_all(&directory);
    image
}

fn build_in(directory: &Path, name: &str, source: Option<&str>) -> Result<Vec<u8>, String> {
    let here = env::current_dir().unwrap();
    let run = |command: &mut Command| {
        let output = command.output().map_err(|error| error.to_string())?;
        match output.status.success() {
            true => Ok(()),
            false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
        }
    };
    let mut board = Command::new(here.join("build/zboard"));
    run(board.args(["new", name]).current_dir(directory))?;
    let project = directory.join(name);
    let manifest = fs::read_to_string(project.join("Cargo.toml")).unwrap();
    let online = "git = \"https://github.com/jncss/zeroos\"";
    assert!(manifest.contains(online));
    let local = format!("path = {:?}", here.join("programs"));
    fs::write(project.join("Cargo.toml"), manifest.replace(online, &local)).unwrap();
    if let Some(source) = source {
        fs::write(project.join("src/main.rs"), source).unwrap();
    }
    let cargo = |arguments: &[&str]| {
        let mut cargo = Command::new("cargo");
        run(cargo.args(arguments).arg("--offline").current_dir(&project))
    };
    // What the editor does, and then what "zboard install" does.
    cargo(&["check", "--all-targets"])?;
    cargo(&["build", "--release"])?;
    let built = format!("target/aarch64-unknown-none-softfloat/release/{name}");
    fs::read(project.join(&built)).map_err(|error| format!("{built}: {error}"))
}

fn wrong_settings(directory: &str) -> Check {
    let settings = "programs.startup=hello\nserial.colors=maybe\nwifi.pasword=secret\n";
    let card = new_card(directory, settings);
    let mut board = Board::start(directory, "board", Some(&card));
    board.wait(20, "hello", "ended with code 0")?;
    board.wait(20, "wifi", "")?;
    board.expect("WARN  ", "start", "\"serial.colors\" must be yes or no")?;
    board.expect("WARN  ", "start", "unknown lines")?;
    board.expect_not("secret")
}

fn colors(directory: &str) -> Check {
    let card = new_card(directory, "programs.startup=missing\nserial.colors=yes\n");
    let mut board = Board::start(directory, "board", Some(&card));
    board.wait(20, "missing", "not found")?;
    let output = board.output();
    let line = output.lines().find(|line| line.contains("not found"));
    match line.is_some_and(|line| line.starts_with("\x1b[31m") && line.ends_with("\x1b[0m")) {
        true => Ok(()),
        false => Err(format!("it is not red: {line:?}")),
    }
}

fn no_card(directory: &str) -> Check {
    let mut board = Board::start(directory, "board", None);
    board.wait(20, "card", "there is no card")?;
    board.wait(20, "wifi", "")?;
    board.expect("ERROR ", "card", "")?;
    board.expect_not("FATAL ")
}

/// A board that is running.
struct Board {
    qemu: Child,
    output: Arc<Mutex<Vec<u8>>>,
    /// Where what it says is saved.
    file: String,
    network: Option<Network>,
}

/// What a board with network needs to start again by itself.
struct Network {
    directory: String,
    card: String,
    /// Port of the router.
    port: u16,
    starts: usize,
}

impl Board {
    fn start(directory: &str, name: &str, card: Option<&str>) -> Self {
        let mut command = Command::new("qemu-system-aarch64");
        command.args(["-M", "raspi3ap", "-no-reboot", "-display", "none"]);
        command.args(["-serial", "stdio", "-monitor", "none", "-kernel", KERNEL]);
        // That of QEMU does not wait: see src/restart.rs.
        command.args(["-append", "zeroos.nowatchdog"]);
        if let Some(card) = card {
            command.args(["-drive", &format!("file={card},if=sd,format=raw")]);
        }
        Self::run(command, format!("{directory}/{name}.txt"), None)
    }

    /// Starts a board with a cable to `router`. When it restarts, it has to be started again with
    /// `revive`.
    fn start_with_network(directory: &str, card: &str, router: &Router) -> Self {
        Self::boot(Network {
            directory: directory.into(),
            card: card.into(),
            port: router.port,
            starts: 0,
        })
    }

    /// Does what the firmware of the Raspberry Pi would: starts the kernel chosen in `config.txt` or,
    /// if the one before asked for it, in `tryboot.txt`.
    fn boot(mut network: Network) -> Self {
        /// How QEMU calls the request for it, which it does not know.
        const TRIAL: &str = "0x00038064";
        network.starts += 1;
        let Network {
            directory, card, ..
        } = &network;
        let (requests, kernel) = (
            format!("{directory}/requests.txt"),
            format!("{directory}/kernel.img"),
        );
        let is_trial = fs::read_to_string(&requests).is_ok_and(|text| text.contains(TRIAL));
        let config = if is_trial {
            "tryboot.txt"
        } else {
            "config.txt"
        };
        let config = read(card, config).unwrap();
        let find = |name| {
            let mut values = config.lines().filter_map(|line| line.split_once('='));
            values
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.trim())
        };
        copy_out(card, find("kernel").unwrap(), &kernel);
        let words = find("cmdline").map(|file| read(card, file).unwrap());
        let words = format!(
            "zeroos.nowatchdog zeroos.cable {}",
            words.unwrap_or_default().trim()
        );

        let mut command = Command::new("qemu-system-aarch64");
        command.args(["-M", "raspi3ap", "-no-reboot", "-display", "none"]);
        command.args(["-serial", "stdio", "-monitor", "none", "-kernel", &kernel]);
        command.args(["-serial", &format!("tcp:127.0.0.1:{}", network.port)]);
        command.args(["-append", &words, "-d", "unimp", "-D", &requests]);
        command.args(["-drive", &format!("file={card},if=sd,format=raw")]);
        let file = format!("{directory}/start-{}.txt", network.starts);
        Self::run(command, file, Some(network))
    }

    /// Starts the board again if it has restarted.
    fn revive(&mut self) {
        let has_ended = self.qemu.try_wait().is_ok_and(|state| state.is_some());
        if has_ended && let Some(network) = self.network.take() {
            // The old one saves what it has said.
            *self = Self::boot(network);
        }
    }

    /// How many times it has started.
    fn starts(&self) -> usize {
        self.network.as_ref().map_or(1, |network| network.starts)
    }

    /// Unplugs the board, and plugs it in again.
    fn cut_power(&mut self) {
        let _ = self.qemu.kill();
        let _ = self.qemu.wait();
        // The firmware does not remember anything either.
        if let Some(Network { directory, .. }) = &self.network {
            let _ = fs::remove_file(format!("{directory}/requests.txt"));
        }
        self.revive();
    }

    /// Does something that may make the board restart. Meanwhile, `watch` can see what it says.
    fn during<T: Send>(
        &mut self,
        mut watch: impl FnMut(&mut Self),
        action: impl FnOnce() -> T + Send,
    ) -> T {
        thread::scope(|scope| {
            let action = scope.spawn(action);
            while !action.is_finished() {
                watch(self);
                self.revive();
                thread::sleep(Duration::from_millis(50));
            }
            action.join().unwrap()
        })
    }

    fn run(mut command: Command, file: String, network: Option<Network>) -> Self {
        let command = command.stdin(Stdio::null()).stdout(Stdio::piped());
        let mut qemu = command.spawn().expect("qemu-system-aarch64");
        let output = Arc::new(Mutex::new(vec![]));
        let (mut pipe, copy) = (qemu.stdout.take().unwrap(), output.clone());
        thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(count @ 1..) = pipe.read(&mut buffer) {
                copy.lock().unwrap().extend(&buffer[..count]);
            }
        });
        Self {
            qemu,
            output,
            file,
            network,
        }
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into()
    }

    /// Whether there is a line with a level (or any), from `origin` and with a text. The origin of
    /// what programs write ends in ` |`.
    fn has(&self, level: &str, origin: &str, text: &str) -> bool {
        self.output().lines().any(|line| {
            // Without the colour.
            let line = match line.strip_prefix("\x1b[") {
                Some(line) => line.split_once('m').map_or(line, |(_, line)| line),
                None => line,
            };
            let Some((mark, rest)) = line.get(13..).and_then(|line| line.split_at_checked(7))
            else {
                return false;
            };
            let (name, is_program) = match origin.strip_suffix(" |") {
                Some(name) => (name, true),
                None => (origin, false),
            };
            let rest = rest
                .strip_prefix(name)
                .filter(|rest| rest.starts_with([' ', '|']));
            mark.starts_with(level)
                && rest.is_some_and(|rest| {
                    rest.trim_start().starts_with('|') == is_program && rest.contains(text)
                })
        })
    }

    fn wait(&mut self, seconds: u64, origin: &str, text: &str) -> Check {
        let end = Instant::now() + Duration::from_secs(seconds);
        while !self.has("", origin, text) {
            self.revive();
            if Instant::now() > end || self.qemu.try_wait().is_ok_and(|state| state.is_some()) {
                return self.fail(&format!("{origin}: {text}"));
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn expect(&self, level: &str, origin: &str, text: &str) -> Check {
        match self.has(level, origin, text) {
            true => Ok(()),
            false => self.fail(&format!("{} {origin}: {text}", level.trim())),
        }
    }

    fn expect_not(&self, text: &str) -> Check {
        match self.output().contains(text) {
            true => Err(format!("it has said {text:?}:\n{}", self.output())),
            false => Ok(()),
        }
    }

    fn fail(&self, missing: &str) -> Check {
        Err(format!("it has not said {missing:?}:\n{}", self.output()))
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        let _ = self.qemu.kill();
        let _ = self.qemu.wait();
        let _ = fs::write(&self.file, self.output());
    }
}

/// A copy of the card of "make qemu", with settings and a program.
fn new_card(directory: &str, settings: &str) -> String {
    let (card, file) = (
        format!("{directory}/sd.img"),
        format!("{directory}/settings.txt"),
    );
    fs::copy(CARD, &card).expect(CARD);
    let network = "wifi.country=ES\nwifi.ssid=my-network\nwifi.password=12345678\n";
    fs::write(&file, format!("{network}{settings}")).unwrap();
    copy(&card, &file, "settings.txt");
    copy(&card, "build/examples/hello.elf", "programs/hello.elf");
    card
}

fn copy(card: &str, from: &str, to: &str) {
    assert!(try_copy(card, from, to), "{to}");
}

fn create_directory(card: &str, path: &str) {
    let card = format!("{card}{PARTITION}");
    let output = Command::new("mmd")
        .args(["-i", &card, &format!("::/{path}")])
        .output();
    assert!(output.expect("mmd").status.success(), "{path}");
}

/// Returns `false` if there is no room for it.
fn try_copy(card: &str, from: &str, to: &str) -> bool {
    let mut command = Command::new("mcopy");
    command.args([
        "-o",
        "-i",
        &format!("{card}{PARTITION}"),
        from,
        &format!("::/{to}"),
    ]);
    command.output().expect("mcopy").status.success()
}

/// Nothing happens if it is not there.
fn remove(card: &str, path: &str) {
    let mut command = Command::new("mdel");
    command.args(["-i", &format!("{card}{PARTITION}"), &format!("::/{path}")]);
    command.output().expect("mdel");
}

fn copy_out(card: &str, from: &str, to: &str) {
    let mut command = Command::new("mcopy");
    command.args(["-n", "-o", "-i", &format!("{card}{PARTITION}")]);
    command.args([&format!("::/{from}"), to]);
    assert!(command.status().expect("mcopy").success(), "{from}");
}

fn read(card: &str, path: &str) -> Result<String, String> {
    let mut command = Command::new("mtype");
    command.args(["-i", &format!("{card}{PARTITION}"), &format!("::/{path}")]);
    let output = command.output().expect("mtype");
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into()),
        false => Err(format!(
            "{path}: {}",
            String::from_utf8_lossy(&output.stderr)
        )),
    }
}

/// What another system says about the card.
fn check_card(directory: &str, card: &str) -> Check {
    let partition = format!("{directory}/partition.img");
    let image = fs::read(card).unwrap();
    fs::write(&partition, &image[1 << 20..]).unwrap();
    let output = Command::new("fsck.fat").args(["-n", &partition]).output();
    let output = output.expect("fsck.fat");
    let text = String::from_utf8_lossy(&output.stdout);
    match output.status.success() || text.lines().all(is_expected_after_a_cut) {
        true => Ok(()),
        false => Err(format!("the card is damaged: {text}")),
    }
}

/// Whether what `fsck.fat` says is normal after unplugging the board. The kernel writes in an order
/// (see src/fat/write.rs) in which the power can be cut at any time without losing anything, but
/// depending on the moment it leaves:
///
/// - The two copies of the table with a difference, as one is written after the other.
/// - Clusters that nobody uses, or after the end of a file.
fn is_expected_after_a_cut(line: &str) -> bool {
    let starts = [
        "fsck.fat ",
        "FATs differ but appear to be intact.",
        "  Using first FAT.",
        "Reclaimed ",
        "  Truncating file to ",
        "Free cluster summary uninitialized",
        "Leaving filesystem unchanged.",
        // The name of a file: what is wrong with it comes in the next lines.
        "/",
    ];
    line.is_empty()
        || starts.iter().any(|start| line.starts_with(start))
        || line.starts_with("  File size is ") && line.contains("cluster chain length is > ")
        || line.contains(" files, ") && line.ends_with(" clusters")
}

/// A program that writes where the kernel is.
fn make_intruder() -> Vec<u8> {
    const START: u64 = 0xC000_0000;
    let code: [u32; 3] = [
        0xD2A0_0100, // mov x0, #0x80000
        0xF900_0000, // str x0, [x0]
        0x1400_0000, // b .
    ];
    let mut image = b"\x7FELF\x02\x01\x01".to_vec();
    image.resize(16, 0);
    let half = |image: &mut Vec<u8>, values: &[u16]| {
        values
            .iter()
            .for_each(|value| image.extend(value.to_le_bytes()));
    };
    let long = |image: &mut Vec<u8>, values: &[u64]| {
        values
            .iter()
            .for_each(|value| image.extend(value.to_le_bytes()));
    };
    // Executable, for AArch64, with one segment.
    half(&mut image, &[2, 183, 1, 0]);
    long(&mut image, &[START, 64, 0]);
    half(&mut image, &[0, 0, 64, 56, 1, 0, 0, 0]);
    // To be loaded, and executed.
    half(&mut image, &[1, 0, 5, 0]);
    let size = 4 * code.len() as u64;
    long(&mut image, &[0x1000, START, START, size, size, 0x1000]);
    image.resize(0x1000, 0);
    code.iter()
        .for_each(|word| image.extend(word.to_le_bytes()));
    image
}
