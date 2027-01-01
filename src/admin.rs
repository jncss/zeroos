//! Port to manage the board. It is part of the kernel, not a program. There is a web page, for
//! whoever has the user and the password, and what the computer asks for with its key (see
//! `computer`). What is not in the settings is not there, and without either the port is closed.
//!
//! There is no HTTPS, so the page does by itself what matters most. The password never travels:
//! whoever signs in proves that they know it by answering to a number that the board gives. Each
//! end then works out the same keys, which nobody else knows (see `agreement`), and from there on
//! every request and every answer is encrypted and signed with them.
//!
//! The code in `admin/app` is the other end: both have to change together.

mod agreement;
mod api;
mod computer;
mod databases;
mod files;
mod json;
mod tools;

use crate::{
    abi::Error,
    crypto,
    lock::Mutex,
    mailbox, random, restart, sched,
    settings::{self, Access, Account},
    socket::{Listener, Socket},
    timer, trial,
    update::{KERNEL_SIZE, from_hex, to_hex},
};
use agreement::{Agreement, Pair};
use alloc::{format, string::String, sync::Arc, vec::Vec};
use computer::Computer;
use core::{
    net::Ipv4Addr,
    sync::atomic::{
        AtomicU16, AtomicUsize,
        Ordering::{AcqRel, Acquire, Relaxed},
    },
};
use json::Object;

const INDEX: &[u8] = include_bytes!("admin/index.html");
/// These two are compressed when the kernel is built (see `build.rs`).
const SCRIPT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.js.gz"));
const STYLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/style.css.gz"));
const ICON: &[u8] = include_bytes!("admin/icon.svg");

/// Rounds to get the key from the password.
const ROUNDS: u32 = 50_000;
/// How long the number given to sign in can be used.
const NONCE_MS: u64 = 60_000;
const MAX_SESSIONS: usize = 8;
/// A session ends if it is not used for this long. An open page uses it all the time.
const SESSION_MS: u64 = 10 * 60_000;

/// Wrong passwords in a row from the same address, and how long it has to wait after them.
const MAX_FAILURES: u32 = 5;
const LOCKED_MS: u64 = 30_000;
/// Addresses whose failures are remembered.
const MAX_SUSPECTS: usize = 32;

/// Visits attended to at the same time.
const MAX_VISITS: usize = 8;
/// Longest time without anything arriving or being sent, and for the whole request.
const IDLE_MS: u64 = 10_000;
const MAX_REQUEST_MS: u64 = 120_000;
const MAX_HEAD: usize = 8 << 10;
/// Largest content, for whoever has signed in and for the others. The largest thing
/// that arrives at once is a kernel.
const MAX_CONTENT: usize = KERNEL_SIZE + (4 << 10);
const MAX_LOGIN: usize = 1 << 10;

/// The one of the page, or 0 if there is none.
static PORT: AtomicU16 = AtomicU16::new(0);
static VISITS: AtomicUsize = AtomicUsize::new(0);

struct Server {
    page: Option<Service>,
    computer: Option<Computer>,
}

/// The page, for whoever signs in.
struct Service {
    user: String,
    /// Obtained from the password.
    key: [u8; 32],
    salt: [u8; 16],
    /// Only this start of the board knows it.
    secret: [u8; 32],
    /// To agree on the keys of the sessions.
    pair: Pair,
    sessions: Mutex<Vec<Session>>,
    suspects: Mutex<Vec<Suspect>>,
}

struct Session {
    number: [u8; 16],
    signing_key: [u8; 32],
    encryption_key: [u8; 32],
    counts: Counts,
    used_at: u64,
}

/// Numbers of the requests of a session: none can be used twice. They may arrive out of order.
struct Counts {
    recent: Vec<u64>,
    /// All of them up to this one are considered used.
    floor: u64,
}

impl Counts {
    const MAX_RECENT: usize = 64;

    /// Returns `false` if it had already been used, or if it is too old to know.
    fn take(&mut self, count: u64) -> bool {
        if count <= self.floor || self.recent.contains(&count) {
            return false;
        }
        self.recent.push(count);
        if self.recent.len() > Self::MAX_RECENT
            && let Some(oldest) = self.recent.iter().copied().min()
        {
            self.floor = oldest;
            self.recent.retain(|&other| other > oldest);
        }
        true
    }
}

struct Suspect {
    address: Ipv4Addr,
    failures: u32,
    last_at: u64,
}

