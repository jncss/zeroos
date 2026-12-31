//! Web server (HTTP/1.1, RFC 9112): a page with the state of the board, the updates, the
//! programs, what they have saved, the messages and the log.

use crate::{
    tcp::Connection,
    update::{self, Action, Guard, Signature},
};
use alloc::{format, string::String, vec::Vec};
use core::{net::Ipv4Addr, str::FromStr};

pub const PORT: u16 = 80;

/// How long a visit can take, from the moment it connects. Browsers sometimes connect in
/// advance and do not ask for anything.
const MAX_VISIT_MS: u64 = 30_000;
/// The same, if it sends a file.
const MAX_UPLOAD_MS: u64 = 120_000;
/// Largest request, without its content.
const MAX_HEAD: usize = 8 << 10;

/// What the server shows and does.
pub trait Site {
    fn page(&self) -> String;
    /// Lines that tell how the update is going.
    fn update_status(&self) -> String;
    /// Starts installing a kernel. Returns `false` if it is already the usual one.
    fn install(&mut self, kernel: Vec<u8>) -> Result<bool, String>;
    /// Makes the kernel on trial the usual one.
    fn confirm(&mut self) -> Result<(), String>;
    /// Writes a program. Returns `false` if it was already there.
    fn write_program(&mut self, name: &str, content: &[u8]) -> Result<bool, String>;
    /// The same, with the examples.
    fn write_example(&mut self, name: &str, content: &[u8]) -> Result<bool, String>;
    /// Restarts the board to try out other settings. Returns which ones change, or `None` if
    /// they are the same.
    fn try_settings(&mut self, file: &[u8]) -> Result<Option<String>, String>;
    /// Restarts the board, after some time to send the answer.
    fn restart(&mut self) -> Result<(), String>;
    /// Lines that tell how the programs are.
    fn programs(&self) -> Result<String, String>;
    fn start_program(&mut self, name: &str) -> Result<(), String>;
    /// Asks a program to stop, without waiting for it.
    fn stop_program(&mut self, name: &str) -> Result<(), String>;
    /// Removes a program. Returns whether the settings still start it with the board.
    fn remove_program(&mut self, name: &str) -> Result<bool, String>;
    /// Lines with the files that the programs have saved.
    fn files(&self) -> Result<String, String>;
    /// Reads a piece of one of them, from a position on.
    fn read_file(&self, program: &str, name: &str, position: usize) -> Result<Vec<u8>, String>;
    fn write_file(&mut self, program: &str, name: &str, content: &[u8]) -> Result<(), String>;
    fn remove_file(&mut self, program: &str, name: &str) -> Result<(), String>;
    /// Messages of the screen, from a position on.
    fn messages(&self, position: usize) -> Vec<u8>;
    /// Number and size of each file of the log, from oldest to newest.
    fn logs(&self) -> Result<Vec<(u32, usize)>, String>;
    /// Content of a file of the log, if it still exists.
    fn log(&self, number: u32) -> Result<Option<String>, String>;
}

pub struct Server {
    /// Without it, the board cannot be updated, nor its log read.
    guard: Option<Guard>,
    uploads: Vec<Upload>,
}

/// File that is arriving through a connection.
struct Upload {
    remote: (Ipv4Addr, u16),
    kind: Kind,
    signature: Signature,
    size: usize,
    content: Vec<u8>,
}

enum Kind {
    Kernel,
    /// With its name.
    Program(String),
    Example(String),
    Settings,
    /// Of a program, with its path: `program/name`.
    File(String),
}

impl Server {
    pub fn new(guard: Option<Guard>) -> Self {
        Self {
            guard,
            uploads: Vec::new(),
        }
    }

