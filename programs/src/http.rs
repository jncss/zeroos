//! Asks web servers for pages and data, and sends them some: `http` and `https` addresses.

use crate::{Error, net, tls};
use alloc::{
    borrow::{Cow, ToOwned},
    format,
    string::String,
    vec,
    vec::Vec,
};

/// How long to wait for each part of the answer, unless something else is chosen.
const DEFAULT_TIMEOUT_MS: u32 = 30_000;
const MAX_LINE: usize = 16 << 10;
const MAX_HEADERS: usize = 200;

/// What a server is asked for.
pub struct Request<'a> {
    method: &'a str,
    address: &'a str,
    /// Lines, each one with its end.
    headers: String,
    content: &'a [u8],
    is_right: bool,
    /// How long each part of the answer can take. The error is `Error::Timeout`.
    pub timeout_ms: u32,
    /// For a server that only has the previous version of the encryption, TLS 1.2: it is used instead of the
    /// one of now. Try without it first.
    pub is_older: bool,
}

/// What a server answers.
#[derive(Debug)]
pub struct Answer {
    /// 200 if everything went well. Redirections, such as 301, are not followed: the new address is in
    /// the header `Location`.
    pub status: u16,
    headers: Vec<(String, String)>,
    pub content: Vec<u8>,
}

impl<'a> Request<'a> {
    /// Asks for what there is at an address, such as `https://example.com/page?day=1`.
    pub fn get(address: &'a str) -> Self {
        Self::new("GET", address, &[])
    }

    /// Sends something to an address. Most servers want to know what it is:
    /// `.header("Content-Type", "application/json")`.
    pub fn post(address: &'a str, content: &'a [u8]) -> Self {
        Self::new("POST", address, content)
    }

    /// The same with any other method, such as `PUT`.
    pub fn new(method: &'a str, address: &'a str, content: &'a [u8]) -> Self {
        Self {
            method,
            address,
            headers: String::new(),
            content,
            is_right: !method.is_empty() && method.bytes().all(|c| c.is_ascii_uppercase()),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            is_older: false,
        }
    }

    /// Adds a header. `Host`, `Connection` and `Content-Length` are already there.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        let is_name = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_';
        // With the end of a line in it, it could be taken for something else.
        self.is_right &= !name.is_empty() && name.bytes().all(is_name);
        self.is_right &= !value.contains(|c: char| c.is_control() && c != '\t');
        self.headers += &format!("{name}: {value}\r\n");
        self
    }

    /// Sends the request and waits for the whole answer. The status is not taken for an error.
    pub fn send(&self) -> Result<Answer, Error> {
        let address = Address::new(self.address).filter(|_| self.is_right);
        let Address {
            is_encrypted,
            server,
            port,
            path,
        } = address.ok_or(Error::Invalid)?;
        let mut stream = match is_encrypted {
            true if self.is_older => Stream::Older(tls::older::Connection::open(server, port)?),
            true => Stream::Encrypted(tls::Connection::open(server, port)?),
            false => Stream::Plain(net::Connection::open(server, port)?),
        };
        stream.set_timeout(self.timeout_ms);

        let is_usual = port == if is_encrypted { 443 } else { 80 };
        let host = match is_usual {
            true => server.to_owned(),
            false => format!("{server}:{port}"),
        };
        let slash = if path.starts_with('/') { "" } else { "/" };
        let mut request = format!(
            "{} {slash}{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{}",
            self.method, self.headers
        );
        if !self.content.is_empty() || self.method != "GET" {
            request += &format!("Content-Length: {}\r\n", self.content.len());
        }
        request += "\r\n";
        stream.send(request.as_bytes())?;
        stream.send(self.content)?;
        let has_content = self.method != "HEAD";
        Reader::new(stream).answer(has_content)
    }
}

impl Answer {
    /// The value of a header. Capital letters do not matter in its name.
    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }

    /// The content as text. What is not UTF-8 is replaced.
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.content)
    }
}

fn find<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let header = headers
        .iter()
        .find(|(other, _)| other.eq_ignore_ascii_case(name));
    header.map(|(_, value)| value.as_str())
}

/// The parts of an address.
struct Address<'a> {
    is_encrypted: bool,
    server: &'a str,
    port: u16,
    path: &'a str,
}

impl<'a> Address<'a> {
    fn new(text: &'a str) -> Option<Self> {
        // Spaces and the like have to be written in another way, such as %20.
        if !text.bytes().all(|c| c.is_ascii_graphic()) {
            return None;
        }
        let (is_encrypted, rest) = match text.strip_prefix("https://") {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix("http://")?),
        };
        // What is after # is only for browsers.
        let rest = rest.split('#').next()?;
        let (host, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let (server, port) = match host.split_once(':') {
            Some((server, port)) => (server, port.parse().ok()?),
            None => (host, if is_encrypted { 443 } else { 80 }),
        };
        // User and password: they go in a header.
        let is_right = !server.is_empty() && !host.contains('@');
        is_right.then_some(Self {
            is_encrypted,
            server,
            port,
            path,
        })
    }
}

