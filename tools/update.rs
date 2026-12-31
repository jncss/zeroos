//! Sends a kernel to a board through the network, and confirms it when it works.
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
    let [board, kernel, key] = arguments.as_slice() else {
        return Err("usage: update <board> <kernel file> <key file>".into());
    };
    let key = fs::read_to_string(key).map_err(|error| format!("{key}: {error}"))?;
    let key = key.trim();
    let image = fs::read(kernel).map_err(|error| format!("{kernel}: {error}"))?;
    if !(1..=update::MAX_SIZE).contains(&image.len()) {
        return Err(format!("{kernel}: it must take up from 1 byte to 1 MB"));
    }
    let board = (board.as_str(), 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addresses| addresses.find(SocketAddr::is_ipv4))
        .ok_or_else(|| format!("{board}: unknown address"))?;

    let before = status(board)?;
    match before.state.as_str() {
        "usual" => {}
        "trial" => return Err("the board is trying out another kernel: wait 3 minutes".into()),
        _ => return Err("the board is already being updated".into()),
    }
    println!("sending {} KB...", image.len() >> 10);
    request(board, &key, "PUT /update", Action::Install, &before, &image)?;

    println!("the board is writing it to the microSD card and restarting...");
    let after = wait_restart(board, &before)?;
    if after.state != "trial" {
        return Err(
            "the new kernel does not work: the board has gone back to the usual one".into(),
        );
    }
    println!("the new kernel answers; confirming it...");
    request(
        board,
        &key,
        "POST /update/confirm",
        Action::Confirm,
        &after,
        &[],
    )?;
    println!("updated: this is now the usual kernel");
    Ok(())
}

/// Waits until the board answers after having restarted.
fn wait_restart(board: SocketAddr, before: &Status) -> Result<Status> {
    let start = Instant::now();
    while start.elapsed() < MAX_WAIT {
        thread::sleep(Duration::from_secs(1));
        // Until it connects to the Wi-Fi again, it does not answer.
        let Ok(now) = status(board) else { continue };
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

fn status(board: SocketAddr) -> Result<Status> {
    let (code, content) = exchange(board, "GET /update", "", &[])
        .map_err(|error| format!("the board does not answer: {error}"))?;
    match code {
        200 => {}
        404 => {
            return Err("the board has no \"update.key\" in settings.txt: see \"make key\"".into());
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

/// Makes a signed request.
fn request(
    board: SocketAddr,
    key: &str,
    target: &str,
    action: Action,
    status: &Status,
    content: &[u8],
) -> Result<()> {
    let number = status
        .number
        .ok_or("the board does not accept updates now")?;
    let signature = update::to_hex(&update::sign(key, action, &number, content));
    let headers = format!("X-Signature: {signature}\r\n");
    let (code, answer) = exchange(board, target, &headers, content)
        .map_err(|error| format!("the connection was lost: {error}"))?;
    match code {
        200 | 202 => Ok(()),
        403 => Err("the key is not the one in settings.txt on the board".into()),
        _ => Err(format!("the board refuses: {}", answer.trim())),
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
