//! What needs a network: programs that use it, and the computer managing the board with
//! `build/zboard`.

use crate::{
    Board, Check, KERNEL, build_outside, check_card, copy, copy_out, new_card, read, remove,
    router::Router, try_copy,
};
use std::{
    fs,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    process::Command,
    sync::{Arc, Mutex, atomic::Ordering::Relaxed},
    thread,
    time::Duration,
};

/// Name of the boards here. It is not that of any real one: `zboard` looks for it in the network of
/// this computer after changing the settings.
pub const NAME: &str = "net.hostname=zeroos-emulator\n";
/// Key of these boards.
const KEY: &str = "00112233445566778899aabbccddeeff";
pub const ADMIN: u16 = 88;

/// A program that uses the examples "server" and "web", which are running on the same board.
const INSIDE: &str = r#"
#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use programs::{Error, http::Request, net::{self, Connection, Ipv4Addr, Name, Watch}, println, sleep_ms};

programs::program!(main);

fn main() -> Result<(), Error> {
    // Until the board has its name, and the others are listening.
    while Connection::open("zeroos-emulator.local", 8081).is_err()
        || Connection::open("localhost", 8080).is_err()
    {
        sleep_ms(100);
    }
    let sent: Vec<u8> = (0..300_000_u32).map(|number| (number * 7 >> 3) as u8).collect();
    for name in ["localhost", "127.0.0.1", "192.168.77.50", "zeroos-emulator.local"] {
        let mut connection = Connection::open(name, 8081)?;
        let (address, _) = connection.remote()?;
        // It says hello first.
        let mut hello = [0; 28];
        let count = connection.receive(&mut hello)?;
        assert!(hello[..count].ends_with(b"everything.\n"));
        let mut back: Vec<u8> = Vec::new();
        for part in sent.chunks(4096) {
            connection.send(part)?;
            let mut buffer = [0; 4096];
            let end = back.len() + part.len();
            while back.len() < end {
                let count = connection.receive(&mut buffer)?;
                back.extend(&buffer[..count]);
            }
        }
        assert!(back == sent);
        let answer = Request::get(&alloc::format!("http://{name}:8080/")).send()?;
        println!("{name}: {} bytes back from {address}, and the web says {}", back.len(), answer.status);
    }
    println!("nobody at 8084: {:?}", Connection::open("localhost", 8084).err().ok_or(Error::Invalid)?);

    // Another name, and connections that are not waited for.
    let name = Name::open("lamp.local")?;
    assert_eq!(Name::open("LAMP").err(), Some(Error::InUse));
    assert_eq!(Name::open("lamp.home").err(), Some(Error::Invalid));
    while net::resolve("lamp.local") != Ok(Ipv4Addr::LOCALHOST) {
        sleep_ms(100);
    }
    let mut open = Connection::start(Ipv4Addr::LOCALHOST, 8081)?;
    let mut closed = Connection::start(Ipv4Addr::LOCALHOST, 8084)?;
    let answers = [&open, &closed].map(|connection| {
        net::wait_any(&[Watch::send(connection)], 5_000).is_ok_and(|ready| ready[0].send)
    });
    assert_eq!(answers, [true; 2]);
    assert_eq!(open.send_some(b"hello"), Ok(5));
    assert_eq!(closed.send_some(b"hello"), Err(Error::Refused));
    drop(name);
    assert!(Name::open("lamp").is_ok());
    println!("the other name and the connections are right");
    Ok(())
}
"#;

