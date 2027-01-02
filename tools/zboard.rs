//! Talks to the boards through the network, from the computer. `make` uses it inside the project:
//!
//! - `make update` sends the kernel, the programs and the examples. It
//!   confirms the kernel when it works.
//! - `make settings` sends `build/sdcard/settings.txt`, and confirms it when
//!   the board connects with it.
//! - `make programs` shows how the programs are, and starts, stops or
//!   removes them.
//! - `make files` lists what the programs have saved, and brings, sends or
//!   removes it.
//! - `make watch` shows the messages of the board as they come out.
//! - `make logs` brings the log.
//! - `make restart` restarts the board.
//!
//! It can also be installed, to make programs without the project: `zboard new` creates one, and
//! `zboard install` builds it and sends it. See `docs/en/projects.md`.
//!
//! See `src/update.rs`.

extern crate alloc;

#[allow(dead_code)]
#[path = "../src/crypto.rs"]
mod crypto;
#[allow(dead_code)]
#[path = "../src/settings/lines.rs"]
mod lines;
#[allow(dead_code)]
#[path = "../src/update.rs"]
mod update;

use std::{
    borrow::Cow,
    env, fs,
    io::{self, IsTerminal, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};
use update::{Action, Number};

const TIMEOUT: Duration = Duration::from_secs(10);
/// A kernel that works connects to the Wi-Fi in a few seconds. One that does not is replaced
/// by the usual one after 3 minutes.
const MAX_WAIT: Duration = Duration::from_secs(300);

/// A program stops at once, unless it is in the middle of something with the card.
const MAX_STOP: Duration = Duration::from_secs(20);

/// Largest answer: a file of the log, with room to spare.
const MAX_ANSWER: u64 = 1 << 20;

const USAGE: &str = "usage:
  zboard new <program> [--board <board>]...
  zboard install [--watch] [<program file or directory>]
  zboard programs [start|stop|restart <program>]
  zboard programs remove <program>...
  zboard watch
  zboard restart
  zboard files <directory> [get <program>[/<file>]]
  zboard files <directory> [send|remove <program>/<file>]
  zboard logs <directory>
  zboard settings <settings file>
  zboard update <kernel file> [<program file>...] [examples <example file>...]

  --board <board>  name or address of the board. Without it, those in boards.txt or, if there is
                   no such file, zeroos.local. install, programs, watch and restart accept several
  --key <file>     key of the board. Without it, ~/.config/zeroos/<board>.key or, if there is no
                   such file, ~/.config/zeroos/update.key";

/// The board, if nobody says which one.
const DEFAULT_BOARD: &str = "zeroos.local";

/// Where a project says which are its boards.
const BOARDS_FILE: &str = "boards.txt";

/// Where the programs start in memory. See `programs/program.ld`.
const PROGRAM_START: u64 = 0xC000_0000;

/// The files of a new project. `{name}` is replaced with the name of the program.
const TEMPLATE: [(&str, &str); 9] = [
    ("Cargo.toml", include_str!("template/manifest.toml")),
    (
        "rust-toolchain.toml",
        include_str!("template/rust-toolchain.toml"),
    ),
    (".cargo/config.toml", include_str!("template/config.toml")),
    (".gitignore", include_str!("template/gitignore")),
    (".vscode/tasks.json", include_str!("template/tasks.json")),
    (
        ".vscode/extensions.json",
        include_str!("template/extensions.json"),
    ),
    (BOARDS_FILE, include_str!("template/boards.txt")),
    ("src/main.rs", include_str!("template/main.rs")),
    ("README.md", include_str!("template/readme.md")),
];

type Result<T> = std::result::Result<T, String>;

struct Status {
    /// It changes when the board restarts.
    start: String,
    number: Option<Number>,
    /// The one for the requests that only read.
    read_number: Option<Number>,
    state: String,
    error: Option<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What can go anywhere in the command.
#[derive(Default)]
struct Options {
    boards: Vec<String>,
    key: Option<String>,
    must_watch: bool,
}

impl Options {
    /// Separates them from the other arguments.
    fn parse(all: impl Iterator<Item = String>) -> Result<(Self, Vec<String>)> {
        let (mut options, mut arguments) = (Self::default(), Vec::new());
        let mut all = all;
        while let Some(argument) = all.next() {
            let mut value = || {
                let value = all.next().filter(|value| !value.is_empty());
                value.ok_or_else(|| format!("{argument}: its value is missing\n{USAGE}"))
            };
            match argument.as_str() {
                "--board" => options.boards.push(value()?),
                "--key" => options.key = Some(value()?),
                "--watch" => options.must_watch = true,
                option if option.starts_with('-') => return Err(USAGE.into()),
                _ => arguments.push(argument),
            }
        }
        Ok((options, arguments))
    }
}

/// A board that has been asked for.
struct Place {
    name: String,
    key: String,
}

impl Place {
    fn open(&self) -> Result<Board<'_>> {
        let address = find_address(&self.name).ok_or_else(|| {
            format!(
                "{}: not found on the network; try with its address, such as 192.168.1.50",
                self.name
            )
        })?;
        Ok(Board {
            address,
            key: &self.key,
        })
    }
}

fn run() -> Result<()> {
    let (options, arguments) = Options::parse(env::args().skip(1))?;
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let [command, arguments @ ..] = arguments.as_slice() else {
        return Err(USAGE.into());
    };
    if options.must_watch && *command != "install" {
        return Err(USAGE.into());
    }
    if *command == "new" {
        return match arguments {
            [name] if options.key.is_none() => create_project(name, &options.boards),
            _ => Err(USAGE.into()),
        };
    }

    let names = match options.boards.is_empty() {
        true => project_boards()?,
        false => options.boards,
    };
    let places = names.into_iter().map(|name| {
        let key = read_key(&name, options.key.as_deref())?;
        Ok(Place { name, key })
    });
    let places: Vec<Place> = places.collect::<Result<_>>()?;
    match (*command, arguments) {
        ("install", []) if is_project(Path::new("")) => {
            install_all(&places, &[".".into()], options.must_watch)
        }
        ("install", []) => install_all(&places, &build_project()?, options.must_watch),
        ("install", [file]) => install_all(&places, &[file.into()], options.must_watch),
        ("watch", []) => watch_all(places.iter().map(|place| (place, None)).collect()),
        ("programs", arguments) => for_each(&places, |_, board| control_programs(board, arguments)),
        ("restart", []) => for_each(&places, |_, board| {
            board.check_idle()?;
            board.restart()?;
            println!("the board has restarted");
            Ok(())
        }),
        (command, arguments) => {
            // The settings have the name of the board, and the files would be mixed up.
            let [place] = places.as_slice() else {
                return Err(format!("{command}: choose only one board, with --board"));
            };
            control_board(&place.open()?, command, arguments)
        }
    }
}

/// The orders that are only for one board.
fn control_board(board: &Board, command: &str, arguments: &[&str]) -> Result<()> {
    match (command, arguments) {
        ("update", [kernel, programs @ ..]) => update(board, kernel, programs),
        ("settings", [file]) => send_settings(board, file),
        ("files", [_]) => list_files(board),
        ("files", [directory, "get", path]) => get_files(board, Path::new(directory), path),
        ("files", [directory, "send", path]) => send_file(board, Path::new(directory), path),
        ("files", [_, "remove", path]) => {
            check_file_path(path)?;
            board.request(
                &format!("DELETE /files/{path}"),
                Action::RemoveFile(path),
                &[],
            )?;
            println!("{path}: removed");
            Ok(())
        }
        ("logs", [directory]) => bring_logs(board, Path::new(directory)),
        _ => Err(USAGE.into()),
    }
}

fn control_programs(board: &Board, arguments: &[&str]) -> Result<()> {
    match arguments {
        [] => show_programs(&board.programs()?),
        ["remove", names @ ..] if !names.is_empty() => remove_programs(board, names),
        [order, name] => {
            let name = update::without_extension(name);
            if !update::is_program_name(name) {
                return Err(format!("{name}: not a valid name for a program"));
            }
            match *order {
                "start" => board.start(name)?,
                "stop" => board.stop(name)?,
                "restart" => board.restart_program(name)?,
                _ => return Err(USAGE.into()),
            }
            show_programs(&[board.program(name)?])
        }
        _ => Err(USAGE.into()),
    }
}

/// Does something with each board. One that fails does not stop the others.
fn for_each<'a>(
    places: &'a [Place],
    mut action: impl FnMut(&'a Place, &Board) -> Result<()>,
) -> Result<()> {
    let mut failures = 0;
    for place in places {
        if places.len() > 1 {
            println!("{}:", place.name);
        }
        match place.open().and_then(|board| action(place, &board)) {
            Ok(()) => {}
            Err(error) if places.len() == 1 => return Err(error),
            Err(error) => {
                eprintln!("error: {error}");
                failures += 1;
            }
        }
    }
    match failures {
        0 => Ok(()),
        _ => Err(format!("{failures} of {} boards have failed", places.len())),
    }
}

/// The boards of the project in the current directory, or in one of those above it.
fn project_boards() -> Result<Vec<String>> {
    let current = env::current_dir().map_err(|error| error.to_string())?;
    let mut files = current.ancestors().map(|above| above.join(BOARDS_FILE));
    let Some(file) = files.find(|file| file.is_file()) else {
        return Ok(vec![DEFAULT_BOARD.into()]);
    };
    let text = fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let lines = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim());
    let boards: Vec<String> = lines
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    match boards.is_empty() {
        true => Err(format!("{}: there is no board in it", file.display())),
        false => Ok(boards),
    }
}

