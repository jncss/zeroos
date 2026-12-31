//! Web server (HTTP), for programs with a page. It is not encrypted, and anyone on the network
//! can use it.

use crate::{
    Error,
    net::{Connection, Ipv4Addr, Listener},
    sleep_ms, uptime_ms,
};
use alloc::{format, string::String, vec::Vec};

/// Visitors attended to at the same time, so that a slow one does not hold up the others.
const MAX_VISITORS: usize = 8;
const MAX_VISIT_MS: u64 = 10_000;
const MAX_REQUEST: usize = 4 << 10;
/// With visitors, how long it waits for something to happen.
const PAUSE_MS: u32 = 10;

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

    /// Attends to the visitors, for about `wait_ms` at most if there is none. It must be called
    /// over and over. `answer` is called with each request.
    pub fn attend(
        &mut self,
        wait_ms: u32,
        mut answer: impl FnMut(&Request) -> Answer,
    ) -> Result<(), Error> {
        let wait_ms = match self.visitors.len() {
            0 => wait_ms,
            _ => wait_ms.min(PAUSE_MS),
        };
        if self.visitors.len() == MAX_VISITORS {
            sleep_ms(wait_ms);
        } else if let Some(connection) = self.listener.accept_within(wait_ms)? {
            self.visitors.extend(Visitor::new(connection));
        }
        self.visitors
            .retain_mut(|visitor| visitor.attend(&mut answer));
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
            since: uptime_ms(),
        })
    }

    /// Returns `false` if the visit is over.
    fn attend(&mut self, answer: &mut impl FnMut(&Request) -> Answer) -> bool {
        let mut buffer = [0; 1024];
        match self.connection.receive(&mut buffer) {
            Ok(count) if count > 0 => self.request.extend(&buffer[..count]),
            Err(Error::Timeout) => return uptime_ms() - self.since < MAX_VISIT_MS,
            _ => return false,
        }
        if !self.request.windows(4).any(|end| end == b"\r\n\r\n") {
            return self.request.len() < MAX_REQUEST;
        }
        let answer = match self.parse() {
            Some(request) => answer(&request),
            None => Answer::text("400 Bad Request", "bad request\n"),
        };
        // If the connection is lost, so be it.
        let _ = self.connection.send(answer.build().as_bytes());
        false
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