pub fn programs(directory: &str) -> Check {
    let site = serve(|mut visitor| {
        let request = read_head(&mut visitor);
        let is_right = request.starts_with("GET / HTTP/1.0\r\nHost: example.com\r\n");
        let code = if is_right { "200 OK" } else { "400 Wrong" };
        let _ = write!(visitor, "HTTP/1.0 {code}\r\n\r\n{}", "x".repeat(100_000));
    });
    let router = Router::start(&[8080, 8081, 8083, ADMIN], &[(80, site)]);
    let settings =
        "programs.startup=client,web,server,offline,inside\nprograms.no-network=offline\n";
    let card = new_card(directory, &format!("{NAME}{settings}"));
    for (name, file) in [
        ("client", "client"),
        ("web", "web"),
        ("server", "server"),
        ("offline", "client"),
    ] {
        let file = format!("build/examples/{file}.elf");
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let inside = format!("{directory}/inside.elf");
    fs::write(&inside, build_outside("inside", Some(INSIDE))?).unwrap();
    copy(&card, &inside, "programs/inside.elf");
    let mut board = Board::start_with_network(directory, &card, &router);
    board.wait(
        20,
        "net",
        "IP address 192.168.77.50/24, gateway 192.168.77.1",
    )?;
    board.wait(20, "net", "name zeroos-emulator.local")?;
    board.wait(20, "time", "20")?;
    board.wait(20, "client |", "example.com says HTTP/1.0 200 OK, 1000")?;
    board.wait(20, "offline |", "the program is not allowed to use it")?;
    board.wait(20, "web |", "Waiting for visits")?;
    board.wait(20, "server |", "Waiting for connections")?;

    // Each one from another program of the same board.
    for name in [
        "localhost",
        "127.0.0.1",
        "192.168.77.50",
        "zeroos-emulator.local",
    ] {
        let text = format!("{name}: 300000 bytes back from 192.168.77.50, and the web says 200");
        board.wait(20, "inside |", &text)?;
    }
    board.wait(20, "inside |", "nobody at 8084: Refused")?;
    board.wait(20, "net", "name lamp.local, for a program")?;
    board.wait(
        20,
        "inside |",
        "the other name and the connections are right",
    )?;

    let web = router.address(8080);
    expect_in(&get(&web, "GET", "/")?, "The count is 0")?;
    expect_in(&get(&web, "POST", "/add")?, "303")?;
    expect_in(&get(&web, "GET", "/")?, "The count is 1")?;
    expect_in(&get(&web, "GET", "/other")?, "404")?;
    repeat(&router.address(8081))?;
    // Nobody is there, and without a password there is no administration page.
    for port in [8083, ADMIN] {
        if get(&router.address(port), "GET", "/").is_ok_and(|answer| !answer.is_empty()) {
            return Err(format!("somebody answers at port {port}"));
        }
    }
    board.expect_not("FATAL ")
}

/// Sends a lot to the example "server", while it sends it back.
fn repeat(address: &str) -> Check {
    let text = |error: std::io::Error| format!("server: {error}");
    let sent: Vec<u8> = (0..300_000_u32)
        .map(|number| (number * 7 >> 3) as u8)
        .collect();
    let mut connection = connect(address).map_err(text)?;
    let greeting = b"Hello! I repeat everything.\n";
    let mut received = vec![0; greeting.len() + sent.len()];
    let mut writer = connection.try_clone().map_err(text)?;
    let content = sent.clone();
    let writer = thread::spawn(move || writer.write_all(&content));
    connection.read_exact(&mut received).map_err(text)?;
    writer.join().unwrap().map_err(text)?;
    match received.strip_prefix(greeting) == Some(&sent) {
        true => Ok(()),
        false => Err("server: it does not repeat what it receives".into()),
    }
}

/// Many people at once in the example "chat", and one of them does not read.
pub fn clients(directory: &str) -> Check {
    const PEOPLE: usize = 40;
    let text = |error: std::io::Error| format!("chat: {error}");
    let router = Router::start(&[8082, 8080, ADMIN], &[]);
    let account = "admin.user=somebody\nadmin.password=made-up password\n";
    let settings = format!("{NAME}{account}programs.startup=chat,web\n");
    let card = new_card(directory, &settings);
    for name in ["chat", "web"] {
        let file = format!("build/examples/{name}.elf");
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let mut board = Board::start_with_network(directory, &card, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;
    let hello = "Hello! What you write goes to the others.\n";
    let arrive = || {
        let mut person = connect(&router.address(8082))?;
        expect_text(&mut person, hello)?;
        Ok(person)
    };
    let people = (0..PEOPLE).map(|_| arrive());
    let mut people = people.collect::<Result<Vec<_>, _>>().map_err(text)?;
    board.wait(10, "chat |", &format!("{PEOPLE} here now"))?;
    for writer in [0, PEOPLE / 2, PEOPLE - 1] {
        let line = format!("I am {writer}\n");
        // In two parts.
        let (first, second) = line.split_at(3);
        people[writer].write_all(first.as_bytes()).map_err(text)?;
        thread::sleep(Duration::from_millis(50));
        people[writer].write_all(second.as_bytes()).map_err(text)?;
        for (number, person) in people.iter_mut().enumerate() {
            if number != writer {
                expect_text(person, &line).map_err(text)?;
            }
        }
    }
    // They do not take up everything: the others, and the page of the board, still answer.
    expect_in(&get(&router.address(8080), "GET", "/")?, "The count is 0")?;
    expect_in(&get(&router.address(ADMIN), "GET", "/")?, "200 OK")?;

    people.truncate(2);
    board.wait(10, "chat |", " 2 here now")?;
    router.are_deaf.store(true, Relaxed);
    let _deaf = connect(&router.address(8082)).map_err(text)?;
    board.wait(10, "chat |", " 3 here now")?;
    // The first one writes a lot, as fast as the second one reads it. The third one does not read.
    let lines = ("x".repeat(900) + "\n").repeat(30);
    let left = || board.output().matches(" 2 here now").count() == 3;
    for _ in 0..40 {
        people[0].write_all(lines.as_bytes()).map_err(text)?;
        expect_text(&mut people[1], &lines).map_err(text)?;
        if left() {
            break;
        }
    }
    if !left() {
        return board.fail("2 here now, for the third time");
    }
    board.expect_not("FATAL ")
}

fn expect_text(peer: &mut TcpStream, expected: &str) -> std::io::Result<()> {
    let mut received = vec![0; expected.len()];
    peer.read_exact(&mut received)?;
    match received == expected.as_bytes() {
        true => Ok(()),
        false => Err(std::io::Error::other("it is not what the other one wrote")),
    }
}

pub fn computer(directory: &str) -> Check {
    let orders = Arc::new(Mutex::new(Vec::new()));
    let broker = {
        let orders = orders.clone();
        serve(move |visitor| {
            let _ = attend_mqtt(visitor, &orders);
        })
    };
    let router = Router::start(&[ADMIN], &[(1883, broker)]);
    let settings = format!("{NAME}update.key={KEY}\nprograms.startup=hello\n");
    let card = new_card(directory, &settings);
    let mut board = Board::start_with_network(directory, &card, &router);
    let computer = Computer::new(directory, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;

    // A new program, which needs a file.
    let zboard = |arguments: &[&str]| computer.zboard(arguments);
    zboard(&["install", "build/examples/mqtt.elf"])?;
    board.wait(20, "mqtt |", "Write the server and the name")?;
    // What the board could not run does not take its place.
    let mut newer = fs::read("build/examples/mqtt.elf").unwrap();
    let owner = newer.windows(8).position(|part| part == b"ZeroOS\0\0");
    newer[owner.ok_or("the program does not have its version")? + 8] = 200;
    fs::create_dir_all(format!("{directory}/newer")).unwrap();
    let newer_file = format!("{directory}/newer/mqtt.elf");
    fs::write(&newer_file, newer).unwrap();
    match zboard(&["install", &newer_file]) {
        Ok(_) => return Err("the board takes a program that it cannot run".into()),
        Err(error) => expect_in(&error, "newer ZeroOS")?,
    }
    let files = format!("{directory}/files");
    fs::create_dir_all(format!("{files}/mqtt")).unwrap();
    let file = format!("{files}/mqtt/mqtt.txt");
    fs::write(&file, "server=broker.example\nname=lamp\n").unwrap();
    expect_in(&zboard(&["files", &files])?, "mqtt/mqtt.txt")?;
    zboard(&["files", &files, "send", "mqtt/mqtt.txt"])?;
    zboard(&["programs", "start", "mqtt"])?;
    board.wait(20, "mqtt |", "Connected to broker.example")?;
    // The broker has sent an order as soon as it could.
    wait_for("the answer to the order", || {
        let orders = orders.lock().unwrap();
        let has = |order: &str| orders.iter().any(|other| other == order);
        has("lamp/status online") && has("lamp/led ON")
    })?;
    expect_in(&zboard(&["programs"])?, "running for")?;
    zboard(&["programs", "stop", "mqtt"])?;
    expect_in(&zboard(&["programs"])?, "stopped")?;

    // What it has now is what was sent.
    fs::remove_file(&file).unwrap();
    zboard(&["files", &files, "get", "mqtt"])?;
    let content = fs::read_to_string(&file).map_err(|error| error.to_string())?;
    expect_in(&content, "name=lamp")?;
    zboard(&["programs", "remove", "mqtt"])?;
    if zboard(&["programs"])?.contains("mqtt") {
        return Err("mqtt is still there".into());
    }

    // One in Lua: what runs it is another program, which here is the example "hello".
    let script = format!("{directory}/lamp.lua");
    fs::write(&script, "print 'lamp'\n").unwrap();
    expect_in(&zboard(&["install", &script])?, "lamp: written")?;
    board.wait(10, "lamp", "written, 13 bytes")?;
    board.wait(10, "lamp", "programs/lua.elf is missing")?;
    let interpreter = format!("{directory}/lua.elf");
    fs::copy("build/examples/hello.elf", &interpreter).unwrap();
    zboard(&["install", &interpreter])?;
    zboard(&["programs", "restart", "lamp.lua"])?;
    board.wait(10, "lamp |", "Hello, world!")?;
    // There cannot be two with the same name.
    let native = format!("{directory}/lamp.elf");
    fs::copy("build/examples/hello.elf", &native).unwrap();
    match zboard(&["install", &native]) {
        Ok(_) => return Err("there are two programs with the same name".into()),
        Err(error) => expect_in(&error, "already a program in lamp.lua")?,
    }
    fs::write(&script, b"\x1bLua").unwrap();
    match zboard(&["install", &script]) {
        Ok(_) => return Err("something that is not a text is taken as Lua".into()),
        Err(error) => expect_in(&error, "it is not a text in Lua")?,
    }
    // With a directory, which goes whole, also from one of its modules.
    let garden = format!("{directory}/garden");
    fs::create_dir_all(format!("{garden}/parts")).unwrap();
    fs::create_dir_all(format!("{garden}/.git")).unwrap();
    let put = |path: &str, text: &str| fs::write(format!("{garden}/{path}"), text).unwrap();
    put(".git/HEAD", "x");
    put("parts/valve.lua", "return 1\n");
    match zboard(&["install", &garden]) {
        Ok(_) => return Err("a directory without main.lua is taken as a program".into()),
        Err(error) => expect_in(&error, "it has no main.lua")?,
    }
    put("main.lua", "require 'parts.valve'\n");
    put("page.html", "<p>");
    expect_in(&zboard(&["install", &garden])?, "garden: written")?;
    board.wait(10, "garden", "written, 3 files, ")?;
    board.wait(10, "garden |", "Hello, world!")?;
    expect_in(
        &zboard(&["install", &format!("{garden}/main.lua")])?,
        "garden: no changes",
    )?;
    // One that is not there any more goes away from the board too.
    fs::remove_file(format!("{garden}/page.html")).unwrap();
    put("parts/valve.lua", "return 2\n");
    expect_in(&zboard(&["install", &garden])?, "garden: written")?;
    board.wait(10, "garden", "written, 2 files, ")?;
    put("parts/valve.lua", "\0");
    match zboard(&["install", &garden]) {
        Ok(_) => return Err("a module that is not a text is taken as Lua".into()),
        Err(error) => expect_in(&error, "parts/valve.lua: it is not a text in Lua")?,
    }
    fs::write(&script, "print 'lamp'\n").unwrap();
    let another = format!("{directory}/garden.lua");
    fs::copy(&script, &another).unwrap();
    match zboard(&["install", &another]) {
        Ok(_) => return Err("there are two programs with the same name".into()),
        Err(error) => expect_in(&error, "already a program in garden: remove it first")?,
    }
    zboard(&["programs", "remove", "garden", "lamp"])?;
    zboard(&["programs", "remove", "lua"])?;
    if zboard(&["programs"])?.contains("lamp") {
        return Err("lamp is still there".into());
    }

    let logs = format!("{directory}/logs");
    fs::create_dir_all(&logs).unwrap();
    zboard(&["logs", &logs])?;
    let logs = fs::read_dir(&logs).unwrap().map(|file| {
        let content = fs::read(file.unwrap().path()).unwrap();
        String::from_utf8_lossy(&content).into_owned()
    });
    expect_in(&logs.collect::<String>(), "Connected to broker.example")?;

    // Somebody with another key.
    let other = format!("{directory}/other.key");
    fs::write(&other, KEY.replace("00", "01")).unwrap();
    let stranger = Computer {
        key: other,
        ..computer
    };
    match stranger.zboard(&["programs", "stop", "hello"]) {
        Ok(_) => return Err("the board obeys whoever has another key".into()),
        Err(error) => expect_in(&error, "the key is not the one")?,
    }
    board.expect_not("FATAL ")
}

pub fn kernel(directory: &str) -> Check {
    let router = Router::start(&[ADMIN], &[]);
    let card = new_card(directory, &format!("{NAME}update.key={KEY}\n"));
    let mut board = Board::start_with_network(directory, &card, &router);
    let computer = Computer::new(directory, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;

    // The same kernel, with something else to say.
    let said = "connected to the cable of the emulator";
    let better = format!("{directory}/better.img");
    fs::write(
        &better,
        changed(said, "CONNECTED to the cable of the emulator"),
    )
    .unwrap();
    let answer = board.during(|_| {}, || computer.zboard(&["update", &better]))?;
    expect_in(&answer, "kernel: updated")?;
    board.expect("      ", "trial", "new kernel; unless confirmed")?;
    board.expect("      ", "net", "CONNECTED")?;
    board.wait(10, "trial", "new kernel confirmed")?;
    expect_in(&read(&card, "config.txt")?, "kernel=system/kernel-b.img")?;
    let answer = computer.zboard(&["update", &better])?;
    expect_in(&answer, "the board was already up to date")?;

    // The examples, each thing in its place.
    let source = format!("{directory}/web.rs");
    fs::write(&source, "// another web").unwrap();
    let example = "build/examples/time.elf";
    let answer = computer.zboard(&["update", &better, "examples", example, &source])?;
    expect_in(&answer, "example web.rs: written")?;
    if answer.contains("time.elf") || read(&card, "examples/src/web.rs")? != "// another web" {
        return Err(format!("the examples are not as they should be:\n{answer}"));
    }

    // Now one that cannot be reached. Nobody waits here for the 3 minutes that it has: the board is
    // unplugged, which has to be the same.
    let worse = format!("{directory}/worse.img");
    fs::write(&worse, changed("zeroos.cable", "zeroos.cord!")).unwrap();
    let cut = cut_during_the_next_trial(&board);
    match board.during(cut, || computer.zboard(&["update", &worse])) {
        Ok(_) => return Err("a kernel that cannot be reached has been confirmed".into()),
        Err(error) => expect_in(&error, "the board has gone back to the usual one")?,
    }
    board.expect("      ", "net", "CONNECTED")?;
    expect_in(&read(&card, "config.txt")?, "kernel=system/kernel-b.img")?;
    board.expect_not("FATAL ")
}

/// A card from when there was 1 MiB for each kernel.
pub fn old_card(directory: &str) -> Check {
    const OLD_SIZE: usize = 1 << 20;
    const NEW_SIZE: usize = 3 << 19;
    let router = Router::start(&[ADMIN], &[]);
    let card = new_card(directory, &format!("{NAME}update.key={KEY}\n"));
    let file = format!("{directory}/kernel-copy.img");
    let places = ["system/kernel-a.img", "system/kernel-b.img"];
    let mut kernel = fs::read(KERNEL).unwrap();
    kernel.resize(OLD_SIZE, 0);
    fs::write(&file, &kernel).unwrap();
    places.iter().for_each(|place| copy(&card, &file, place));
    // Less than 1 MiB is left free.
    let filler = format!("{directory}/filler.bin");
    let fillers = [32, 16, 8, 4, 2, 1].map(|size| (size, format!("filler-{size}.bin")));
    for (size, name) in &fillers {
        fs::write(&filler, vec![1; size << 20]).unwrap();
        try_copy(&card, &filler, name);
    }
    let sizes = || {
        places.map(|place| {
            copy_out(&card, place, &file);
            fs::metadata(&file).unwrap().len() as usize
        })
    };

    let mut board = Board::start_with_network(directory, &card, &router);
    let computer = Computer::new(directory, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;
    let said = "connected to the cable of the emulator";
    let image = format!("{directory}/new.img");
    let update = |board: &mut Board, new: &str, size: usize| {
        let mut content = changed(said, new);
        // What comes after the kernel is not used.
        content.resize(content.len().max(size), 7);
        fs::write(&image, content).unwrap();
        board.during(|_| {}, || computer.zboard(&["update", &image]))
    };
    // It fits where the old one was.
    let answer = update(&mut board, "CONNECTED to the cable of the emulator", 0)?;
    expect_in(&answer, "kernel: updated")?;
    if sizes() != [OLD_SIZE; 2] {
        return Err(format!("without room, the kernels have {:?}", sizes()));
    }
    board.wait(10, "trial", "new kernel confirmed")?;
    // And this one does not, so nothing changes.
    let large = 1_200_000;
    match update(&mut board, "Connected to the cable of the emulator", large) {
        Ok(_) => return Err("there was no room for the kernel".into()),
        Err(error) => expect_in(&error, "no space left")?,
    }
    expect_in(&read(&card, "config.txt")?, "kernel=system/kernel-b.img")?;

    drop(board);
    check_card(directory, &card)?;
    fillers.iter().for_each(|(_, name)| remove(&card, name));
    let mut board = Board::start_with_network(directory, &card, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;
    let mut expected = [OLD_SIZE; 2];
    for (place, new) in [(0, "Connected"), (1, "cONNECTED")] {
        let new = format!("{new} to the cable of the emulator");
        let answer = update(&mut board, &new, large)?;
        expect_in(&answer, "kernel: updated")?;
        board.expect("      ", "net", &new)?;
        board.wait(10, "trial", "new kernel confirmed")?;
        expected[place] = NEW_SIZE;
        if sizes() != expected {
            return Err(format!("the kernels have {:?}", sizes()));
        }
    }
    expect_in(&read(&card, "config.txt")?, "kernel=system/kernel-b.img")?;
    match update(&mut board, said, NEW_SIZE + 1) {
        Ok(_) => return Err("a kernel that is too large has been sent".into()),
        Err(error) => expect_in(&error, "to 1536 KiB")?,
    }
    board.expect_not("FATAL ")?;
    drop(board);
    check_card(directory, &card)
}

pub fn settings(directory: &str) -> Check {
    let router = Router::start(&[ADMIN], &[]);
    let usual = format!("{NAME}update.key={KEY}\n");
    let card = new_card(directory, &usual);
    let mut board = Board::start_with_network(directory, &card, &router);
    let computer = Computer::new(directory, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;

    let file = format!("{directory}/new.txt");
    let network = "wifi.country=ES\nwifi.ssid=my-network\nwifi.password=12345678\n";
    let send = |settings: &str| {
        fs::write(&file, format!("{network}{usual}{settings}")).unwrap();
        computer.zboard(&["settings", &file])
    };
    let answer = board.during(|_| {}, || send("time.zone=Europe/Madrid\n"))?;
    expect_in(&answer, "settings updated")?;
    board.wait(10, "trial", "new settings confirmed")?;
    expect_in(&read(&card, "settings.txt")?, "time.zone=Europe/Madrid")?;

    // The board does not even try these.
    match send("time.zone=Nowhere\n") {
        Ok(_) => return Err("the board has accepted wrong settings".into()),
        Err(error) => expect_in(&error, "the board refuses")?,
    }
    // And these are lost with the power.
    let cut = cut_during_the_next_trial(&board);
    let result = board.during(cut, || send("time.zone=Europe/Lisbon\n"));
    if result.is_ok() || read(&card, "settings.txt")?.contains("Lisbon") {
        return Err("the settings have stayed without being confirmed".into());
    }
    board.expect_not("FATAL ")
}

/// For `Board::during`: unplugs the board when it starts to try something out.
fn cut_during_the_next_trial(board: &Board) -> impl FnMut(&mut Board) + use<> {
    let usual = board.starts();
    move |board| {
        if board.starts() == usual + 1 && board.has("", "trial", "unless confirmed") {
            board.cut_power();
        }
    }
}

/// A computer with the key of a board.
struct Computer {
    board: String,
    key: String,
}

impl Computer {
    fn new(directory: &str, router: &Router) -> Self {
        let key = format!("{directory}/board.key");
        fs::write(&key, KEY).unwrap();
        Self {
            board: router.address(ADMIN),
            key,
        }
    }

    /// What it says, also if it fails.
    fn zboard(&self, arguments: &[&str]) -> Result<String, String> {
        let mut command = Command::new("build/zboard");
        command.args(["--board", &self.board, "--key", &self.key]);
        let output = command.args(arguments).output().expect("build/zboard");
        let text = [output.stdout, output.stderr].concat();
        let text = String::from_utf8_lossy(&text).into_owned();
        match output.status.success() {
            true => Ok(text),
            false => Err(format!("zboard {}: {text}", arguments.join(" "))),
        }
    }
}

/// The kernel with another text of the same size.
pub fn changed(old: &str, new: &str) -> Vec<u8> {
    assert_eq!(old.len(), new.len());
    let mut image = fs::read(KERNEL).expect(KERNEL);
    let mut places = image.windows(old.len());
    let place = places.position(|part| part == old.as_bytes()).expect(old);
    image[place..place + new.len()].copy_from_slice(new.as_bytes());
    image
}

/// Starts a server of this computer, and returns its port.
fn serve(attend: impl Fn(TcpStream) + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for visitor in listener.incoming() {
            attend(visitor.unwrap());
        }
    });
    port
}

/// An MQTT server for a single client, which is asked to turn on its LED. What it publishes is left
/// in `orders`.
fn attend_mqtt(mut client: TcpStream, orders: &Mutex<Vec<String>>) -> std::io::Result<()> {
    loop {
        let mut head = [0; 2];
        client.read_exact(&mut head)?;
        // The size goes in groups of 7 bits.
        let (mut size, mut byte, mut shift) = (usize::from(head[1] & 127), head[1], 0);
        while byte & 128 != 0 {
            let mut next = [0];
            client.read_exact(&mut next)?;
            byte = next[0];
            shift += 7;
            size |= usize::from(byte & 127) << shift;
        }
        let mut packet = vec![0; size];
        client.read_exact(&mut packet)?;
        match head[0] >> 4 {
            1 => client.write_all(&[0x20, 2, 0, 0])?,
            3 => {
                let end = 2 + usize::from(u16::from_be_bytes([packet[0], packet[1]]));
                let parts = [&packet[2..end], &packet[end..]].map(String::from_utf8_lossy);
                orders.lock().unwrap().push(parts.join(" "));
            }
            8 => {
                client.write_all(&[0x90, 3, packet[0], packet[1], 0])?;
                let topic = &packet[4..packet.len() - 1];
                let size = topic.len() as u8;
                client.write_all(&[0x30, size + 4, 0, size])?;
                client.write_all(&[topic, b"ON"].concat())?;
            }
            12 => client.write_all(&[0xD0, 0])?,
            _ => return Ok(()),
        }
    }
}

fn connect(address: &str) -> std::io::Result<TcpStream> {
    let connection = TcpStream::connect(address)?;
    connection.set_read_timeout(Some(Duration::from_secs(20)))?;
    connection.set_write_timeout(Some(Duration::from_secs(20)))?;
    Ok(connection)
}

/// The whole answer to an HTTP request.
pub fn get(address: &str, method: &str, path: &str) -> Result<String, String> {
    let exchange = || {
        let mut connection = connect(address)?;
        write!(
            connection,
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n"
        )?;
        let mut answer = Vec::new();
        connection.read_to_end(&mut answer)?;
        let _ = connection.shutdown(Shutdown::Both);
        Ok(String::from_utf8_lossy(&answer).into_owned())
    };
    exchange().map_err(|error: std::io::Error| format!("{method} {path}: {error}"))
}

fn read_head(visitor: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") && visitor.read_exact(&mut byte).is_ok() {
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into()
}

fn expect_in(text: &str, part: &str) -> Check {
    match text.contains(part) {
        true => Ok(()),
        false => Err(format!("there is no {part:?} in:\n{text}")),
    }
}

fn wait_for(what: &str, is_done: impl Fn() -> bool) -> Check {
    for _ in 0..200 {
        if is_done() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(format!("{what} has not arrived"))
}