/// The key of a board: the one in `file` or, without it, its own or the one for all of them.
fn read_key(board: &str, file: Option<&str>) -> Result<String> {
    let path = match file {
        Some(file) => file.into(),
        None => {
            let directory = env::home_dir().ok_or("there is no home directory: use --key")?;
            let directory = directory.join(".config/zeroos");
            let host = board.split(':').next().unwrap_or_default();
            let own = directory.join(format!("{host}.key"));
            let shared = directory.join("update.key");
            if !own.is_file() && !shared.is_file() {
                return Err(format!(
                    "there is no key for {board}: copy the file update.key, which \"make key\" creates in \
                     the project of ZeroOS, to {}",
                    shared.display()
                ));
            }
            if own.is_file() { own } else { shared }
        }
    };
    let key = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(key.trim().into())
}

/// Creates the directory of a new program.
fn create_project(name: &str, boards: &[String]) -> Result<()> {
    /// Cargo or the library already use them.
    const RESERVED: [&str; 10] = [
        "alloc",
        "build",
        "core",
        "deps",
        "examples",
        "incremental",
        "proc_macro",
        "programs",
        "std",
        "test",
    ];
    if !update::is_program_name(name) || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Err(format!(
            "{name}: the name must start with a letter, and have up to 32 letters without accents, \
             digits, - or _"
        ));
    }
    if RESERVED.contains(&name) {
        return Err(format!(
            "{name}: this name is already used by something else"
        ));
    }
    let is_wrong = |board: &&String| board.contains(|c: char| c.is_whitespace() || c == '#');
    if let Some(board) = boards.iter().find(is_wrong) {
        return Err(format!(
            "{board}: it is not the name or the address of a board"
        ));
    }
    let directory = Path::new(name);
    // It also fails if it already exists.
    fs::create_dir(directory).map_err(|error| format!("{name}: {error}"))?;
    let boards = match boards {
        [] => DEFAULT_BOARD.into(),
        boards => boards.join("\n"),
    };
    for (path, content) in TEMPLATE {
        let mut content = content.replace("{name}", name);
        if path == BOARDS_FILE {
            content += &format!("{boards}\n");
        }
        let path = directory.join(path);
        let error = |error| format!("{}: {error}", path.display());
        fs::create_dir_all(path.parent().unwrap_or(directory)).map_err(error)?;
        fs::write(&path, content).map_err(error)?;
    }
    println!("{name}: created, for {}", boards.replace('\n', ", "));
    println!("open it with \"code {name}\", and run it on the board with Ctrl+Shift+B");
    println!("without VSCode: cd {name}, and zboard install --watch");
    Ok(())
}

