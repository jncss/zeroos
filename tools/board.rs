//! Talks to a board through the network, from the computer:
//!
//! - `make update BOARD=192.168.1.50` sends the kernel and the programs. It confirms the kernel
//!   when it works.
//! - `make settings BOARD=192.168.1.50` sends `build/sdcard/settings.txt`, and confirms it when
//!   the board connects with it.
//! - `make logs BOARD=192.168.1.50` brings the log.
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
    env, fs,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    path::Path,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};
use update::{Action, Number};

const TIMEOUT: Duration = Duration::from_secs(10);
/// A kernel that works connects to the Wi-Fi in a few seconds. One that does not is replaced
/// by the usual one after 3 minutes.
const MAX_WAIT: Duration = Duration::from_secs(300);

/// Largest answer: a file of the log, with room to spare.
const MAX_ANSWER: u64 = 1 << 20;

const USAGE: &str = "usage:
  board update <board> <key file> <kernel file> [<program file>...]
  board settings <board> <key file> <settings file>
  board logs <board> <key file> <directory>";

type Result<T> = std::result::Result<T, String>;

struct Status {
    /// It changes when the board restarts.
    start: String,
    number: Option<Number>,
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

fn run() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let [command, board, key, files @ ..] = arguments.as_slice() else {
        return Err(USAGE.into());
    };
    let key = fs::read_to_string(key).map_err(|error| format!("{key}: {error}"))?;
    let address = (*board, 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addresses| addresses.find(SocketAddr::is_ipv4))
        .ok_or_else(|| format!("{board}: unknown address"))?;
    let board = Board {
        address,
        key: key.trim(),
    };
    match (*command, files) {
        ("update", [kernel, programs @ ..]) => update(&board, kernel, programs),
        ("settings", [file]) => send_settings(&board, file),
        ("logs", [directory]) => bring_logs(&board, Path::new(directory)),
        _ => Err(USAGE.into()),
    }
}

fn update(board: &Board, kernel: &str, programs: &[&str]) -> Result<()> {
    // Everything is read before changing anything on the board.
    let kernel = read(kernel)?;
    let programs: Vec<_> = programs
        .iter()
        .map(|&path| {
            let name = Path::new(path).file_name().and_then(|name| name.to_str());
            let name = name.filter(|name| update::is_program(name));
            let name = name.ok_or_else(|| format!("{path}: not a valid name for a program"))?;
            Ok((name, read(path)?))
        })
        .collect::<Result<_>>()?;

    // The kernel goes first: the programs may need it.
    let mut has_changed = board.update_kernel(&kernel)?;
    let mut must_restart = false;
    for (name, content) in &programs {
        let target = format!("PUT /update/programs/{name}");
        let (answer, _) = board.request(&target, Action::Program(name), content)?;
        let is_new = answer.code == 201;
        must_restart |= is_new;
        println!("{name}: {}", if is_new { "written" } else { "no changes" });
    }
    if must_restart {
        println!("restarting the board to run the new programs...");
        let (_, before) = board.request("POST /update/restart", Action::Restart, &[])?;
        board.wait_restart(&before, None)?;
        has_changed = true;
    }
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
    match answer.content.trim() {
        "" => println!("no setting changes, only the comments"),
        changes => println!("{changes}"),
    }
    println!("the board is restarting to try them out...");
    // With a fixed address, it may be another one from now on.
    let address = lines::find(&file, "net.address").and_then(|address| {
        let ip = address.split('/').next()?.trim().parse().ok()?;
        Some(SocketAddr::new(ip, board.address.port()))
    });
    let (board, now) = board.wait_restart(&before, address)?;
    if now.state != "trial" {
        return Err(
            "the board could not be reached with the new settings, and it has gone back to the \
             usual ones"
                .into(),
        );
    }
    println!(
        "the board answers at {}; confirming them...",
        board.address.ip()
    );
    board.request("POST /update/confirm", Action::Confirm, &[])?;
    println!("settings updated");
    Ok(())
}

/// Brings all the files of the log that the board still has.
fn bring_logs(board: &Board, directory: &Path) -> Result<()> {
    let error = |error| format!("{}: {error}", directory.display());
    fs::create_dir_all(directory).map_err(error)?;
    let (list, _) = board.request("GET /logs", Action::Logs, &[])?;
    if list.content.is_empty() {
        return Err("the board is not saving any log: look for \"log:\" on its screen".into());
    }
    for line in list.content.lines() {
        let number = line
            .split(' ')
            .next()
            .and_then(|number| number.parse().ok());
        let number: u32 = number.ok_or("unexpected answer from the board")?;
        let target = format!("GET /logs/{number}");
        let (log, _) = board.request(&target, Action::Log(number), &[])?;
        // The programs of the board can write anything, and it will be seen in a terminal.
        let text: String = log
            .content
            .chars()
            .map(|c| if c.is_control() && c != '\n' { '?' } else { c })
            .collect();
        let path = directory.join(format!("log-{number:04}.txt"));
        fs::write(&path, &text).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("{}: {} lines", path.display(), text.lines().count());
    }
    println!("the last one is that of the current start");
    Ok(())
}

