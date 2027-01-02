//! The administration page in a browser, without a window. It has to be Chrome or Chromium, which
//! obey through a WebSocket (Chrome DevTools Protocol).

use crate::{
    Board, Check, copy,
    network::{ADMIN, NAME, changed, get},
    new_card, read,
    router::Router,
};
use std::{
    env, fs,
    io::{self, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Why the test cannot be done.
pub const MISSING: &str = "there is no Chrome nor Chromium";

/// Name of the board.
const HOST: &str = "zeroos-emulator.local";
const STEPS: &str = include_str!("page.js");
const ACCOUNT: &str = "admin.user=somebody\nadmin.password=made-up password\n";

pub fn page(directory: &str) -> Check {
    let browser = find().ok_or(MISSING)?;
    let router = Router::start(&[ADMIN], &[]);
    let card = new_card(directory, &format!("{NAME}{ACCOUNT}programs.startup=web\n"));
    copy(&card, "build/examples/web.elf", "programs/web.elf");
    copy(&card, "tests/db/goisam.db", "shop.db");
    let mut board = Board::start_with_network(directory, &card, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;
    let address = router.address(ADMIN);
    let head = get(&address, "GET", "/")?;
    if !head.starts_with("HTTP/1.1 200 OK") || !head.contains("frame-ancestors 'none'") {
        return Err(format!("the page is not as it should be:\n{head}"));
    }

    // As at home: by its name, for which a browser does not give what it gives to this computer.
    let mut browser = Browser::start(browser, directory, &address)?;
    browser.open(&format!("http://{HOST}:{ADMIN}/"))?;
    browser.run("signIn('somebody', 'wrong', 'Wrong user or password')")?;
    board.wait(5, "admin", "wrong user or password from")?;
    browser.run("signIn('somebody', 'made-up password', 'Overview')")?;
    browser.run("everySection()")?;
    browser.run("programs()")?;
    browser.run("files()")?;
    browser.run("database()")?;
    browser.run("structure()")?;
    browser.run("newDatabase()")?;
    browser.run("origins()")?;
    browser.run("closed()")?;
    browser.run("scripts()")?;
    board.during(|_| {}, || browser.run("settings()"))?;
    if !read(&card, "settings.txt")?.contains("time.zone=Europe/Lisbon") {
        return Err("the new settings are not on the card".into());
    }
    let image = changed(
        "connected to the cable of the emulator",
        "CONNECTED to the cable of the emulator",
    );
    let digits: String = image.iter().map(|byte| format!("{byte:02x}")).collect();
    board.during(|_| {}, || browser.run(&format!("kernel('{digits}')")))?;
    board.expect("      ", "net", "CONNECTED")?;
    board.wait(10, "trial", "new kernel confirmed")?;
    browser.run("signOut()")?;
    board.expect_not("FATAL ")
}

/// Apart from the rest, so that both can be done at once.
pub fn network(directory: &str) -> Check {
    let browser = find().ok_or(MISSING)?;
    let router = Router::start(&[ADMIN, 8080, 8082], &[]);
    let card = new_card(directory, &format!("{NAME}{ACCOUNT}programs.startup=chat,web\n"));
    for name in ["chat", "web"] {
        let file = format!("build/examples/{name}.elf");
        copy(&card, &file, &format!("programs/{name}.elf"));
    }
    let mut board = Board::start_with_network(directory, &card, &router);
    board.wait(20, "net", "name zeroos-emulator.local")?;
    let mut browser = Browser::start(browser, directory, &router.address(ADMIN))?;
    browser.open(&format!("http://{HOST}:{ADMIN}/"))?;
    browser.run("signIn('somebody', 'made-up password', 'Overview')")?;
    let visits = [8082, 8080, 8080].map(|port| TcpStream::connect(router.address(port)).unwrap());
    browser.run("connections()")?;
    drop(visits);
    browser.run("noConnections()")?;
    browser.run("network()")?;
    browser.run("wake()")?;
    let woken = router.woken.lock().unwrap().clone();
    // The second one, twice: also from "Schedule".
    let (first, second) = ([2, 0, 0, 0, 0, 1], [2, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE]);
    if woken != [vec![first; 3], vec![second; 6]].concat() {
        return Err(format!("the board has tried to turn on {woken:x?}"));
    }
    board.wait(5, "cron", "wake Office")?;
    browser.run("signOut()")?;
    board.expect_not("FATAL ")
}

/// The command for the browser of this computer.
fn find() -> Option<Command> {
    const NAMES: [&str; 4] = [
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
    ];
    const FLATPAKS: [&str; 2] = ["org.chromium.Chromium", "com.google.Chrome"];
    let works = |command: &mut Command| {
        let command = command.stdout(Stdio::null()).stderr(Stdio::null());
        command.status().is_ok_and(|status| status.success())
    };
    for name in NAMES {
        if works(Command::new(name).arg("--version")) {
            return Some(Command::new(name));
        }
    }
    for name in FLATPAKS {
        if works(Command::new("flatpak").args(["info", name])) {
            let here = env::current_dir().unwrap();
            let mut command = Command::new("flatpak");
            command.args(["run", "--die-with-parent"]);
            command.arg(format!("--filesystem={}", here.join("build").display()));
            command.arg(name);
            return Some(command);
        }
    }
    None
}

struct Browser {
    process: Child,
    socket: TcpStream,
    requests: u32,
    /// The one of the page.
    session: String,
}

impl Browser {
    /// For it, there is only the board, at `address`: what browsers ask for by themselves does not leave
    /// this computer, nor take up the board.
    fn start(mut command: Command, directory: &str, address: &str) -> Result<Self, String> {
        // Its own profile, and not that of whoever is using the computer.
        let profile = env::current_dir().unwrap().join(directory).join("profile");
        command.args([
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--disable-background-networking",
            "--disable-component-update",
            "--remote-debugging-port=0",
        ]);
        command.arg(format!("--user-data-dir={}", profile.display()));
        command.arg(format!(
            "--host-resolver-rules=MAP {HOST} {address}, MAP * ~NOTFOUND"
        ));
        command.arg("about:blank");
        let output = fs::File::create(format!("{directory}/browser.txt")).unwrap();
        let command = command.stdin(Stdio::null()).stdout(Stdio::null());
        let process = command.stderr(output).spawn();
        let mut process = process.map_err(|error| format!("the browser: {error}"))?;
        match connect(&profile.join("DevToolsActivePort")) {
            Ok(socket) => Ok(Self {
                process,
                socket,
                requests: 0,
                session: String::new(),
            }),
            Err(error) => {
                let _ = process.kill();
                let _ = process.wait();
                Err(format!("the browser does not answer: {error}"))
            }
        }
    }

    /// Opens a page, and prepares it for the steps.
    fn open(&mut self, url: &str) -> Check {
        let answer = self.ask(
            "Target.createTarget",
            &format!("{{\"url\":{}}}", quote(url)),
        )?;
        let target = find_text(&answer, "targetId")?;
        let parameters = format!("{{\"targetId\":{},\"flatten\":true}}", quote(&target));
        let answer = self.ask("Target.attachToTarget", &parameters)?;
        self.session = find_text(&answer, "sessionId")?;
        let end = Instant::now() + Duration::from_secs(20);
        while self.evaluate("String(!!document.querySelector('.login form'))")? != "true" {
            if Instant::now() > end {
                let text = self.evaluate("location.href + '\\n' + document.body.innerText")?;
                return Err(format!("the page does not open:\n{text}"));
            }
            thread::sleep(Duration::from_millis(100));
        }
        let parameters = format!("{{\"expression\":{}}}", quote(STEPS));
        let answer = self.ask("Runtime.evaluate", &parameters)?;
        match answer.contains("exceptionDetails") {
            true => Err(format!("page.js: {answer}")),
            false => Ok(()),
        }
    }

    /// Runs one of the steps.
    fn run(&mut self, step: &str) -> Check {
        let result = self.evaluate(&format!(
            "steps.{step}.then(() => 'done', (error) => String(error.message))"
        ))?;
        match result.as_str() {
            "done" => Ok(()),
            _ => Err(format!("{}: {result}", &step[..step.len().min(40)])),
        }
    }

    /// The text that an expression gives, now or later.
    fn evaluate(&mut self, expression: &str) -> Result<String, String> {
        // Like this, the answer does not have anything to be escaped.
        let expression = format!("(async () => encodeURIComponent(await ({expression})))()");
        let parameters = format!(
            "{{\"expression\":{},\"awaitPromise\":true}}",
            quote(&expression)
        );
        let answer = self.ask("Runtime.evaluate", &parameters)?;
        let value = find_text(&answer, "value").map_err(|_| answer.clone())?;
        decode(&value).ok_or(answer)
    }

    fn ask(&mut self, method: &str, parameters: &str) -> Result<String, String> {
        self.requests += 1;
        let id = self.requests;
        let session = match self.session.as_str() {
            "" => String::new(),
            session => format!(",\"sessionId\":{}", quote(session)),
        };
        let request =
            format!("{{\"id\":{id},\"method\":\"{method}\",\"params\":{parameters}{session}}}");
        let text = |error: io::Error| format!("the browser, {method}: {error}");
        send(&mut self.socket, request.as_bytes()).map_err(text)?;
        // In between, it may tell other things.
        loop {
            let answer = receive(&mut self.socket).map_err(text)?;
            if answer.starts_with(&format!("{{\"id\":{id},")) {
                return Ok(answer);
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.session.clear();
        let _ = self.ask("Browser.close", "{}");
        for _ in 0..50 {
            if self.process.try_wait().is_ok_and(|state| state.is_some()) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Opens the WebSocket that the browser tells about in a file, once it has started.
fn connect(file: &std::path::Path) -> Result<TcpStream, String> {
    let end = Instant::now() + Duration::from_secs(30);
    let (port, path) = loop {
        let text = fs::read_to_string(file).unwrap_or_default();
        if let Some((port, path)) = text.split_once('\n')
            && !path.is_empty()
        {
            break (String::from(port), String::from(path.trim()));
        }
        if Instant::now() > end {
            return Err(format!("there is no {}", file.display()));
        }
        thread::sleep(Duration::from_millis(50));
    };
    let exchange = || {
        let mut socket = TcpStream::connect(format!("127.0.0.1:{port}"))?;
        // The longest step waits for the board to restart.
        socket.set_read_timeout(Some(Duration::from_secs(120)))?;
        write!(
            socket,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n"
        )?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        match head.starts_with(b"HTTP/1.1 101") {
            true => Ok(socket),
            false => Err(io::Error::other(String::from_utf8_lossy(&head))),
        }
    };
    exchange().map_err(|error| error.to_string())
}

/// Sends a message of a WebSocket, in a single frame.
fn send(socket: &mut TcpStream, text: &[u8]) -> io::Result<()> {
    const WHOLE_TEXT: u8 = 0x81;
    const MASKED: u8 = 0x80;
    let mut frame = vec![WHOLE_TEXT];
    match text.len() {
        size @ 0..126 => frame.push(MASKED | size as u8),
        size @ 126..0x1_0000 => {
            frame.push(MASKED | 126);
            frame.extend((size as u16).to_be_bytes());
        }
        size => {
            frame.push(MASKED | 127);
            frame.extend((size as u64).to_be_bytes());
        }
    }
    // It is compulsory, but with zeros it does not change anything.
    frame.extend([0; 4]);
    frame.extend(text);
    socket.write_all(&frame)
}

/// Receives a whole message, which may come in several frames.
fn receive(socket: &mut TcpStream) -> io::Result<String> {
    const LAST: u8 = 0x80;
    let mut message = Vec::new();
    loop {
        let mut head = [0; 2];
        socket.read_exact(&mut head)?;
        let size = match head[1] & 0x7F {
            126 => {
                let mut size = [0; 2];
                socket.read_exact(&mut size)?;
                u64::from(u16::from_be_bytes(size))
            }
            127 => {
                let mut size = [0; 8];
                socket.read_exact(&mut size)?;
                u64::from_be_bytes(size)
            }
            size => size.into(),
        };
        let mut content = vec![0; size as usize];
        socket.read_exact(&mut content)?;
        match head[0] & 0x0F {
            0..3 => message.extend(content),
            8 => return Err(io::Error::other("it has closed")),
            // To see whether this end is still here.
            _ => continue,
        }
        if head[0] & LAST != 0 {
            return String::from_utf8(message).map_err(io::Error::other);
        }
    }
}

/// A text as JSON wants it.
fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for letter in text.chars() {
        match letter {
            '"' | '\\' => quoted.extend(['\\', letter]),
            '\0'..' ' => quoted += &format!("\\u{:04x}", letter as u32),
            _ => quoted.push(letter),
        }
    }
    quoted + "\""
}

/// A text of an answer, which must not have anything escaped.
fn find_text(answer: &str, name: &str) -> Result<String, String> {
    let start = format!("\"{name}\":\"");
    let rest = answer.split_once(&start).map(|(_, rest)| rest);
    let text = rest.and_then(|rest| rest.split_once('"'));
    text.map(|(text, _)| text.into())
        .ok_or_else(|| format!("the browser does not give {name}: {answer}"))
}

/// The opposite of `encodeURIComponent`.
fn decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = Vec::from(parts.next()?);
    for part in parts {
        bytes.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        bytes.extend(part[2..].bytes());
    }
    String::from_utf8(bytes).ok()
}