/// Builds the project in the current directory. Returns its executables.
fn build_project() -> Result<Vec<PathBuf>> {
    let here = env::current_dir().map_err(|error| error.to_string())?;
    let shown = here.display();
    // Cargo also looks for it in those above.
    if !here
        .ancestors()
        .any(|directory| directory.join("Cargo.toml").exists())
    {
        return Err(format!(
            "{shown} is not the folder of a program: it has no Cargo.toml. Go to that of the program, \
             and do it again"
        ));
    }
    let mut command = Command::new("cargo");
    command.args([
        "build",
        "--release",
        "--message-format=json-render-diagnostics",
    ]);
    // What is meant for people goes through the other output.
    let output = command.stderr(Stdio::inherit()).output();
    let output = output.map_err(|error| format!("cargo: {error}"))?;
    if !output.status.success() {
        return Err("the program has not been built".into());
    }
    let output = String::from_utf8_lossy(&output.stdout);
    let files: Vec<PathBuf> = output.lines().filter_map(executable_of).collect();
    if files.is_empty() {
        return Err(format!("{shown}: there is no program in this project"));
    }
    // Such as the kernel, in the project of ZeroOS.
    for file in &files {
        let content = fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
        if !is_program(&content) {
            let name = file.file_name().unwrap_or_default().display();
            return Err(format!(
                "{shown} is not the folder of a program for ZeroOS: what it builds, \"{name}\", cannot be \
                 run on the board as one. Nothing has been sent. Go to the folder of the program, and do it \
                 again. If it is this one, {NEEDS_OPTIONS}"
            ));
        }
    }
    Ok(files)
}

const NEEDS_OPTIONS: &str = "it has been built without the options in .cargo/config.toml: compare it with \
                             that of a new project";

/// Whether it has been built to be where the kernel puts programs.
fn is_program(content: &[u8]) -> bool {
    let start = content.get(24..32).and_then(|start| start.try_into().ok());
    content.starts_with(b"\x7FELF")
        && start.is_some_and(|start| u64::from_le_bytes(start) >= PROGRAM_START)
}

/// The executable in a message of Cargo, which is a line of JSON, if it is about one.
fn executable_of(message: &str) -> Option<PathBuf> {
    let (_, rest) = message.split_once("\"executable\":\"")?;
    let mut path = String::new();
    let mut characters = rest.chars();
    loop {
        match characters.next()? {
            '"' => return Some(path.into()),
            // In a path, only quotes and the separators of Windows.
            '\\' => path.push(characters.next()?),
            c => path.push(c),
        }
    }
}

/// Whether a directory is that of a program in Lua. One with a `Cargo.toml` is built.
fn is_project(directory: &Path) -> bool {
    directory.join(update::MAIN).is_file() && !directory.join("Cargo.toml").exists()
}

/// The directory of the program in Lua that a file is part of, if it has its own. Editors give the file that is
/// open, which may be any of its modules.
fn project_of(path: &Path) -> Option<&Path> {
    if path.is_dir() {
        return Some(path);
    }
    // With a whole path, those above it have nothing to do with the program.
    let count = if path.is_absolute() { 1 } else { usize::MAX };
    let mut above = path.ancestors().skip(1).take(count);
    above.find(|directory| update::is_script(&path.to_string_lossy()) && is_project(directory))
}

/// Reads a program in Lua with a directory, with its name and all its files.
fn read_project(directory: &Path) -> Result<(String, Vec<u8>)> {
    // It may be "." or nothing.
    let whole = Path::new(".").join(directory).canonicalize();
    let whole = whole.map_err(|error| format!("{}: {error}", directory.display()))?;
    let shown = whole.display();
    if !is_project(&whole) {
        return Err(format!(
            "{shown} is not the folder of a program in Lua: it has no {}",
            update::MAIN
        ));
    }
    let name = whole.file_name().and_then(|name| name.to_str());
    let name = name.filter(|name| update::is_program_name(name));
    let name = name.ok_or_else(|| format!("{shown}: not a valid name for a program"))?;
    let mut files = Vec::new();
    read_sources(&whole, "", &mut files)?;
    let files = files.iter();
    let packed = update::pack(files.map(|(path, content)| (path.as_str(), content.as_slice())));
    // The board would say the same, but after receiving it.
    update::unpack(&packed).map_err(|error| format!("{shown}: {error}"))?;
    match packed.len() <= update::MAX_SIZE {
        true => Ok((name.into(), packed)),
        false => Err(format!(
            "{shown}: all its files together cannot take up more than {} KiB",
            update::MAX_SIZE >> 10
        )),
    }
}

/// Reads the files of a directory and those inside it. Hidden ones, such as those of Git, stay here.
fn read_sources(root: &Path, above: &str, files: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
    let directory = root.join(above);
    let failed = |error: io::Error| format!("{}: {error}", directory.display());
    let entries = fs::read_dir(&directory).map_err(failed)?;
    let mut entries: Vec<_> = entries.collect::<io::Result<_>>().map_err(failed)?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| format!("{}: not a valid name", entry.path().display()))?;
        let path = format!("{above}{name}");
        if name.starts_with('.') || path == BOARDS_FILE {
            continue;
        }
        if !update::is_source(&path) {
            return Err(format!("{}: not a valid name, or too deep", entry.path().display()));
        }
        let kind = fs::metadata(entry.path()).map_err(failed)?;
        // Something very large, or that never ends, is not read.
        if kind.is_dir() {
            read_sources(root, &format!("{path}/"), files)?;
        } else if !kind.is_file() || kind.len() > update::MAX_SIZE as u64 {
            return Err(format!("{}: not a file, or too large", entry.path().display()));
        } else {
            files.push((path, fs::read(entry.path()).map_err(failed)?));
        }
    }
    Ok(())
}