enum Stream {
    Plain(net::Connection),
    Encrypted(tls::Connection),
    Older(tls::older::Connection),
}

impl Stream {
    fn set_timeout(&mut self, timeout_ms: u32) {
        match self {
            Self::Plain(connection) => connection.timeout_ms = timeout_ms,
            Self::Encrypted(connection) => connection.timeout_ms = timeout_ms,
            Self::Older(connection) => connection.timeout_ms = timeout_ms,
        }
    }

    fn send(&mut self, data: &[u8]) -> Result<(), Error> {
        match self {
            Self::Plain(connection) => connection.send(data),
            Self::Encrypted(connection) => connection.send(data),
            Self::Older(connection) => connection.send(data),
        }
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        match self {
            Self::Plain(connection) => connection.receive(buffer),
            Self::Encrypted(connection) => connection.receive(buffer),
            Self::Older(connection) => connection.receive(buffer),
        }
    }
}

struct Reader {
    stream: Stream,
    buffer: Vec<u8>,
    /// What has arrived and has not been read yet.
    start: usize,
    end: usize,
}

impl Reader {
    fn new(stream: Stream) -> Self {
        Self {
            stream,
            buffer: vec![0; 16 << 10],
            start: 0,
            end: 0,
        }
    }

    /// What there is now: if nothing, waits for more. Empty at the end.
    fn more(&mut self) -> Result<&[u8], Error> {
        if self.start == self.end {
            self.start = 0;
            self.end = self.stream.receive(&mut self.buffer)?;
        }
        Ok(&self.buffer[self.start..self.end])
    }

    /// The next line, without its end.
    fn line(&mut self) -> Result<String, Error> {
        let mut line = Vec::new();
        loop {
            let &byte = self.more()?.first().ok_or(Error::Lost)?;
            self.start += 1;
            if byte == b'\n' {
                break;
            }
            if line.len() == MAX_LINE {
                return Err(Error::Lost);
            }
            line.push(byte);
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }

    /// Adds `size` bytes to `content`, or all those that are left.
    fn read(&mut self, size: Option<usize>, content: &mut Vec<u8>) -> Result<(), Error> {
        let mut left = size.unwrap_or(usize::MAX);
        while left > 0 {
            let part = self.more()?;
            let part = &part[..part.len().min(left)];
            if part.is_empty() {
                // It is only right if nobody had said how much there was.
                return size.map_or(Ok(()), |_| Err(Error::Lost));
            }
            content
                .try_reserve(part.len())
                .map_err(|_| Error::NoMemory)?;
            content.extend(part);
            let count = part.len();
            self.start += count;
            left -= count;
        }
        Ok(())
    }

    fn headers(&mut self) -> Result<Vec<(String, String)>, Error> {
        let mut headers = Vec::new();
        loop {
            let line = self.line()?;
            if line.is_empty() {
                return Ok(headers);
            }
            let (name, value) = line.split_once(':').ok_or(Error::Lost)?;
            if headers.len() == MAX_HEADERS {
                return Err(Error::Lost);
            }
            headers.push((name.to_owned(), value.trim().to_owned()));
        }
    }

    fn answer(mut self, has_content: bool) -> Result<Answer, Error> {
        let (status, headers) = loop {
            let line = self.line()?;
            let (version, rest) = line.split_once(' ').ok_or(Error::Lost)?;
            let status = rest.split(' ').next().unwrap_or_default();
            let status = status.parse().map_err(|_| Error::Lost)?;
            if !version.starts_with("HTTP/1.") {
                return Err(Error::Lost);
            }
            let headers = self.headers()?;
            // Those below 200 come before the real answer.
            if status >= 200 {
                break (status, headers);
            }
        };
        let mut content = Vec::new();
        let coding = find(&headers, "Transfer-Encoding");
        if !has_content || [204, 304].contains(&status) {
        } else if coding.is_some_and(|coding| coding.eq_ignore_ascii_case("chunked")) {
            loop {
                let line = self.line()?;
                let size = line.split(';').next().unwrap_or_default().trim();
                let size = usize::from_str_radix(size, 16).map_err(|_| Error::Lost)?;
                if size == 0 {
                    break;
                }
                self.read(Some(size), &mut content)?;
                if !self.line()?.is_empty() {
                    return Err(Error::Lost);
                }
            }
        } else {
            let size = find(&headers, "Content-Length").map(str::parse).transpose();
            self.read(size.map_err(|_| Error::Lost)?, &mut content)?;
        }
        Ok(Answer {
            status,
            headers,
            content,
        })
    }
}