struct Request {
    /// Without the content.
    head: String,
    content: Vec<u8>,
    /// How long the content has taken to arrive, in milliseconds.
    duration: u64,
}

impl Request {
    fn method(&self) -> &str {
        self.head.split(' ').next().unwrap_or_default()
    }

    fn path(&self) -> &str {
        let target = self.head.split(' ').nth(1).unwrap_or_default();
        target.split('?').next().unwrap_or_default()
    }

    /// Value of a header, whose name is not case-sensitive.
    fn header(&self, name: &str) -> Option<&str> {
        header(&self.head, name)
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = head.lines().skip(1).filter_map(|line| line.split_once(':'));
    let found = lines.find(|(other, _)| other.eq_ignore_ascii_case(name));
    found.map(|(_, value)| value.trim())
}

struct Reply {
    /// Code, text and, if needed, more headers.
    status: String,
    kind: &'static str,
    content: Vec<u8>,
}

impl Reply {
    fn new(status: &str, kind: &'static str, content: impl Into<Vec<u8>>) -> Self {
        Self {
            status: status.into(),
            kind,
            content: content.into(),
        }
    }

    fn text(status: &str, content: &str) -> Self {
        Self::new(status, "text/plain", content)
    }

    fn not_found() -> Self {
        Self::text("404 Not Found", "not found")
    }

    /// The page has to ask for the password again.
    fn unauthorized() -> Self {
        Self::text("401 Unauthorized", "the session has ended")
    }

    fn build(self) -> Vec<u8> {
        let Self {
            status,
            kind,
            content,
        } = self;
        let size = content.len();
        // The page only has what the board gives, and nobody can put it inside another one.
        let head = format!(
            "HTTP/1.1 {status}\r\n\
             Content-Type: {kind}; charset=utf-8\r\n\
             Content-Length: {size}\r\n\
             Cache-Control: no-store\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; \
             connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'\r\n\
             X-Content-Type-Options: nosniff\r\n\
             Referrer-Policy: no-referrer\r\n\
             Connection: close\r\n\
             \r\n"
        );
        let mut reply = head.into_bytes();
        reply.extend(content);
        reply
    }
}

/// Starts it if the settings have a user and a password, or a key. It takes its port before any
/// program can. The card must be mounted.
pub fn start() {
    let access = match settings::access(&trial::settings().unwrap_or_default()) {
        Ok(access) => access,
        Err(error) => return error!("admin", "{}: {error}", settings::FILE),
    };
    let (port, has_page) = (access.port, access.account.is_some());
    if !has_page && access.update_key.is_none() {
        return;
    }
    let listener = match Listener::open(port) {
        Ok(listener) => listener,
        Err(error) => return error!("admin", "port {port}: {error}"),
    };
    if sched::spawn("admin", move || run(&listener, access)) && has_page {
        PORT.store(port, Relaxed);
    }
}

/// Port of the page, if there is one.
pub fn port() -> Option<u16> {
    Some(PORT.load(Relaxed)).filter(|&port| port != 0)
}

/// Task: attends to the visits, each one in a task of its own.
fn run(listener: &Listener, access: Access) {
    const ACCEPT_MS: u64 = 1_000;
    let server = Server {
        page: access.account.and_then(Service::new),
        computer: access.update_key.and_then(Computer::new),
    };
    if server.page.is_none() && server.computer.is_none() {
        return error!("admin", "not available: there are no random numbers");
    }
    let server = Arc::new(server);
    while !restart::is_coming() {
        // Without room, those who come wait for their turn in the queue of the port.
        if VISITS.load(Acquire) >= MAX_VISITS {
            sched::sleep_ms(10);
            continue;
        }
        let Ok(socket) = listener.accept(ACCEPT_MS) else {
            continue;
        };
        VISITS.fetch_add(1, AcqRel);
        let server = server.clone();
        let is_started = sched::spawn("admin visit", move || {
            server.attend(&socket);
            drop(socket);
            VISITS.fetch_sub(1, AcqRel);
        });
        if !is_started {
            VISITS.fetch_sub(1, AcqRel);
        }
    }
}

impl Server {
    fn attend(&self, socket: &Socket) {
        let Ok((address, _)) = socket.remote() else {
            return;
        };
        let reply = match self.receive(socket) {
            Ok(Some(request)) => self.answer(&request, address),
            Ok(None) => return,
            Err(reply) => reply,
        };
        let reply = reply.build();
        let mut rest = &reply[..];
        while !rest.is_empty() {
            match socket.send_within(rest, IDLE_MS) {
                Ok(sent) => rest = &rest[sent..],
                Err(_) => return,
            }
        }
    }