/// Reads a program, with the name that its file will have on the board. Without an extension, it is a project in Lua.
fn read_program(path: &Path) -> Result<(String, Vec<u8>)> {
    if let Some(directory) = project_of(path) {
        return read_project(directory);
    }
    let shown = path.display();
    let name = path.file_name().and_then(|name| name.to_str());
    let is_valid = |name: &&str| update::is_program_name(update::without_extension(name));
    let name = name.filter(is_valid);
    let name = name.ok_or_else(|| format!("{shown}: not a valid name for a program"))?;
    let content = read(path, update::MAX_SIZE)?;
    // What Cargo builds has no extension.
    let file = match update::is_program(name) {
        true => name.into(),
        false => format!("{name}.elf"),
    };
    // The board tells if a text in Lua is right.
    match file.ends_with(".lua") || is_program(&content) {
        true => Ok((file, content)),
        false => Err(format!(
            "{shown}: it is not a program for ZeroOS. If it is, {NEEDS_OPTIONS}"
        )),
    }
}

/// Sends programs to the boards, and runs them there.
fn install_all(places: &[Place], files: &[PathBuf], must_watch: bool) -> Result<()> {
    let programs = files.iter().map(|file| read_program(file));
    let programs: Vec<_> = programs.collect::<Result<_>>()?;
    let mut watched = Vec::new();
    let result = for_each(places, |place, board| {
        // What they say from now on is what will be shown.
        let start = match must_watch {
            true => Some(board.messages(usize::MAX)?),
            false => None,
        };
        install(board, &programs)?;
        watched.extend(start.map(|start| (place, Some(start))));
        Ok(())
    });
    if watched.is_empty() {
        return result;
    }
    if let Err(error) = &result {
        eprintln!("error: {error}");
    }
    watch_all(watched).and(result)
}

fn install(board: &Board, programs: &[(String, Vec<u8>)]) -> Result<()> {
    for (file, content) in programs {
        let name = update::without_extension(file);
        let is_new = board.write_program(file, content)?;
        println!("{name}: {}", if is_new { "written" } else { "no changes" });
        board.restart_program(name)?;
    }
    let mut shown = board.programs()?;
    let is_sent = |name: &str| {
        programs
            .iter()
            .any(|(sent, _)| update::without_extension(sent).eq_ignore_ascii_case(name))
    };
    shown.retain(|program| is_sent(&program.name));
    show_programs(&shown)
}

/// Address of a board, by name or address, and with a port if it is not the usual one.
fn find_address(board: &str) -> Option<SocketAddr> {
    let (host, port) = match board.split_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (board, update::DEFAULT_PORT),
    };
    let mut addresses = (host, port).to_socket_addrs().ok()?;
    addresses.find(SocketAddr::is_ipv4)
}

/// Reads programs, with their names, which must be valid.
fn read_programs<'a>(
    paths: &[&'a str],
    is_valid: fn(&str) -> bool,
) -> Result<Vec<(&'a str, Vec<u8>)>> {
    let read = |&path: &&'a str| {
        let name = Path::new(path).file_name().and_then(|name| name.to_str());
        let name = name.filter(|name| is_valid(name));
        let name = name.ok_or_else(|| format!("{path}: not a valid name for a program"))?;
        Ok((name, read(path, update::MAX_SIZE)?))
    };
    paths.iter().map(read).collect()
}

/// After the programs, `files` can have the word `examples` and the examples, with their
/// sources.
fn update(board: &Board, kernel: &str, files: &[&str]) -> Result<()> {
    // Everything is read before changing anything on the board.
    let kernel = read(kernel, update::KERNEL_SIZE)?;
    let mut files = files.splitn(2, |&file| file == "examples");
    let programs = read_programs(files.next().unwrap_or_default(), update::is_program)?;
    let examples = read_programs(files.next().unwrap_or_default(), update::is_example)?;

    // The kernel goes first: the programs may need it.
    let mut has_changed = board.update_kernel(&kernel)?;
    let mut written = Vec::new();
    for (file, content) in &programs {
        let is_new = board.write_program(file, content)?;
        println!("{file}: {}", if is_new { "written" } else { "no changes" });
        if is_new {
            written.push(update::without_extension(file));
        }
    }
    has_changed |= !written.is_empty();
    // Those that were running, or would be if they had been there when the board started. The
    // ones that have been stopped by hand stay so.
    let mut started = Vec::new();
    for name in written {
        let program = board.program(name)?;
        if program.is_active() {
            board.stop(name)?;
        } else if !program.is_startup || program.state == "stopped" {
            println!("{name}: it is not running");
            continue;
        }
        board.start(name)?;
        started.push(name);
    }
    if !started.is_empty() {
        let mut programs = board.programs()?;
        programs.retain(|program| started.contains(&program.name.as_str()));
        show_programs(&programs)?;
    }
    let mut new_examples = 0;
    for (file, content) in &examples {
        let target = format!("PUT /update/examples/{file}");
        let (answer, _) = board.request(&target, Action::Example(file), content)?;
        if answer.code == 201 {
            println!("example {file}: written");
            new_examples += 1;
        }
    }
    if new_examples == 0 && !examples.is_empty() {
        println!("examples: no changes");
    }
    has_changed |= new_examples > 0;
    println!(
        "{}",
        if has_changed {
            "updated"
        } else {
            "the board was already up to date"
        }
    );
    Ok(())
}

fn send_settings(board: &Board, path: &str) -> Result<()> {
    let file = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    if lines::find(&file, "update.key") != Some(board.key) {
        return Err(format!(
            "{path}: \"update.key\" is not the one on this computer, and the board could not be \
             updated any more. \"make key\" shows the right line"
        ));
    }
    board.check_idle()?;
    // It has the password of the network and the key.
    let content = update::encrypt(board.key, file.as_bytes());
    let (answer, before) = board.request("PUT /update/settings", Action::Settings, &content)?;
    if answer.code == 200 {
        println!("the board already had these settings");
        return Ok(());
    }
    match answer.text().trim() {
        "" => println!("no setting changes, only the comments"),
        changes => println!("{changes}"),
    }
    println!("the board is restarting to try them out...");
    // It may have another address from now on: the fixed one, or any if the router gives it. The
    // port may be another one too.
    let find = |name| lines::find(&file, name).filter(|value| !value.is_empty());
    let host = match find("net.address") {
        Some(address) => address.split('/').next().unwrap_or_default().trim().into(),
        None => {
            let name = find("net.hostname").unwrap_or("zeroos");
            format!("{}.local", name.trim_end_matches(".local"))
        }
    };
    let port = match find("admin.port") {
        Some(port) => port.into(),
        None => format!("{}", update::DEFAULT_PORT),
    };
    let others = [
        format!("{}:{port}", board.address.ip()),
        format!("{host}:{port}"),
    ];
    let (board, now) = board.wait_restart(&before, &others)?;
    if now.state != "trial" {
        return Err(
            "the board could not be reached with the new settings, and it has gone back to the \
             usual ones"
                .into(),
        );
    }
    println!("the board answers at {}; confirming them...", board.address);
    board.request("POST /update/confirm", Action::Confirm, &[])?;
    println!("settings updated");
    Ok(())
}

