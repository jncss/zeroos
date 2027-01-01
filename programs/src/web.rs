//! Web server (HTTP), for programs with a page. It is not encrypted, and anyone on the network
//! can use it.

use crate::{
    Error,
    net::{Connection, Ipv4Addr, Listener, Watch, wait_any},
    uptime_ms,
};
use alloc::{collections::VecDeque, format, string::String, vec::Vec};

/// Visitors attended to at the same time, so that a slow one does not hold up the others.
const MAX_VISITORS: usize = 8;
const MAX_VISIT_MS: u64 = 10_000;
const MAX_REQUEST: usize = 4 << 10;

pub struct Server {
    listener: Listener,
    visitors: Vec<Visitor>,
}

/// What a visitor asks for. Its content, if there is any, is not read.
pub struct Request<'a> {
    /// `GET` to see something, `POST` to do something.
    pub method: &'a str,
    pub path: &'a str,
    pub visitor: Ipv4Addr,
}

pub struct Answer {
    /// Status code and, if needed, more headers.
    status: String,
    kind: &'static str,
    content: String,
}

struct Visitor {
    connection: Connection,
    address: Ipv4Addr,
    request: Vec<u8>,
    /// What is left of it to be sent, once there is one.
    answer: Option<VecDeque<u8>>,
    since: u64,
}

impl Server {
    /// The one in `admin.port`, which is normally 88, is that of the kernel.
    pub fn open(port: u16) -> Result<Self, Error> {
        Ok(Self {
            listener: Listener::open(port)?,
            visitors: Vec::new(),
        })
    }

    /// Waits for something from the visitors, for `wait_ms` at most, and attends to it. It must be
    /// called over and over. `answer` is called with each request.
    pub fn attend(
        &mut self,
        wait_ms: u32,
        mut answer: impl FnMut(&Request) -> Answer,
    ) -> Result<(), Error> {
        let mut watches: Vec<_> = self.visitors.iter().map(Visitor::watch).collect();
        if self.visitors.len() < MAX_VISITORS {
            watches.push(Watch::accept(&self.listener));
        }
        // The first one that has to go, if it does not do anything.
        let first = self.visitors.iter().map(|visitor| visitor.since).min();
        let wait_ms = first.map_or(wait_ms, |since| {
            let left = (since + MAX_VISIT_MS).saturating_sub(uptime_ms());
            wait_ms.min(left as u32)
        });
        let ready = wait_any(&watches, wait_ms)?;
        let mut all = ready.iter();
        self.visitors.retain_mut(|visitor| {
            let is_ready = all.next().is_some_and(|ready| ready.receive || ready.send);
            match is_ready {
                true => visitor.attend(&mut answer),
                false => uptime_ms() - visitor.since < MAX_VISIT_MS,
            }
        });
        if all.next().is_some_and(|ready| ready.receive)
            && let Some(connection) = self.listener.accept_within(0)?
        {
            self.visitors.extend(Visitor::new(connection));
        }
        Ok(())
    }
}

impl Visitor {
    /// `None` if it has already gone.
    fn new(mut connection: Connection) -> Option<Self> {
        connection.timeout_ms = 0;
        let (address, _) = connection.remote().ok()?;
        Some(Self {
            connection,
            address,
            request: Vec::new(),
            answer: None,
            since: uptime_ms(),
        })
    }

    fn watch(&self) -> Watch {
        match self.answer {
            Some(_) => Watch::send(&self.connection),
            None => Watch::receive(&self.connection),
        }
    }

    /// Returns `false` if the visit is over.
    fn attend(&mut self, answer: &mut impl FnMut(&Request) -> Answer) -> bool {
        if self.answer.is_some() {
            return self.send();
        }
        let mut buffer = [0; 1024];
        match self.connection.receive(&mut buffer) {
            Ok(count) if count > 0 => self.request.extend(&buffer[..count]),
            Err(Error::Timeout) => return true,
            _ => return false,
        }
        if !self.request.windows(4).any(|end| end == b"\r\n\r\n") {
            return self.request.len() < MAX_REQUEST;
        }
        let answer = match self.parse() {
            Some(request) => answer(&request),
            None => Answer::text("400 Bad Request", "bad request\n"),
        };
        self.answer = Some(answer.build().into_bytes().into());
        // A large one does not have to be sent as quickly as it was asked for.
        self.since = uptime_ms();
        self.send()
    }

    /// Sends a part of the answer, without waiting for the visitor to take it.
    fn send(&mut self) -> bool {
        let Some(answer) = &mut self.answer else {
            return true;
        };
        match self.connection.send_some(answer.as_slices().0) {
            Ok(0) => {}
            Ok(count) => {
                answer.drain(..count);
                self.since = uptime_ms();
            }
            // If the connection is lost, so be it.
            Err(_) => return false,
        }
        !answer.is_empty()
    }

    fn parse(&self) -> Option<Request<'_>> {
        let line = self.request.split(|&byte| byte == b'\r').next()?;
        let mut words = str::from_utf8(line).ok()?.split(' ');
        let (method, path, version) = (words.next()?, words.next()?, words.next()?);
        let is_valid = version.starts_with("HTTP/1.") && words.next().is_none();
        is_valid.then_some(Request {
            method,
            path,
            visitor: self.address,
        })
    }
}

impl Answer {
    /// HTML page.
    pub fn page(content: String) -> Self {
        Self {
            status: "200 OK".into(),
            kind: "html",
            content,
        }
    }

    pub fn text(status: &str, content: &str) -> Self {
        Self {
            status: status.into(),
            kind: "plain",
            content: content.into(),
        }
    }

    pub fn not_found() -> Self {
        Self::text("404 Not Found", "not found\n")
    }

    /// Sends the visitor to another path, after a `POST`.
    pub fn see(path: &str) -> Self {
        Self::text(&format!("303 See Other\r\nLocation: {path}"), "")
    }

    fn build(&self) -> String {
        let Self {
            status,
            kind,
            content,
        } = self;
        let size = content.len();
        format!(
            "HTTP/1.1 {status}\r\n\
             Content-Type: text/{kind}; charset=utf-8\r\n\
             Content-Length: {size}\r\n\
             Cache-Control: no-store\r\n\
             Connection: close\r\n\
             \r\n\
             {content}"
        )
    }
}