    /// Receives a request. Returns `None` if the other end leaves.
    fn receive(&self, socket: &Socket) -> Result<Option<Request>, Reply> {
        const PIECE: usize = 64 << 10;
        let end = timer::uptime_ms() + MAX_REQUEST_MS;
        let receive = || {
            if timer::uptime_ms() >= end {
                return Err(Error::Timeout);
            }
            let data = socket.receive(PIECE, IDLE_MS)?;
            (!data.is_empty()).then_some(data).ok_or(Error::Lost)
        };
        let mut data = Vec::new();
        let head_end = loop {
            if let Some(end) = data.windows(4).position(|end| end == b"\r\n\r\n") {
                break end;
            }
            if data.len() > MAX_HEAD {
                return Err(Reply::text(
                    "431 Request Header Fields Too Large",
                    "too large",
                ));
            }
            // Browsers sometimes connect in advance and do not ask for anything.
            let Ok(more) = receive() else {
                return Ok(None);
            };
            data.extend(more);
        };
        let bad_request = || Reply::text("400 Bad Request", "bad request");
        let mut content = data.split_off(head_end + 4);
        data.truncate(head_end);
        let head = String::from_utf8(data).map_err(|_| bad_request())?;
        let size = match header(&head, "Content-Length") {
            Some(size) => size.parse().map_err(|_| bad_request())?,
            None => 0,
        };
        let has_session = self
            .page
            .as_ref()
            .is_some_and(|page| page.has_session(&head));
        // It is checked later: all the content is needed.
        let is_signed = self.computer.is_some() && header(&head, "X-Signature").is_some();
        let limit = match (has_session, is_signed) {
            (true, _) => MAX_CONTENT,
            (_, true) => KERNEL_SIZE,
            _ => MAX_LOGIN,
        };
        if size > limit {
            return Err(Reply::text("413 Content Too Large", "too large"));
        }
        content
            .try_reserve_exact(size.saturating_sub(content.len()))
            .map_err(|_| Reply::text("503 Service Unavailable", "not enough memory"))?;
        let start = timer::uptime_ms();
        while content.len() < size {
            let Ok(more) = receive() else {
                return Ok(None);
            };
            content.extend(more);
        }
        content.truncate(size);
        Ok(Some(Request {
            head,
            content,
            duration: timer::uptime_ms() - start,
        }))
    }

    fn answer(&self, request: &Request, address: Ipv4Addr) -> Reply {
        let page = self.page.as_ref();
        let reply = page.and_then(|page| page.answer(request, address));
        let computer = || {
            self.computer
                .as_ref()
                .map(|computer| computer.answer(request))
        };
        reply.or_else(computer).unwrap_or_else(Reply::not_found)
    }
}

impl Service {
    fn new(account: Account) -> Option<Self> {
        // The same after each start, so that an open page can sign in again by itself, but
        // different for each board.
        let serial = mailbox::serial_number().unwrap_or(0).to_le_bytes();
        let salt = crypto::sha256(&[b"zeroos admin\n", &serial, account.user.as_bytes()]);
        let salt = *salt.first_chunk()?;
        Some(Self {
            key: crypto::slow_key(account.password.as_bytes(), &salt, ROUNDS),
            user: account.user,
            salt,
            secret: random::bytes()?,
            pair: Pair::new(random::bytes()?),
            sessions: Mutex::new(Vec::new()),
            suspects: Mutex::new(Vec::new()),
        })
    }

    /// Answers whatever has to do with the page, or returns `None`.
    fn answer(&self, request: &Request, address: Ipv4Addr) -> Option<Reply> {
        let ok = |kind, content| Reply::new("200 OK", kind, content);
        let compressed =
            |kind, content| Reply::new("200 OK\r\nContent-Encoding: gzip", kind, content);
        Some(match (request.method(), request.path()) {
            ("GET", "/") => ok("text/html", INDEX),
            ("GET", "/app.js") => compressed("text/javascript", SCRIPT),
            ("GET", "/style.css") => compressed("text/css", STYLE),
            ("GET", "/icon.svg") => ok("image/svg+xml", ICON),
            ("GET", "/api/hello") => Reply::new("200 OK", "application/json", self.hello()),
            ("POST", "/api/login") => self.login(request, address),
            ("POST", path) => self.act(request, path.strip_prefix("/api/")?, address),
            _ => return None,
        })
    }