/// What the board says about a program. See `list` in `src/programs.rs`.
struct Program {
    name: String,
    is_startup: bool,
    state: String,
    seconds: u64,
    failures: u32,
    /// How many programs started by this one are running.
    others: u32,
    /// How it ended.
    end: String,
}

impl Program {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let mut next = || fields.next().map(printable);
        Some(Self {
            name: next()?,
            is_startup: next()? == "startup",
            state: next()?,
            seconds: next()?.parse().ok()?,
            failures: next()?.parse().ok()?,
            others: next()?.parse().ok()?,
            end: next()?,
        })
    }

    /// Whether it has something running, or about to be.
    fn is_active(&self) -> bool {
        self.others > 0 || ["running", "held", "waiting", "stopping"].contains(&self.state.as_str())
    }

    fn describe(&self) -> String {
        let time = match self.seconds {
            seconds @ 0..60 => format!("{seconds} s"),
            seconds @ 60..3600 => format!("{} min", seconds / 60),
            seconds => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
        };
        let end = &self.end;
        let mut text = match self.state.as_str() {
            "running" => format!("running for {time}"),
            "held" => format!("waiting for {end}, {time} so far"),
            "waiting" => format!("{end}, {time} ago; it will be started again"),
            "ended" => format!("{end}, {time} ago"),
            "stopped" => format!("stopped {time} ago"),
            "idle" => "not started".into(),
            state => state.into(),
        };
        match self.failures {
            0 => {}
            1 => text += "; it has failed once",
            failures => text += &format!("; it has failed {failures} times"),
        }
        match self.others {
            0 => {}
            1 => text += "; 1 program started by it is running",
            others => text += &format!("; {others} programs started by it are running"),
        }
        text
    }
}

fn show_programs(programs: &[Program]) -> Result<()> {
    let sizes = programs.iter().map(|program| program.name.chars().count());
    let width = sizes.max().unwrap_or(0);
    for program in programs {
        let mark = if program.is_startup { '*' } else { ' ' };
        println!("{mark} {:<width$}  {}", program.name, program.describe());
    }
    if programs.iter().any(|program| program.is_startup) {
        println!("(*: it starts with the board)");
    }
    Ok(())
}

fn remove_programs(board: &Board, names: &[&str]) -> Result<()> {
    // All of them are checked before removing any.
    let programs = board.programs()?;
    let names = names.iter().map(|name| {
        let name = update::without_extension(name);
        let is_same = |program: &&Program| program.name.eq_ignore_ascii_case(name);
        match programs.iter().find(is_same) {
            _ if !update::is_program_name(name) => {
                Err(format!("{name}: not a valid name for a program"))
            }
            None => Err(format!("{name}: there is no such program on the card")),
            Some(program) if program.is_active() => {
                Err(format!("{name}: it is running: stop it first"))
            }
            Some(_) => Ok(name),
        }
    });
    for name in names.collect::<Result<Vec<_>>>()? {
        let target = format!("DELETE /programs/{name}");
        let (answer, _) = board.request(&target, Action::RemoveProgram(name), &[])?;
        println!("{name}: {}", answer.text().trim());
    }
    Ok(())
}

/// File saved by a program. See `list` in `src/data.rs`.
struct SavedFile {
    /// With the program: `program/name`.
    path: String,
    size: u64,
    date: String,
}

impl SavedFile {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        Some(Self {
            path: format!("{}/{}", fields.next()?, fields.next()?),
            size: fields.next()?.parse().ok()?,
            date: printable(fields.next()?),
        })
    }
}

fn list_files(board: &Board) -> Result<()> {
    let files = board.files()?;
    if files.is_empty() {
        println!("the programs have not saved anything");
    }
    let paths = files.iter().map(|file| printable(&file.path));
    let width = paths.map(|path| path.chars().count()).max().unwrap_or(0);
    for SavedFile { path, size, date } in &files {
        println!("{:<width$}  {size:>9}  {date}", printable(path));
    }
    Ok(())
}

/// Brings a file, or all those of a program, to the directory with the name of the program.
fn get_files(board: &Board, directory: &Path, wanted: &str) -> Result<()> {
    let is_wanted = |file: &SavedFile| {
        let program = file.path.split('/').next().unwrap_or_default();
        [program, &file.path]
            .iter()
            .any(|path| path.eq_ignore_ascii_case(wanted))
    };
    let mut files = board.files()?;
    files.retain(is_wanted);
    if files.is_empty() {
        return Err(format!("{wanted}: the board has nothing with that name"));
    }
    for SavedFile { path, .. } in files {
        // The name comes from the board: it must not lead anywhere else.
        if let Err(error) = check_file_path(&path) {
            println!("{}: skipped", printable(&error));
            continue;
        }
        let mut content = Vec::new();
        loop {
            let position = content.len();
            let target = format!("GET /files/{path}/{position}");
            let action = Action::ReadFile(&path, position);
            let (answer, _) = board.request(&target, action, &[])?;
            content.extend_from_slice(&answer.content);
            if answer.content.len() < update::PIECE_SIZE {
                break;
            }
        }
        let target = directory.join(&path);
        let error = |error| format!("{}: {error}", target.display());
        fs::create_dir_all(target.parent().unwrap_or(directory)).map_err(error)?;
        fs::write(&target, &content).map_err(error)?;
        println!("{}: {} bytes", target.display(), content.len());
    }
    Ok(())
}