    /// Answers the requests that have arrived. Returns who has been given the page, if
    /// anybody has.
    pub fn serve(
        &mut self,
        connections: &mut [Connection],
        now: u64,
        site: &mut impl Site,
    ) -> Option<Ipv4Addr> {
        let mut visitor = None;
        self.uploads.retain(|upload| {
            let mut active = connections.iter().filter(|connection| connection.is_open());
            active.any(|connection| connection.remote() == upload.remote)
        });
        for connection in connections {
            if connection.is_over() {
                continue;
            }
            if now >= self.end(connection) {
                connection.abort();
            } else if connection.is_open() {
                if let Some(answer) = self.answer(connection, site) {
                    let is_head = connection.received().starts_with(b"HEAD ");
                    connection.write(&answer.build(is_head));
                    connection.close();
                    if answer.kind == "html" {
                        visitor = Some(connection.remote().0);
                    }
                } else if connection.is_finished() {
                    connection.close();
                }
            }
        }
        visitor
    }

    /// When `serve` must be called again, even if nothing arrives.
    pub fn deadline(&self, connections: &[Connection]) -> u64 {
        let active = connections
            .iter()
            .filter(|connection| !connection.is_over());
        let ends = active.map(|connection| self.end(connection));
        ends.min().unwrap_or(u64::MAX)
    }

    fn end(&self, connection: &Connection) -> u64 {
        let mut uploads = self.uploads.iter();
        let is_upload = uploads.any(|upload| upload.remote == connection.remote());
        let limit = if is_upload {
            MAX_UPLOAD_MS
        } else {
            MAX_VISIT_MS
        };
        connection.opened_at() + limit
    }

    /// Returns `None` if the request is not complete yet.
    fn answer(&mut self, connection: &mut Connection, site: &mut impl Site) -> Option<Answer> {
        let remote = connection.remote();
        let mut uploads = self.uploads.iter();
        let index = match uploads.position(|upload| upload.remote == remote) {
            Some(index) => index,
            None => {
                let request = connection.received();
                let end = request.windows(4).position(|end| end == b"\r\n\r\n");
                let Some(end) = end else {
                    return (request.len() >= MAX_HEAD).then(Answer::too_large);
                };
                let upload = match self.check(&request[..end], remote, site) {
                    Ok(upload) => upload,
                    Err(answer) => return Some(answer),
                };
                connection.read(end + 4);
                self.uploads.push(upload);
                self.uploads.len() - 1
            }
        };

        let upload = &mut self.uploads[index];
        let missing = upload.size - upload.content.len();
        let content = connection.read(missing.min(connection.received().len()));
        upload.content.extend(content);
        if upload.content.len() < upload.size {
            return None;
        }
        let Upload {
            kind,
            signature,
            content,
            ..
        } = self.uploads.swap_remove(index);
        let action = match &kind {
            Kind::Kernel => Action::Install,
            Kind::Program(name) => Action::Program(name),
            Kind::Example(name) => Action::Example(name),
            Kind::Settings => Action::Settings,
            Kind::File(path) => Action::WriteFile(path),
        };
        let guard = self.guard.as_mut()?;
        if !guard.check(action, &content, &signature) {
            return Some(Answer::forbidden());
        }
        let (result, done) = match kind {
            Kind::Kernel => (site.install(content), ("202 Accepted", "installing\n")),
            Kind::Program(name) => (
                site.write_program(&name, &content),
                ("201 Created", "written\n"),
            ),
            Kind::Example(name) => (
                site.write_example(&name, &content),
                ("201 Created", "written\n"),
            ),
            Kind::File(path) => {
                let (program, name) = path.split_once('/')?;
                let result = site.write_file(program, name, &content);
                return Some(Answer::result(
                    result.map(|()| ("201 Created", "written\n")),
                ));
            }
            Kind::Settings => {
                return Some(match site.try_settings(&guard.decrypt(&content)) {
                    Ok(Some(changes)) => Answer::text("202 Accepted", &changes),
                    Ok(None) => Answer::text("200 OK", ""),
                    Err(error) => Answer::conflict(error),
                });
            }
        };
        let unchanged = ("200 OK", "unchanged\n");
        let result = result.map(|is_new| if is_new { done } else { unchanged });
        Some(Answer::result(result))
    }