    /// What is needed to sign in. Anybody on the network can see it.
    fn hello(&self) -> String {
        // It is not kept anywhere: the board recognizes it because only it could make it.
        let time = timer::uptime_ms().to_le_bytes();
        let nonce = [&time[..], &self.nonce_mark(&time)].concat();
        let start = crypto::hmac_sha256(&self.secret, &[b"start"]);
        Object::new()
            .text("start", &to_hex(&start[..8]))
            .text("salt", &to_hex(&self.salt))
            .number("rounds", ROUNDS)
            .text("nonce", &to_hex(&nonce))
            .text("key", &to_hex(&self.pair.public))
            .end()
    }

    fn nonce_mark(&self, time: &[u8; 8]) -> [u8; 16] {
        let mark = crypto::hmac_sha256(&self.secret, &[b"nonce", time]);
        core::array::from_fn(|i| mark[i])
    }

    fn is_nonce(&self, nonce: &[u8; 24]) -> bool {
        let (time, mark) = nonce.split_at(8);
        let time: [u8; 8] = core::array::from_fn(|i| time[i]);
        let age = timer::uptime_ms().checked_sub(u64::from_le_bytes(time));
        crypto::is_equal(&self.nonce_mark(&time), mark) && age.is_some_and(|age| age < NONCE_MS)
    }

    /// The content has four lines: the user, the number given by `hello`, the public key of the
    /// browser, and the proof that it knows the password.
    ///
    /// Whoever repeats a login seen on the network gets a session, but not its key.
    fn login(&self, request: &Request, address: Ipv4Addr) -> Reply {
        if self.is_locked(address) {
            let error = "too many wrong passwords: wait half a minute";
            return Reply::text("429 Too Many Requests", error);
        }
        let content = str::from_utf8(&request.content).unwrap_or_default();
        let mut lines = content.split('\n');
        let mut next = || lines.next().unwrap_or_default();
        let (user, nonce, key, proof) = (next(), next(), next(), next());
        let nonce = from_hex::<24>(nonce.as_bytes()).filter(|nonce| self.is_nonce(nonce));
        let Some(nonce) = nonce else {
            return Reply::text("409 Conflict", "it has taken too long: try again");
        };
        // A page that was open before changing the kernel may do this in another way.
        let key = from_hex::<32>(key.as_bytes());
        let agreement = key.and_then(|key| self.pair.agree(&self.key, user, &nonce, &key));
        let Some(Agreement {
            browser_proof,
            board_proof,
            signing_key,
            encryption_key,
        }) = agreement
        else {
            let error = "this page is from another version of ZeroOS: reload it";
            return Reply::text("409 Conflict", error);
        };
        let proof = from_hex::<32>(proof.as_bytes()).unwrap_or_default();
        if !crypto::is_equal(&browser_proof, &proof) || user != self.user {
            self.note_failure(address);
            return Reply::text("403 Forbidden", "wrong user or password");
        }
        self.suspects
            .with(|suspects| suspects.retain(|suspect| suspect.address != address));
        let Some(number) = random::bytes() else {
            return Reply::text("503 Service Unavailable", "there are no random numbers");
        };
        let now = timer::uptime_ms();
        let session = Session {
            number,
            signing_key,
            encryption_key,
            counts: Counts {
                recent: Vec::new(),
                floor: 0,
            },
            used_at: now,
        };
        self.sessions.with(|sessions| {
            sessions.retain(|session| now < session.used_at + SESSION_MS);
            if sessions.len() >= MAX_SESSIONS {
                let ages = sessions.iter().enumerate();
                let oldest = ages.min_by_key(|(_, session)| session.used_at);
                if let Some((oldest, _)) = oldest {
                    sessions.remove(oldest);
                }
            }
            sessions.push(session);
        });
        detail!("admin", "{} signs in from {address}", self.user);
        let answer = Object::new()
            .text("session", &to_hex(&number))
            // The browser checks it, to know that it is talking to the board.
            .text("proof", &to_hex(&board_proof));
        Reply::new("200 OK", "application/json", answer.end())
    }