fn read(path: &str) -> Result<Vec<u8>> {
    let content = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    if !(1..=update::MAX_SIZE).contains(&content.len()) {
        return Err(format!("{path}: it must take up from 1 byte to 1 MB"));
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
        println!("kernel: sending {} KB...", image.len() >> 10);
        let (answer, before) = self.request("PUT /update", Action::Install, image)?;
        if answer.code == 200 {
            println!("kernel: no changes");
            return Ok(false);
        }
        println!("kernel: the board is writing it to the microSD card and restarting...");
        if self.wait_restart(&before, None)?.1.state != "trial" {
            return Err(
                "the new kernel does not work: the board has gone back to the usual one".into(),
            );
        }
        println!("kernel: the new one answers; confirming it...");
        self.request("POST /update/confirm", Action::Confirm, &[])?;
        println!("kernel: updated");
        Ok(true)
    }

    fn check_idle(&self) -> Result<()> {
        match self.status()?.state.as_str() {
            "usual" => Ok(()),
            "trial" => Err("the board is trying out another update: wait 3 minutes".into()),
            _ => Err("the board is already being updated".into()),
        }
    }

    /// Waits until the board answers after having restarted. It may do so at another address:
    /// returns the board with the right one.
    fn wait_restart(&self, before: &Status, other: Option<SocketAddr>) -> Result<(Self, Status)> {
        let other = other.filter(|other| *other != self.address);
        let boards = [Some(self.address), other].map(|address| {
            address.map(|address| Board {
                address,
                key: self.key,
            })
        });
        let mut boards = boards.iter().flatten().cycle();
        let start = Instant::now();
        while start.elapsed() < MAX_WAIT {
            thread::sleep(Duration::from_secs(1));
            // Until it connects to the Wi-Fi again, it does not answer.
            let Some(board) = boards.next() else { break };
            let Ok(now) = board.status() else { continue };
            if now.start != before.start {
                return Ok((*board, now));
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
            .map_err(|error| format!("the board does not answer: {error}"))?;
        match answer.code {
            200 => {}
            404 => {
                return Err(
                    "the board has no \"update.key\" in settings.txt: see \"make key\"".into(),
                );
            }
            code => return Err(format!("unexpected answer from the board: {code}")),
        }
        let find = |name: &str| {
            let mut values = answer
                .content
                .lines()
                .filter_map(|line| line.split_once('='));
            values.find(|(key, _)| *key == name).map(|(_, value)| value)
        };
        let (Some(start), Some(state)) = (find("start"), find("state")) else {
            return Err("unexpected answer: is it a board with zeroos?".into());
        };
        Ok(Status {
            start: start.into(),
            number: find("number").and_then(|number| update::from_hex(number.as_bytes())),
            state: state.into(),
            error: find("error").map(String::from),
        })
    }

    /// Makes a signed request. Returns the answer, and how the board was before.
    fn request(&self, target: &str, action: Action, content: &[u8]) -> Result<(Answer, Status)> {
        // Each request needs a new number.
        let status = self.status()?;
        let number = status
            .number
            .ok_or("the board does not accept updates now")?;
        let signature = update::to_hex(&update::sign(self.key, action, &number, content));
        let headers = format!("X-Signature: {signature}\r\n");
        let answer = exchange(self.address, target, &headers, content)
            .map_err(|error| format!("the connection was lost: {error}"))?;
        match answer.code {
            200..=202 => Ok((answer, status)),
            404 if matches!(action, Action::Logs | Action::Settings) => {
                Err("the kernel of the board cannot do it yet: see \"make update\"".into())
            }
            403 => Err("the key is not the one in settings.txt on the board".into()),
            _ => Err(format!("the board refuses: {}", answer.content.trim())),
        }
    }
}

struct Answer {
    code: u16,
    content: String,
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

    let mut answer = String::new();
    connection.take(MAX_ANSWER).read_to_string(&mut answer)?;
    let (head, content) = answer.split_once("\r\n\r\n").unwrap_or_default();
    let code = head.split(' ').nth(1).and_then(|code| code.parse().ok());
    let code = code.ok_or_else(|| io::Error::other("it is not a web server"))?;
    // If the connection is closed halfway, it must not be taken as the whole content.
    let size = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "));
    if size.and_then(|size| size.parse().ok()) != Some(content.len()) {
        return Err(io::Error::other("the answer is not complete"));
    }
    Ok(Answer {
        code,
        content: content.into(),
    })
}