/// Sends a file from the same place where `get_files` leaves it.
fn send_file(board: &Board, directory: &Path, path: &str) -> Result<()> {
    check_file_path(path)?;
    let source = directory.join(path);
    let content = fs::read(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    if content.len() > update::MAX_SIZE {
        return Err(format!("{}: it is larger than 1 MiB", source.display()));
    }
    board.request(
        &format!("PUT /files/{path}"),
        Action::WriteFile(path),
        &content,
    )?;
    println!("{path}: {} bytes sent", content.len());
    Ok(())
}

/// Checks something such as `program/name`, with the names that the board can write.
fn check_file_path(path: &str) -> Result<()> {
    let is_valid = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    let is_file_path = path.split_once('/').is_some_and(|(program, name)| {
        update::is_program_name(program)
            && (1..=255).contains(&name.len())
            && name.bytes().all(is_valid)
            && !name.starts_with('.')
            && !name.ends_with('.')
    });
    match is_file_path {
        true => Ok(()),
        false => Err(format!(
            "{path}: it must be a program and a file, such as hello/state.txt"
        )),
    }
}

/// Shows the messages of some boards at once. With each one, where to start, if it is not with the
/// last ones.
fn watch_all(boards: Vec<(&Place, Option<Messages>)>) -> Result<()> {
    if let [(place, _)] = boards.as_slice() {
        let board = place.open()?;
        return watch(
            &board,
            "",
            boards.into_iter().next().and_then(|(_, start)| start),
        );
    }
    let width = boards
        .iter()
        .map(|(place, _)| place.name.chars().count())
        .max();
    let width = width.unwrap_or(0);
    thread::scope(|scope| {
        let watchers: Vec<_> = boards
            .into_iter()
            .map(|(place, start)| {
                scope.spawn(move || {
                    let label = format!("{:<width$}  ", place.name);
                    let result = place.open().and_then(|board| watch(&board, &label, start));
                    // The others go on.
                    if let Err(error) = &result {
                        eprintln!("error: {}: {error}", place.name);
                    }
                    result
                })
            })
            .collect();
        let results = watchers.into_iter().map(|watcher| watcher.join());
        let failures = results
            .filter(|result| !matches!(result, Ok(Ok(()))))
            .count();
        match failures {
            0 => Ok(()),
            _ => Err(format!("{failures} of the boards have failed")),
        }
    })
}

/// A piece of the messages of a board.
struct Messages {
    /// Where the next one starts.
    next: usize,
    /// How many bytes there were before, and are not kept any more.
    lost: usize,
    text: Vec<u8>,
    /// `Status::start`.
    start: String,
}

/// Shows the messages of the board as they come out, until it is interrupted. They go after
/// `first`, if it is known, and each line has the label before.
fn watch(board: &Board, label: &str, first: Option<Messages>) -> Result<()> {
    const INTERVAL: Duration = Duration::from_millis(300);
    /// How much of what there was before is shown.
    const BEFORE: usize = 2000;
    let (mut position, mut start, mut is_cut) = match first {
        Some(first) => (first.next, first.start, false),
        None => {
            // There can be nothing there: this only tells where the messages end.
            let end = board.messages(usize::MAX)?;
            let position = end.next.saturating_sub(BEFORE);
            (position, end.start, position > 0)
        }
    };
    let has_colors = io::stdout().is_terminal();
    // Each answer starts with its day, which may have been shown already.
    let mut day = String::new();
    let mut is_lost = false;
    // The start of a line, when there are several boards: theirs must not be mixed.
    let mut unfinished = Vec::new();
    loop {
        let answer = match board.messages(position) {
            Ok(answer) => answer,
            Err(error) => {
                if !is_lost {
                    println!("{label}({error}; waiting for it)");
                }
                is_lost = true;
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let Messages {
            next,
            lost,
            mut text,
            start: now,
        } = answer;
        if now != start {
            println!("{label}(the board has restarted)");
            (start, position, is_lost) = (now, 0, false);
            unfinished.clear();
            continue;
        }
        if is_lost {
            println!("{label}(the board answers again)");
            is_lost = false;
        }
        if lost > 0 {
            println!("{label}({lost} bytes lost)");
        }
        if is_cut {
            let line_end = text.iter().position(|&byte| byte == b'\n');
            text.drain(..line_end.map_or(0, |end| end + 1));
            is_cut = false;
        }
        let has_more = !text.is_empty();
        if !label.is_empty() {
            unfinished.append(&mut text);
            let line_end = unfinished.iter().rposition(|&byte| byte == b'\n');
            text = unfinished
                .drain(..line_end.map_or(0, |end| end + 1))
                .collect();
        }
        let mut shown = String::new();
        for line in printable(&String::from_utf8_lossy(&text)).split_inclusive('\n') {
            if is_day(line) {
                if line == day {
                    continue;
                }
                day = line.into();
            }
            shown += label;
            shown += &if has_colors {
                colored(line)
            } else {
                line.into()
            };
        }
        let mut output = io::stdout();
        // If nobody is reading it any more, such as after `| head`, it ends.
        if output
            .write_all(shown.as_bytes())
            .and_then(|()| output.flush())
            .is_err()
        {
            return Ok(());
        }
        // If there was a lot to say, there may be more.
        if !has_more {
            thread::sleep(INTERVAL);
        }
        position = next;
    }
}

/// Whether a line of the messages is that of a new day, such as `2026-12-31`.
fn is_day(line: &str) -> bool {
    let line = line.trim_end();
    line.len() == 10 && line.split('-').count() == 3 && !line.contains(' ')
}

/// A line of the messages with colours: when, how serious it is, who and what.
fn colored(line: &str) -> String {
    const GRAY: &str = "\x1b[90m";
    const BLUE: &str = "\x1b[94m";
    const END: &str = "\x1b[0m";
    if is_day(line) {
        return format!("{GRAY}{}{END}\n", line.trim_end());
    }
    let (content, line_end) = match line.strip_suffix('\n') {
        Some(content) => (content, "\n"),
        None => (line, ""),
    };
    // Something that a program has not finished, or that has been cut.
    let is_whole = content.as_bytes().get(8) == Some(&b'.');
    let (Some((time, rest)), true) = (content.split_at_checked(13), is_whole) else {
        return line.into();
    };
    let Some((mark, rest)) = rest.split_at_checked(7) else {
        return line.into();
    };
    let origin_end = rest.find([' ', '|']).unwrap_or(rest.len());
    let (origin, text) = rest.split_at(origin_end);
    let color = match mark.trim_end() {
        "ERROR" | "FATAL" => "\x1b[31m",
        "WARN" => "\x1b[33m",
        "detail" => GRAY,
        _ if text.trim_start().starts_with('|') => "\x1b[1m",
        _ => "",
    };
    format!("{GRAY}{time}{END}{color}{mark}{END}{BLUE}{origin}{END}{color}{text}{END}{line_end}")
}

/// The programs of the board can write anything, and it will be seen in a terminal.
fn printable(text: &str) -> String {
    let is_wrong = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
    text.chars()
        .map(|c| if is_wrong(c) { '?' } else { c })
        .collect()
}

/// Brings all the files of the log that the board still has.
fn bring_logs(board: &Board, directory: &Path) -> Result<()> {
    let error = |error| format!("{}: {error}", directory.display());
    fs::create_dir_all(directory).map_err(error)?;
    let (list, _) = board.request("GET /logs", Action::Logs, &[])?;
    let list = list.text();
    if list.is_empty() {
        return Err("the board is not saving any log: look for \"log\" on its screen".into());
    }
    for line in list.lines() {
        let number = line
            .split(' ')
            .next()
            .and_then(|number| number.parse().ok());
        let number: u32 = number.ok_or("unexpected answer from the board")?;
        let target = format!("GET /logs/{number}");
        let (log, _) = board.request(&target, Action::Log(number), &[])?;
        let text = printable(&log.text());
        let path = directory.join(format!("log-{number:04}.txt"));
        fs::write(&path, &text).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("{}: {} lines", path.display(), text.lines().count());
    }
    println!("the last one is that of the current start");
    Ok(())
}

fn read(path: impl AsRef<Path>, max_size: usize) -> Result<Vec<u8>> {
    let path = path.as_ref();
    let content = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !(1..=max_size).contains(&content.len()) {
        return Err(format!(
            "{}: it must take up from 1 byte to {} KiB",
            path.display(),
            max_size >> 10
        ));
    }
    Ok(content)
}

#[derive(Clone, Copy)]
struct Board<'a> {
    address: SocketAddr,
    key: &'a str,
}

impl Board<'_> {
    /// Returns `false` if the board already had this kernel.
    fn update_kernel(&self, image: &[u8]) -> Result<bool> {
        self.check_idle()?;
        println!("kernel: sending {} KiB...", (image.len() + 512) >> 10);
        let (answer, before) = self.request("PUT /update", Action::Install, image)?;
        if answer.code == 200 {
            println!("kernel: no changes");
            return Ok(false);
        }
        println!("kernel: the board is writing it to the microSD card and restarting...");
        if self.wait_restart(&before, &[])?.1.state != "trial" {
            return Err(
                "the new kernel does not work: the board has gone back to the usual one".into(),
            );
        }
        println!("kernel: the new one answers; confirming it...");
        self.request("POST /update/confirm", Action::Confirm, &[])?;
        println!("kernel: updated");
        Ok(true)
    }

    fn files(&self) -> Result<Vec<SavedFile>> {
        let (list, _) = self.request("GET /files", Action::Files, &[])?;
        let list = list.text();
        let files: Option<Vec<_>> = list.lines().map(SavedFile::parse).collect();
        files.ok_or_else(|| "unexpected answer from the board".into())
    }

    fn programs(&self) -> Result<Vec<Program>> {
        let (list, _) = self.request("GET /programs", Action::Programs, &[])?;
        let list = list.text();
        let programs = list.lines().map(Program::parse);
        let programs: Option<Vec<_>> = programs.collect();
        programs.ok_or_else(|| "unexpected answer from the board".into())
    }

    fn program(&self, name: &str) -> Result<Program> {
        let mut programs = self.programs()?.into_iter();
        let program = programs.find(|program| program.name.eq_ignore_ascii_case(name));
        program.ok_or_else(|| format!("{name}: there is no such program on the card"))
    }

    /// Returns `false` if the board already had it.
    fn write_program(&self, file: &str, content: &[u8]) -> Result<bool> {
        let (target, action) = match file.contains('.') {
            true => ("programs", Action::Program(file)),
            false => ("projects", Action::Project(file)),
        };
        let target = format!("PUT /update/{target}/{file}");
        let (answer, _) = self.request(&target, action, content)?;
        Ok(answer.code == 201)
    }

    /// Starts a program, stopping it first if it is running.
    fn restart_program(&self, name: &str) -> Result<()> {
        if self.program(name)?.is_active() {
            self.stop(name)?;
        }
        self.start(name)
    }

    /// The messages from a position on.
    fn messages(&self, position: usize) -> Result<Messages> {
        let target = format!("GET /messages/{position}");
        let (answer, status) = self.request(&target, Action::Messages(position), &[])?;
        let mut parts = answer.content.splitn(2, |&byte| byte == b'\n');
        let numbers = parts.next().and_then(|line| str::from_utf8(line).ok());
        let numbers = numbers.and_then(|line| line.split_once(' '));
        let numbers = numbers.and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        let (next, lost) = numbers.ok_or("unexpected answer from the board")?;
        Ok(Messages {
            next,
            lost,
            text: parts.next().unwrap_or_default().into(),
            start: status.start,
        })
    }

    fn start(&self, name: &str) -> Result<()> {
        let target = format!("POST /programs/{name}/start");
        self.request(&target, Action::Start(name), &[])?;
        // If something is wrong with it, it is normally seen right away.
        thread::sleep(Duration::from_secs(1));
        Ok(())
    }

    /// Returns once the program has stopped.
    fn stop(&self, name: &str) -> Result<()> {
        let target = format!("POST /programs/{name}/stop");
        self.request(&target, Action::Stop(name), &[])?;
        let start = Instant::now();
        while self.program(name)?.is_active() {
            if start.elapsed() > MAX_STOP {
                return Err(format!("{name}: it does not stop"));
            }
            thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    fn restart(&self) -> Result<()> {
        println!("the board is restarting...");
        let (_, before) = self.request("POST /update/restart", Action::Restart, &[])?;
        self.wait_restart(&before, &[])?;
        Ok(())
    }

    fn check_idle(&self) -> Result<()> {
        match self.status()?.state.as_str() {
            "usual" => Ok(()),
            "trial" => Err("the board is trying out another update: wait 3 minutes".into()),
            _ => Err("the board is already being updated".into()),
        }
    }

    /// Waits until the board answers after having restarted. It may do so in one of the `others`:
    /// returns the board with the right address.
    fn wait_restart(&self, before: &Status, others: &[String]) -> Result<(Self, Status)> {
        let start = Instant::now();
        let mut places = [None].into_iter().chain(others.iter().map(Some)).cycle();
        while start.elapsed() < MAX_WAIT {
            thread::sleep(Duration::from_secs(1));
            // A name has to be looked up each time, as its address may have just changed.
            let address = match places.next().flatten() {
                Some(other) => find_address(other),
                None => Some(self.address),
            };
            let Some(address) = address else { continue };
            let key = self.key;
            let board = Self { address, key };
            // Until it connects to the Wi-Fi again, it does not answer.
            let Ok(now) = board.status() else { continue };
            if now.start != before.start {
                return Ok((board, now));
            }
            if now.state == "usual" {
                let error = now.error.unwrap_or_else(|| "unknown error".into());
                return Err(format!("the board could not install it: {error}"));
            }
        }
        Err("the board does not answer; if it does not come back, unplug it and plug it in".into())
    }

    fn status(&self) -> Result<Status> {
        let answer = exchange(self.address, "GET /update", "", &[])
            .map_err(|error| format!("the board does not answer at {}: {error}", self.address))?;
        match answer.code {
            200 => {}
            404 => {
                return Err(
                    "the board has no \"update.key\" in settings.txt: see \"make key\"".into(),
                );
            }
            code => return Err(format!("unexpected answer from the board: {code}")),
        }
        let content = answer.text();
        let find = |name: &str| {
            let mut values = content.lines().filter_map(|line| line.split_once('='));
            values.find(|(key, _)| *key == name).map(|(_, value)| value)
        };
        let number = |name| find(name).and_then(|number| update::from_hex(number.as_bytes()));
        let (Some(start), Some(state)) = (find("start"), find("state")) else {
            return Err("unexpected answer: is it a board with ZeroOS?".into());
        };
        Ok(Status {
            start: start.into(),
            number: number("number"),
            read_number: number("read_number"),
            state: state.into(),
            error: find("error").map(String::from),
        })
    }

    /// Makes a signed request. Returns the answer, and how the board was before.
    fn request(&self, target: &str, action: Action, content: &[u8]) -> Result<(Answer, Status)> {
        /// How many times another computer, or another window, can get ahead.
        const ATTEMPTS: usize = 10;
        // Each request needs a new number.
        let number = |status: &Status| match action.is_read() {
            true => status.read_number,
            false => status.number,
        };
        let mut status = self.status()?;
        let mut attempt = 1;
        let answer = loop {
            let used = number(&status).ok_or("the board does not accept requests now")?;
            let signature = update::to_hex(&update::sign(self.key, action, &used, content));
            let headers = format!("X-Signature: {signature}\r\n");
            let answer = exchange(self.address, target, &headers, content)
                .map_err(|error| format!("the connection was lost: {error}"))?;
            if answer.code != 403 {
                break answer;
            }
            // With a wrong key the number stays the same. If it is another one, somebody else
            // has used it in the meantime, and the board has done nothing with this request.
            status = self.status()?;
            if number(&status) == Some(used) {
                break answer;
            }
            if attempt == ATTEMPTS {
                return Err("the board is busy with other requests: try again".into());
            }
            attempt += 1;
        };
        match answer.code {
            200..=202 => Ok((answer, status)),
            404 if !matches!(action, Action::Log(_)) => {
                Err("the kernel of the board cannot do it yet: see \"make update\"".into())
            }
            403 => Err("the key is not the one in settings.txt on the board".into()),
            _ => Err(format!(
                "the board refuses: {}",
                printable(answer.text().trim())
            )),
        }
    }
}

struct Answer {
    code: u16,
    content: Vec<u8>,
}

impl Answer {
    fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.content)
    }
}

/// Sends an HTTP request.
fn exchange(board: SocketAddr, target: &str, headers: &str, content: &[u8]) -> io::Result<Answer> {
    let mut connection = TcpStream::connect_timeout(&board, TIMEOUT)?;
    connection.set_read_timeout(Some(TIMEOUT))?;
    connection.set_write_timeout(Some(TIMEOUT))?;
    let size = content.len();
    let head = format!(
        "{target} HTTP/1.1\r\nHost: {}\r\n{headers}Content-Length: {size}\r\n\r\n",
        board.ip()
    );
    connection.write_all(head.as_bytes())?;
    connection.write_all(content)?;

    let mut answer = Vec::new();
    connection.take(MAX_ANSWER).read_to_end(&mut answer)?;
    let head_end = answer.windows(4).position(|end| end == b"\r\n\r\n");
    let content = answer.split_off(head_end.map_or(answer.len(), |end| end + 4));
    let head = String::from_utf8_lossy(&answer);
    let code = head.split(' ').nth(1).and_then(|code| code.parse().ok());
    let code = code.ok_or_else(|| io::Error::other("it is not a web server"))?;
    // If the connection is closed halfway, it must not be taken as the whole content.
    let size = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "));
    if size.and_then(|size| size.parse().ok()) != Some(content.len()) {
        return Err(io::Error::other("the answer is not complete"));
    }
    Ok(Answer { code, content })
}