    /// Checks a request without its content. Returns the answer or, if a file comes next,
    /// what is needed to receive it.
    fn check(
        &mut self,
        request: &[u8],
        remote: (Ipv4Addr, u16),
        site: &mut impl Site,
    ) -> Result<Upload, Answer> {
        let bad_request = || Answer::text("400 Bad Request", "bad request\n");
        let line = request.split(|&byte| byte == b'\r').next();
        let mut words = line.unwrap_or_default().split(|&byte| byte == b' ');
        let (method, target, version) = (words.next(), words.next(), words.next());
        let is_valid = version.is_some_and(|version| version.starts_with(b"HTTP/1."));
        let (Some(method), Some(target), true, None) = (method, target, is_valid, words.next())
        else {
            return Err(bad_request());
        };
        let path = target.split(|&byte| byte == b'?').next();
        let path = path.unwrap_or_default();
        let signature = header(request, "X-Signature").and_then(update::from_hex);

        Err(match (method, path, &self.guard) {
            (b"GET" | b"HEAD", b"/", _) => Answer::new("200 OK", "html", site.page()),
            (_, b"/", _) => Answer::bad_method("GET, HEAD"),
            (b"GET" | b"HEAD", b"/update", Some(guard)) => {
                let status = guard.status() + &site.update_status();
                Answer::new("200 OK", "plain", status)
            }
            (b"PUT", _, Some(_)) => {
                let kind = match path.strip_prefix(b"/update/programs/") {
                    _ if path.starts_with(b"/files/") => {
                        let path = file_path(path).ok_or_else(bad_request)?;
                        Kind::File(path.into())
                    }
                    Some(name) => match str::from_utf8(name) {
                        Ok(name) if update::is_program(name) => Kind::Program(name.into()),
                        _ => return Err(bad_request()),
                    },
                    None if path.starts_with(b"/update/examples/") => {
                        let name = str::from_utf8(&path[b"/update/examples/".len()..]);
                        let name = name.ok().filter(|name| update::is_program(name));
                        Kind::Example(name.ok_or_else(bad_request)?.into())
                    }
                    None if path == b"/update" => Kind::Kernel,
                    None if path == b"/update/settings" => Kind::Settings,
                    None => return Err(Answer::not_found()),
                };
                let size = header(request, "Content-Length")
                    .and_then(|size| str::from_utf8(size).ok()?.parse().ok())
                    .ok_or_else(bad_request)?;
                let min_size = usize::from(!matches!(kind, Kind::File(_)));
                if !(min_size..=update::MAX_SIZE).contains(&size) {
                    return Err(Answer::text("413 Content Too Large", "wrong size\n"));
                }
                let signature = signature.ok_or_else(Answer::forbidden)?;
                let mut content = Vec::new();
                content
                    .try_reserve_exact(size)
                    .map_err(|_| Answer::text("503 Service Unavailable", "not enough memory\n"))?;
                return Ok(Upload {
                    remote,
                    kind,
                    signature,
                    size,
                    content,
                });
            }
            (_, b"/update", Some(_)) => Answer::bad_method("GET, HEAD, PUT"),
            (b"POST", b"/update/confirm" | b"/update/restart", Some(_)) => {
                let is_restart = path.ends_with(b"restart");
                let action = match is_restart {
                    true => Action::Restart,
                    false => Action::Confirm,
                };
                self.check_signature(action, signature)?;
                let result = match is_restart {
                    true => site.restart().map(|()| ("202 Accepted", "restarting\n")),
                    false => site.confirm().map(|()| ("200 OK", "confirmed\n")),
                };
                Answer::result(result)
            }
            (_, b"/update/confirm" | b"/update/restart", Some(_)) => Answer::bad_method("POST"),
            (b"GET", b"/programs", Some(_)) => {
                self.check_signature(Action::Programs, signature)?;
                match site.programs() {
                    Ok(lines) => Answer::new("200 OK", "plain", lines),
                    Err(error) => Answer::conflict(error),
                }
            }
            (b"POST", _, Some(_)) if path.starts_with(b"/programs/") => {
                let path = str::from_utf8(&path[b"/programs/".len()..]).unwrap_or_default();
                let (name, order) = path.split_once('/').ok_or_else(Answer::not_found)?;
                if !update::is_program_name(name) {
                    return Err(bad_request());
                }
                Answer::result(match order {
                    "start" => {
                        self.check_signature(Action::Start(name), signature)?;
                        site.start_program(name).map(|()| ("200 OK", "started\n"))
                    }
                    "stop" => {
                        self.check_signature(Action::Stop(name), signature)?;
                        site.stop_program(name)
                            .map(|()| ("202 Accepted", "stopping\n"))
                    }
                    _ => return Err(Answer::not_found()),
                })
            }
            (b"DELETE", _, Some(_)) if path.starts_with(b"/programs/") => {
                let name = str::from_utf8(&path[b"/programs/".len()..]).unwrap_or_default();
                if !update::is_program_name(name) {
                    return Err(bad_request());
                }
                self.check_signature(Action::RemoveProgram(name), signature)?;
                Answer::result(
                    site.remove_program(name)
                        .map(|is_startup| match is_startup {
                            true => ("200 OK", "removed, but it is still in programs.startup\n"),
                            false => ("200 OK", "removed\n"),
                        }),
                )
            }
            (b"GET", b"/files", Some(_)) => {
                self.check_signature(Action::Files, signature)?;
                match site.files() {
                    Ok(lines) => Answer::new("200 OK", "plain", lines),
                    Err(error) => Answer::conflict(error),
                }
            }
            (b"GET", _, Some(_)) if path.starts_with(b"/files/") => {
                let end = path.iter().rposition(|&byte| byte == b'/').unwrap_or(0);
                let position = number(&path[end + 1..]).ok_or_else(Answer::not_found)?;
                let path = file_path(&path[..end]).ok_or_else(bad_request)?;
                self.check_signature(Action::ReadFile(path, position), signature)?;
                let (program, name) = path.split_once('/').ok_or_else(bad_request)?;
                match site.read_file(program, name, position) {
                    Ok(content) => Answer::new("200 OK", "plain", content),
                    Err(error) => Answer::conflict(error),
                }
            }
            (b"DELETE", _, Some(_)) if path.starts_with(b"/files/") => {
                let path = file_path(path).ok_or_else(bad_request)?;
                self.check_signature(Action::RemoveFile(path), signature)?;
                let (program, name) = path.split_once('/').ok_or_else(bad_request)?;
                let result = site.remove_file(program, name);
                Answer::result(result.map(|()| ("200 OK", "removed\n")))
            }
            (b"GET", _, Some(_)) if path.starts_with(b"/messages/") => {
                let position = number(&path[b"/messages/".len()..]);
                let position = position.ok_or_else(Answer::not_found)?;
                self.check_signature(Action::Messages(position), signature)?;
                Answer::new("200 OK", "plain", site.messages(position))
            }
            (b"GET", b"/logs", Some(_)) => {
                self.check_signature(Action::Logs, signature)?;
                match site.logs() {
                    Ok(files) => {
                        let lines = files
                            .iter()
                            .map(|(number, size)| format!("{number} {size}\n"));
                        Answer::new("200 OK", "plain", lines.collect::<String>())
                    }
                    Err(error) => Answer::conflict(error),
                }
            }
            (b"GET", _, Some(_)) if path.starts_with(b"/logs/") => {
                let number = number(&path[b"/logs/".len()..]).ok_or_else(Answer::not_found)?;
                self.check_signature(Action::Log(number), signature)?;
                match site.log(number) {
                    Ok(Some(content)) => Answer::new("200 OK", "plain", content),
                    Ok(None) => Answer::not_found(),
                    Err(error) => Answer::conflict(error),
                }
            }
            _ => Answer::not_found(),
        })
    }

