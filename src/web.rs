//! Web server with a single page (HTTP/1.1, RFC 9112).

use crate::tcp::{self, Connection};
use alloc::{format, string::String};
use core::net::Ipv4Addr;

pub const PORT: u16 = 80;

/// How long a visit can take, from the moment it connects. Browsers sometimes connect in
/// advance and do not ask for anything.
const MAX_VISIT_MS: u64 = 30_000;

/// Answers the requests that have arrived. Returns who has been given the page, if
/// anybody has.
pub fn serve(
    connections: &mut [Connection],
    now: u64,
    page: impl Fn() -> String,
) -> Option<Ipv4Addr> {
    let mut visitor = None;
    for connection in connections {
        if connection.is_over() {
            continue;
        }
        if now >= end(connection) {
            connection.abort();
        } else if connection.is_open() {
            if let Some(status) = check(connection.received()) {
                let is_head = connection.received().starts_with(b"HEAD ");
                connection.write(answer(status, is_head, &page).as_bytes());
                connection.close();
                if status == Status::Found {
                    visitor = Some(connection.remote());
                }
            } else if connection.is_finished() {
                connection.close();
            }
        }
    }
    visitor
}

/// When `serve` must be called again, even if nothing arrives.
pub fn deadline(connections: &[Connection]) -> u64 {
    let active = connections
        .iter()
        .filter(|connection| !connection.is_over());
    active.map(end).min().unwrap_or(u64::MAX)
}

fn end(connection: &Connection) -> u64 {
    connection.opened_at() + MAX_VISIT_MS
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Found,
    BadRequest,
    NotFound,
    BadMethod,
    TooLarge,
}

/// Checks a request. Returns `None` if it is not complete yet.
fn check(request: &[u8]) -> Option<Status> {
    let is_complete = request.windows(4).any(|end| end == b"\r\n\r\n");
    if !is_complete {
        return (request.len() >= tcp::WINDOW).then_some(Status::TooLarge);
    }
    let line = request.split(|&byte| byte == b'\r').next()?;
    let mut words = line.split(|&byte| byte == b' ');
    let (method, target, version) = (words.next()?, words.next(), words.next());
    let is_valid = version.is_some_and(|version| version.starts_with(b"HTTP/1."));
    let Some(target) = target.filter(|_| is_valid && words.next().is_none()) else {
        return Some(Status::BadRequest);
    };
    let path = target.split(|&byte| byte == b'?').next()?;
    Some(match (method, path) {
        (b"GET" | b"HEAD", b"/") => Status::Found,
        (b"GET" | b"HEAD", _) => Status::NotFound,
        _ => Status::BadMethod,
    })
}

fn answer(status: Status, is_head: bool, page: impl Fn() -> String) -> String {
    let (line, kind, content) = match status {
        Status::Found => ("200 OK", "html", page()),
        Status::BadRequest => ("400 Bad Request", "plain", "bad request\n".into()),
        Status::NotFound => ("404 Not Found", "plain", "not found\n".into()),
        Status::BadMethod => (
            "405 Method Not Allowed\r\nAllow: GET, HEAD",
            "plain",
            "method not allowed\n".into(),
        ),
        Status::TooLarge => (
            "431 Request Header Fields Too Large",
            "plain",
            "request too large\n".into(),
        ),
    };
    let size = content.len();
    let content = if is_head { "" } else { &content };
    format!(
        "HTTP/1.1 {line}\r\n\
         Content-Type: text/{kind}; charset=utf-8\r\n\
         Content-Length: {size}\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\
         \r\n\
         {content}"
    )
}

/// Page with a table. The text is not escaped: it cannot have anything from outside.
pub fn page(rows: &[(&str, String)]) -> String {
    let mut table = String::new();
    for (name, value) in rows {
        table += &format!("<tr><th>{name}</th><td>{value}</td></tr>\n");
    }
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>zeroos</title>\n\
         <style>\n\
         body {{ font-family: sans-serif; margin: 2em; }}\n\
         th {{ text-align: left; padding-right: 2em; }}\n\
         </style>\n\
         <h1>zeroos</h1>\n\
         <table>\n\
         {table}\
         </table>\n\
         </html>\n"
    )
}
