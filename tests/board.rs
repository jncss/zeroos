//! Tests of the program for the computer, `build/zboard`, with boards that are made up here: "make
//! test".

extern crate alloc;

#[allow(dead_code)]
#[path = "../src/crypto.rs"]
mod crypto;
#[allow(dead_code)]
#[path = "../src/update.rs"]
mod update;

use std::{
    collections::HashMap,
    env,
    fs::{self, Permissions},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};
use update::Action;

/// What a board has, and what has been asked for.
#[derive(Default)]
struct State {
    programs: HashMap<String, Vec<u8>>,
    running: Vec<String>,
    orders: Vec<String>,
    requests: u8,
    messages: String,
}

/// A board on this computer.
struct Board {
    /// With the port.
    name: String,
    state: Arc<Mutex<State>>,
}

impl Board {
    fn start(key: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let name = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        thread::spawn(move || {
            for connection in listener.incoming() {
                attend(connection.unwrap(), key, &mut shared.lock().unwrap());
            }
        });
        Self { name, state }
    }

    fn orders(&self) -> Vec<String> {
        self.state.lock().unwrap().orders.clone()
    }
}

fn attend(connection: TcpStream, key: &str, state: &mut State) {
    let mut reader = BufReader::new(connection);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let request: Vec<String> = line.split(' ').map(String::from).collect();
    let (mut size, mut signature) = (0, String::new());
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        match line.trim_end().split_once(": ") {
            Some(("Content-Length", value)) => size = value.parse().unwrap(),
            Some(("X-Signature", value)) => signature = value.into(),
            Some(_) => {}
            None => break,
        }
    }
    let mut content = vec![0; size];
    reader.read_exact(&mut content).unwrap();

    let number = [state.requests; 16];
    let path: Vec<&str> = request[1].split('/').skip(1).collect();
    let (action, mut answer) = match (request[0].as_str(), path.as_slice()) {
        ("GET", ["update"]) => {
            let number = update::to_hex(&number);
            let text = format!("start=1\nstate=usual\nnumber={number}\nread_number={number}\n");
            return send(reader.into_inner(), 200, &text);
        }
        ("PUT", ["update", "programs", file]) => (Action::Program(file), (200, String::new())),
        ("GET", ["programs"]) => (Action::Programs, (200, String::new())),
        ("POST", ["programs", name, "start"]) => (Action::Start(name), (200, String::new())),
        ("POST", ["programs", name, "stop"]) => (Action::Stop(name), (200, String::new())),
        ("GET", ["messages", position]) => {
            let position: usize = position.parse().unwrap();
            let end = state.messages.len();
            let text = &state.messages[position.min(end)..];
            (
                Action::Messages(position),
                (200, format!("{end} 0\n{text}")),
            )
        }
        _ => return send(reader.into_inner(), 404, ""),
    };
    if signature != update::to_hex(&update::sign(key, action, &number, &content)) {
        return send(reader.into_inner(), 403, "");
    }
    state.requests += 1;
    match action {
        Action::Program(file) => {
            state.orders.push(format!("write {file}"));
            let name = file.strip_suffix(".elf").unwrap().to_string();
            let old = state.programs.insert(name, content.clone());
            answer.0 = if old == Some(content) { 200 } else { 201 };
        }
        Action::Start(name) => {
            state.orders.push(format!("start {name}"));
            state.running.push(name.into());
            state.messages += &format!("{name} says\thello\u{1b}!\n");
        }
        Action::Stop(name) => {
            state.orders.push(format!("stop {name}"));
            state.running.retain(|other| other != name);
        }
        Action::Programs => {
            for name in state.programs.keys() {
                let is_running = state.running.contains(name);
                let now = if is_running { "running" } else { "idle" };
                answer.1 += &format!("{name}\t\t{now}\t1\t0\t0\t\n");
            }
        }
        _ => {}
    }
    send(reader.into_inner(), answer.0, &answer.1)
}

