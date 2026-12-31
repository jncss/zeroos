//! Sends a kernel and the programs to a board through the network. It confirms the kernel
//! when it works.
//!
//! It runs on the computer: `make update BOARD=192.168.1.50`. See `src/update.rs`.

extern crate alloc;

#[allow(dead_code)]
#[path = "../src/crypto.rs"]
mod crypto;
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
    let [board, key, kernel, programs @ ..] = arguments.as_slice() else {
        return Err("usage: update <board> <key file> <kernel file> [<program file>...]".into());
    };
    let key = fs::read_to_string(key).map_err(|error| format!("{key}: {error}"))?;
    // Everything is read before changing anything on the board.
    let kernel = read(kernel)?;
    let programs: Vec<_> = programs
        .iter()
        .map(|path| {
            let name = Path::new(path).file_name().and_then(|name| name.to_str());
            let name = name.filter(|name| update::is_program(name));
            let name = name.ok_or_else(|| format!("{path}: not a valid name for a program"))?;
            Ok((name, read(path)?))
        })
        .collect::<Result<_>>()?;
    let address = (board.as_str(), 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addresses| addresses.find(SocketAddr::is_ipv4))
        .ok_or_else(|| format!("{board}: unknown address"))?;
    let board = Board {
        address,
        key: key.trim(),
    };

    // The kernel goes first: the programs may need it.
    let mut has_changed = board.update_kernel(&kernel)?;
    let mut must_restart = false;
    for (name, content) in &programs {
        let target = format!("PUT /update/programs/{name}");
        let (code, _) = board.request(&target, Action::Program(name), content)?;
        let is_new = code == 201;
        must_restart |= is_new;
        println!("{name}: {}", if is_new { "written" } else { "no changes" });
    }
    if must_restart {
        println!("restarting the board to run the new programs...");
        let (_, before) = board.request("POST /update/restart", Action::Restart, &[])?;
        board.wait_restart(&before)?;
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

fn read(path: &str) -> Result<Vec<u8>> {
    let content = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    if !(1..=update::MAX_SIZE).contains(&content.len()) {
        return Err(format!("{path}: it must take up from 1 byte to 1 MB"));
    }
    Ok(content)
}

struct Board<'a> {
    address: SocketAddr,
    key: &'a str,
}

impl Board<'_> {
    /// Returns `false` if the board already had this kernel.
    fn update_kernel(&self, image: &[u8]) -> Result<bool> {
        match self.status()?.state.as_str() {
            "usual" => {}
            "trial" => return Err("the board is trying out another kernel: wait 3 minutes".into()),
            _ => return Err("the board is already being updated".into()),
        }
        println!("kernel: sending {} KB...", image.len() >> 10);
        let (code, before) = self.request("PUT /update", Action::Install, image)?;
        if code == 200 {
            println!("kernel: no changes");
            return Ok(false);
        }
        println!("kernel: the board is writing it to the microSD card and restarting...");
        if self.wait_restart(&before)?.state != "trial" {
            return Err(
                "the new kernel does not work: the board has gone back to the usual one".into(),
            );
        }
        println!("kernel: the new one answers; confirming it...");
        self.request("POST /update/confirm", Action::Confirm, &[])?;
        println!("kernel: updated");
        Ok(true)
    }

    /// Waits until the board answers after having restarted.
    fn wait_restart(&self, before: &Status) -> Result<Status> {
        let start = Instant::now();
        while start.elapsed() < MAX_WAIT {
            thread::sleep(Duration::from_secs(1));
            // Until it connects to the Wi-Fi again, it does not answer.
            let Ok(now) = self.status() else { continue };
            if now.start != before.start {
                return Ok(now);
            }
            if now.state == "usual" {
                let error = now.error.unwrap_or_else(|| "unknown error".into());
                return Err(format!("the board could not install it: {error}"));
            }
        }
        Err("the board does not answer; if it does not come back, unplug it and plug it in".into())
    }

    fn status(&self) -> Result<Status> {
        let (code, content) = exchange(self.address, "GET /update", "", &[])
            .map_err(|error| format!("the board does not answer: {error}"))?;
        match code {
            200 => {}
            404 => {
                return Err(
                    "the board has no \"update.key\" in settings.txt: see \"make key\"".into(),
                );
            }
            _ => return Err(format!("unexpected answer from the board: {code}")),
        }
        let find = |name: &str| {
            let mut values = content.lines().filter_map(|line| line.split_once('='));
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

    /// Makes a signed request. Returns the status code, and how the board was before.
    fn request(&self, target: &str, action: Action, content: &[u8]) -> Result<(u16, Status)> {
        // Each request needs a new number.
        let status = self.status()?;
        let number = status
            .number
            .ok_or("the board does not accept updates now")?;
        let signature = update::to_hex(&update::sign(self.key, action, &number, content));
        let headers = format!("X-Signature: {signature}\r\n");
        let (code, answer) = exchange(self.address, target, &headers, content)
            .map_err(|error| format!("the connection was lost: {error}"))?;
        match code {
            200..=202 => Ok((code, status)),
            403 => Err("the key is not the one in settings.txt on the board".into()),
            _ => Err(format!("the board refuses: {}", answer.trim())),
        }
    }
}

/// Sends an HTTP request. Returns the status code and the content of the answer.
fn exchange(
    board: SocketAddr,
    target: &str,
    headers: &str,
    content: &[u8],
) -> io::Result<(u16, String)> {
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
    connection.take(1 << 16).read_to_string(&mut answer)?;
    let (head, content) = answer.split_once("\r\n\r\n").unwrap_or_default();
    let code = head.split(' ').nth(1).and_then(|code| code.parse().ok());
    let code = code.ok_or_else(|| io::Error::other("it is not a web server"))?;
    Ok((code, content.into()))
}