    fn is_locked(&self, address: Ipv4Addr) -> bool {
        self.suspects.with(|suspects| {
            let now = timer::uptime_ms();
            suspects.iter().any(|suspect| {
                suspect.address == address
                    && suspect.failures >= MAX_FAILURES
                    && now < suspect.last_at + LOCKED_MS
            })
        })
    }

    fn note_failure(&self, address: Ipv4Addr) {
        let now = timer::uptime_ms();
        let failures = self.suspects.with(|suspects| {
            suspects.retain(|suspect| now < suspect.last_at + LOCKED_MS);
            if let Some(suspect) = suspects.iter_mut().find(|other| other.address == address) {
                suspect.failures += 1;
                suspect.last_at = now;
                return suspect.failures;
            }
            if suspects.len() >= MAX_SUSPECTS {
                suspects.remove(0);
            }
            suspects.push(Suspect {
                address,
                failures: 1,
                last_at: now,
            });
            1
        });
        warning!(
            "admin",
            "wrong user or password from {address} ({failures})"
        );
    }

    fn has_session(&self, head: &str) -> bool {
        let number = header(head, "X-Session").and_then(|number| from_hex(number.as_bytes()));
        number.is_some_and(|number| self.with_session(number, |_| ()).is_some())
    }

    fn with_session<R>(&self, number: [u8; 16], f: impl FnOnce(&mut Session) -> R) -> Option<R> {
        let now = timer::uptime_ms();
        self.sessions.with(|sessions| {
            let session = sessions.iter_mut().find(|session| {
                crypto::is_equal(&session.number, &number) && now < session.used_at + SESSION_MS
            });
            session.map(f)
        })
    }

    /// Checks a request of a session, does what it asks for and encrypts the answer.
    fn act(&self, request: &Request, action: &str, address: Ipv4Addr) -> Reply {
        let header = |name| request.header(name);
        let number = header("X-Session").and_then(|number| from_hex(number.as_bytes()));
        let count = header("X-Count").and_then(|count| count.parse::<u64>().ok());
        let signature = header("X-Signature").and_then(|text| from_hex::<32>(text.as_bytes()));
        let (Some(number), Some(count), Some(signature)) = (number, count, signature) else {
            return Reply::unauthorized();
        };
        // Outside the lock: with a large content it takes a moment.
        let keys = self.with_session(number, |session| {
            (session.signing_key, session.encryption_key)
        });
        let Some((signing_key, encryption_key)) = keys else {
            return Reply::unauthorized();
        };
        let title = format!("request\n{action}\n{count}\n");
        let expected = crypto::hmac_sha256(&signing_key, &[title.as_bytes(), &request.content]);
        let is_valid = crypto::is_equal(&expected, &signature)
            && self.with_session(number, |session| {
                session.used_at = timer::uptime_ms();
                session.counts.take(count)
            }) == Some(true);
        if !is_valid {
            return Reply::unauthorized();
        }
        let mut content = request.content.clone();
        apply_mask(&encryption_key, 0, count, &mut content);
        let result = match action {
            "logout" => {
                self.sessions
                    .with(|sessions| sessions.retain(|session| session.number != number));
                detail!("admin", "{} signs out from {address}", self.user);
                Ok(Vec::new())
            }
            // To measure the network: the content does not matter.
            "upload-test" => Ok(format!("{}", request.duration).into_bytes()),
            _ => api::run(action, &content),
        };
        let (code, status, mut content) = match result {
            Ok(content) => (200, "200 OK", content),
            Err(error) => (409, "409 Conflict", error.into_bytes()),
        };
        apply_mask(&encryption_key, 1, count, &mut content);
        let title = format!("answer\n{code}\n{count}\n");
        let signature = crypto::hmac_sha256(&signing_key, &[title.as_bytes(), &content]);
        let status = format!("{status}\r\nX-Signature: {}", to_hex(&signature));
        Reply::new(&status, "application/octet-stream", content)
    }
}

/// Encrypts something or, the second time, leaves it as it was. The mask is never the same, as
/// neither `count` is, in the same session and in the same `direction`.
fn apply_mask(key: &[u8; 32], direction: u8, count: u64, content: &mut [u8]) {
    for (index, block) in (0u32..).zip(content.chunks_mut(32)) {
        let parts: [&[u8]; 4] = [
            key,
            &[direction],
            &count.to_le_bytes(),
            &index.to_le_bytes(),
        ];
        let mask = crypto::sha256(&parts);
        for (byte, mask) in block.iter_mut().zip(mask) {
            *byte ^= mask;
        }
    }
}