fn send(mut connection: TcpStream, code: u16, text: &str) {
    let size = text.len();
    let head = format!("HTTP/1.1 {code} -\r\nContent-Length: {size}\r\n\r\n");
    // Whoever asks may have left.
    let _ = connection.write_all((head + text).as_bytes());
}

/// A directory for a test, which is also the home directory. It is removed in the end.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("zeroos-board-{}-{name}", std::process::id()));
        fs::create_dir_all(path.join(".config/zeroos")).unwrap();
        Self(path)
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        fs::write(self.0.join(path), content).unwrap();
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let tool = env::current_dir().unwrap().join("build/zboard");
        let mut command = Command::new(tool);
        command
            .args(arguments)
            .current_dir(&self.0)
            .env("HOME", &self.0);
        command
    }

    /// Returns what it says, or the error.
    fn run(&self, arguments: &[&str]) -> Result<String, String> {
        let output = self.command(arguments).output().unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        match output.status.success() {
            true => Ok(text(&output.stdout)),
            false => Err(text(&output.stderr)),
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The start of an executable, which is all that the computer looks at.
fn program(start: u64) -> Vec<u8> {
    let mut image = b"\x7FELF".to_vec();
    image.resize(24, 0);
    image.extend(start.to_le_bytes());
    image
}

const START: u64 = 0xC000_0000;

#[test]
fn programs_go_to_all_the_boards_of_the_project() {
    let home = Home::new("all");
    let (one, two) = (Board::start("the key"), Board::start("the key"));
    home.write(".config/zeroos/update.key", "the key\n");
    home.write(
        "boards.txt",
        format!("# mine\n{}\n\n{} # the other\n", one.name, two.name),
    );
    home.write("lamp.elf", program(START));

    let text = home.run(&["install", "lamp.elf"]).unwrap();
    assert_eq!(text.matches("lamp: written").count(), 2, "{text}");
    for board in [&one, &two] {
        assert!(text.contains(&format!("{}:\n", board.name)), "{text}");
        assert_eq!(board.orders(), ["write lamp.elf", "start lamp"]);
    }
    // Again, only to one of them: it was running.
    let text = home
        .run(&["install", "lamp.elf", "--board", &two.name])
        .unwrap();
    assert!(text.contains("lamp: no changes"), "{text}");
    assert_eq!(one.orders().len(), 2);
    assert_eq!(
        two.orders()[2..],
        ["write lamp.elf", "stop lamp", "start lamp"]
    );
}

#[test]
fn a_board_that_fails_does_not_stop_the_others() {
    let home = Home::new("fails");
    let (bad, good) = (Board::start("another key"), Board::start("the key"));
    home.write(".config/zeroos/update.key", "the key");
    home.write("lamp.elf", program(START));
    let boards = ["--board", &bad.name, "--board", &good.name];
    let error = home
        .run(&[&["install", "lamp.elf"], &boards[..]].concat())
        .unwrap_err();
    assert!(error.contains("the key is not the one"), "{error}");
    assert!(error.contains("1 of 2 boards have failed"), "{error}");
    assert!(bad.orders().is_empty());
    assert_eq!(good.orders(), ["write lamp.elf", "start lamp"]);
    // What is only for one board.
    let error = home
        .run(&[&["logs", "logs"], &boards[..]].concat())
        .unwrap_err();
    assert!(error.contains("choose only one board"), "{error}");
}

#[test]
fn each_board_can_have_its_own_key() {
    let home = Home::new("keys");
    let board = Board::start("its own key");
    let error = home.run(&["programs", "--board", &board.name]).unwrap_err();
    assert!(error.contains("there is no key for"), "{error}");
    home.write(".config/zeroos/update.key", "the key");
    assert!(home.run(&["programs", "--board", &board.name]).is_err());
    home.write(".config/zeroos/127.0.0.1.key", "its own key");
    home.run(&["programs", "--board", &board.name]).unwrap();
    home.write("other.key", "the key");
    let arguments = ["programs", "--board", &board.name, "--key", "other.key"];
    assert!(home.run(&arguments).is_err());
}

#[test]
fn messages_of_several_boards_tell_whose_they_are() {
    let home = Home::new("messages");
    let boards = [Board::start("the key"), Board::start("the key")];
    for board in &boards {
        board.state.lock().unwrap().messages = "from before\n".into();
    }
    home.write(".config/zeroos/update.key", "the key");
    home.write(
        "boards.txt",
        format!("{}\n{}\n", boards[0].name, boards[1].name),
    );
    home.write("lamp.elf", program(START));
    let mut command = home.command(&["install", "--watch", "lamp.elf"]);
    let mut tool = command.stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(tool.stdout.take().unwrap()).lines();
    let mut wanted: Vec<String> = boards
        .iter()
        .map(|board| format!("{}  lamp says hello?!", board.name))
        .collect();
    while !wanted.is_empty() {
        let line = lines.next().expect("it has ended").unwrap();
        assert!(!line.contains("from before"), "{line}");
        wanted.retain(|wanted| wanted.split_whitespace().ne(line.split_whitespace()));
    }
    tool.kill().unwrap();
    tool.wait().unwrap();
}

#[test]
fn what_is_not_a_program_is_not_sent() {
    let home = Home::new("wrong");
    let board = Board::start("the key");
    home.write(".config/zeroos/update.key", "the key");
    home.write("linux.elf", program(0x20_0000));
    home.write("text.elf", "hello");
    home.write("bad name.elf", program(START));
    for file in ["linux.elf", "text.elf", "bad name.elf", "missing.elf"] {
        assert!(
            home.run(&["install", file, "--board", &board.name])
                .is_err(),
            "{file}"
        );
    }
    assert!(board.orders().is_empty());
}

#[test]
fn a_folder_without_a_program_is_told() {
    let home = Home::new("folder");
    let board = Board::start("the key");
    home.write(".config/zeroos/update.key", "the key");
    let install = || {
        let mut command = home.command(&["install", "--board", &board.name]);
        let path = env::var("PATH").unwrap();
        command.env("PATH", format!("{}:{path}", home.0.display()));
        let output = command.output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let (is_done, text) = install();
    assert!(!is_done && text.contains("it has no Cargo.toml"), "{text}");

    // The kernel, which does not go where the programs do. Cargo is a made-up one.
    home.write("Cargo.toml", "");
    home.write("kernel", program(0x8_0000));
    let message = format!("{{\"executable\":\"{}/kernel\"}}", home.0.display());
    home.write("cargo", format!("#!/bin/sh\necho '{message}'\n"));
    let cargo = home.0.join("cargo");
    fs::set_permissions(cargo, Permissions::from_mode(0o755)).unwrap();
    let (is_done, text) = install();
    let expected = "is not the folder of a program for ZeroOS: what it builds, \"kernel\"";
    assert!(!is_done && text.contains(expected), "{text}");
    assert!(board.orders().is_empty());

    home.write("kernel", program(START));
    let (is_done, text) = install();
    assert!(is_done, "{text}");
    assert!(!board.orders().is_empty());
}

#[test]
fn projects_are_created_once() {
    let home = Home::new("new");
    home.run(&[
        "new",
        "lamp",
        "--board",
        "kitchen.local",
        "--board",
        "garage.local",
    ])
    .unwrap();
    let read = |path: &str| fs::read_to_string(home.0.join("lamp").join(path)).unwrap();
    assert!(read("boards.txt").ends_with("\nkitchen.local\ngarage.local\n"));
    assert!(read("Cargo.toml").contains("name = \"lamp\""));
    assert!(!read("Cargo.toml").contains("{name}"));
    assert!(Path::new(&home.0).join("lamp/.cargo/config.toml").is_file());
    assert!(home.run(&["new", "lamp"]).is_err());
    for name in ["1st", "programs", "../lamp2", "làmpada", ""] {
        assert!(home.run(&["new", name]).is_err(), "{name}");
    }
}