    /// Checks a request without content.
    fn check_signature(
        &mut self,
        action: Action,
        signature: Option<Signature>,
    ) -> Result<(), Answer> {
        let guard = self.guard.as_mut().zip(signature);
        let is_signed =
            guard.is_some_and(|(guard, signature)| guard.check(action, &[], &signature));
        is_signed.then_some(()).ok_or_else(Answer::forbidden)
    }
}

fn number<T: FromStr>(text: &[u8]) -> Option<T> {
    str::from_utf8(text).ok()?.parse().ok()
}

/// The program and the name in a path such as `/files/hello/state.txt`.
fn file_path(path: &[u8]) -> Option<&str> {
    let path = str::from_utf8(path.strip_prefix(b"/files/")?).ok()?;
    let (program, name) = path.split_once('/')?;
    let is_valid = update::is_program_name(program) && !name.is_empty() && !name.contains('/');
    is_valid.then_some(path)
}

/// Value of a header, whose name is not case-sensitive.
fn header<'a>(request: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut lines = request.split(|&byte| byte == b'\n').skip(1);
    lines.find_map(|line| {
        let colon = line.iter().position(|&byte| byte == b':')?;
        let is_same = line[..colon].eq_ignore_ascii_case(name.as_bytes());
        is_same.then(|| line[colon + 1..].trim_ascii())
    })
}

struct Answer {
    /// Status code and, if needed, more headers.
    status: String,
    kind: &'static str,
    content: Vec<u8>,
}

impl Answer {
    fn new(status: &str, kind: &'static str, content: impl Into<Vec<u8>>) -> Self {
        Self {
            status: status.into(),
            kind,
            content: content.into(),
        }
    }

    fn text(status: &str, content: &str) -> Self {
        Self::new(status, "plain", content)
    }

    fn bad_method(allowed: &str) -> Self {
        let status = format!("405 Method Not Allowed\r\nAllow: {allowed}");
        Self::text(&status, "method not allowed\n")
    }

    fn forbidden() -> Self {
        Self::text("403 Forbidden", "wrong signature\n")
    }

    fn not_found() -> Self {
        Self::text("404 Not Found", "not found\n")
    }

    /// Status and content or, if it could not be done, the reason.
    fn result(result: Result<(&str, &str), String>) -> Self {
        match result {
            Ok((status, content)) => Self::text(status, content),
            Err(error) => Self::conflict(error),
        }
    }

    fn conflict(error: String) -> Self {
        Self::text("409 Conflict", &(error + "\n"))
    }

    fn too_large() -> Self {
        Self::text("431 Request Header Fields Too Large", "request too large\n")
    }

    fn build(&self, is_head: bool) -> Vec<u8> {
        let Self {
            status,
            kind,
            content,
        } = self;
        let size = content.len();
        let mut answer = format!(
            "HTTP/1.1 {status}\r\n\
             Content-Type: text/{kind}; charset=utf-8\r\n\
             Content-Length: {size}\r\n\
             Cache-Control: no-store\r\n\
             Connection: close\r\n\
             \r\n"
        )
        .into_bytes();
        if !is_head {
            answer.extend_from_slice(content);
        }
        answer
    }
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
         <title>ZeroOS</title>\n\
         <style>\n\
         body {{ font-family: sans-serif; margin: 2em; }}\n\
         th {{ text-align: left; padding-right: 2em; }}\n\
         </style>\n\
         <h1>ZeroOS</h1>\n\
         <table>\n\
         {table}\
         </table>\n\
         </html>\n"
    )
}
