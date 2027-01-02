//! What can be asked for from the computer with the key in `settings.txt`. See `update` for the
//! signatures, and `tools/zboard.rs` for the other end.

use super::{
    Reply, Request,
    api::{self, text},
};
use crate::{
    clock, console, data, fat, kibibytes,
    lock::Mutex,
    log, programs, random, settings, trial,
    update::{self, Action, Number, Signature, from_hex, to_hex},
};
use alloc::{format, string::String, vec::Vec};

pub struct Computer {
    key: String,
    /// Different each time the board starts, so that whoever is updating it can tell.
    start: Number,
    numbers: Mutex<Numbers>,
}

/// The ones that the next requests must use. Without them, no request is accepted.
struct Numbers {
    change: Option<Number>,
    read: Option<Number>,
}

impl Numbers {
    fn of(&mut self, action: Action) -> &mut Option<Number> {
        match action.is_read() {
            true => &mut self.read,
            false => &mut self.change,
        }
    }
}

impl Computer {
    /// Returns `None` if there are no random numbers: without them it would not be secure.
    pub fn new(key: String) -> Option<Self> {
        Some(Self {
            key,
            start: random::bytes()?,
            numbers: Mutex::new(Numbers {
                change: random::bytes(),
                read: random::bytes(),
            }),
        })
    }

    pub fn answer(&self, request: &Request) -> Reply {
        if (request.method(), request.path()) == ("GET", "/update") {
            return Reply::text("200 OK", &(self.numbers() + &trial::status()));
        }
        let Some(action) = parse(request.method(), request.path()) else {
            return Reply::not_found();
        };
        let signature = request.header("X-Signature");
        let signature = signature.and_then(|signature| from_hex(signature.as_bytes()));
        if !signature.is_some_and(|signature| self.check(action, &request.content, &signature)) {
            return Reply::text("403 Forbidden", "wrong signature\n");
        }
        match self.run(action, &request.content) {
            Ok(reply) => reply,
            Err(error) => Reply::text("409 Conflict", &(error + "\n")),
        }
    }

    /// Lines that tell how to make the next request.
    fn numbers(&self) -> String {
        let hex = |number: Option<Number>| number.map(|number| to_hex(&number));
        let (change, read) = self.numbers.with(|numbers| (numbers.change, numbers.read));
        format!(
            "start={}\nnumber={}\nread_number={}\n",
            to_hex(&self.start),
            hex(change).unwrap_or_default(),
            hex(read).unwrap_or_default()
        )
    }

    /// Checks a request. If it is correct, its number cannot be used again.
    fn check(&self, action: Action, content: &[u8], signature: &Signature) -> bool {
        let Some(number) = self.numbers.with(|numbers| *numbers.of(action)) else {
            return false;
        };
        // Outside the lock: with a large content it takes a moment.
        if !update::is_signed(&self.key, action, &number, content, signature) {
            return false;
        }
        self.numbers.with(|numbers| {
            let current = numbers.of(action);
            // Another request may have used it in the meantime.
            let is_unused = *current == Some(number);
            if is_unused {
                *current = random::bytes();
            }
            is_unused
        })
    }

    /// Does something whose signature is correct.
    fn run(&self, action: Action, content: &[u8]) -> Result<Reply, String> {
        let done = |text| Reply::text("200 OK", text);
        // Whether it was not there yet.
        let written = |is_new| match is_new {
            true => Reply::text("201 Created", "written\n"),
            false => done("unchanged\n"),
        };
        Ok(match action {
            Action::Install => match api::install(content)? {
                true => Reply::text("202 Accepted", "installing\n"),
                false => done("unchanged\n"),
            },
            Action::Confirm => {
                trial::confirm(clock::local_time()).map_err(text)?;
                done("confirmed\n")
            }
            Action::Restart => {
                trial::restart().map_err(text)?;
                Reply::text("202 Accepted", "restarting\n")
            }
            Action::Settings => match self.try_settings(&update::decrypt(&self.key, content))? {
                Some(changes) => Reply::text("202 Accepted", &changes),
                None => done(""),
            },
            Action::Program(name) => {
                let (name, kind) = programs::split(name).ok_or("not a program")?;
                written(programs::add(name, kind, content)?)
            }
            Action::Project(name) => written(programs::add_project(name, content)?),
            Action::Example(name) => written(write_example(name, content)?),
            Action::Programs => done(&programs::list()?),
            Action::Start(name) => {
                programs::start(name, "")?;
                done("started\n")
            }
            Action::Stop(name) => {
                programs::stop(name)?;
                Reply::text("202 Accepted", "stopping\n")
            }
            Action::RemoveProgram(name) => {
                programs::remove(name)?;
                done("removed\n")
            }
            Action::Files => done(&data::list().map_err(text)?),
            Action::ReadFile(path, position) => {
                let (program, name) = split(path)?;
                let content = data::read(program, name, position).map_err(text)?;
                Reply::new("200 OK", "text/plain", content)
            }
            Action::WriteFile(path) => {
                let (program, name) = split(path)?;
                data::write(program, name, content)?;
                written(true)
            }
            Action::RemoveFile(path) => {
                let (program, name) = split(path)?;
                data::remove(program, name).map_err(text)?;
                done("removed\n")
            }
            Action::Messages(position) => {
                Reply::new("200 OK", "text/plain", console::messages(position))
            }
            Action::Logs => {
                let files = log::save().and_then(|()| log::list()).map_err(text)?;
                let lines = files
                    .iter()
                    .map(|(number, size)| format!("{number} {size}\n"));
                done(&lines.collect::<String>())
            }
            Action::Log(number) => match log::read(number).map_err(text)? {
                Some(content) => done(&content),
                None => Reply::not_found(),
            },
        })
    }

    /// Restarts the board to try out other settings. Returns which ones change, or `None` if
    /// they are the same.
    fn try_settings(&self, file: &[u8]) -> Result<Option<String>, String> {
        let current = trial::settings().map_err(|error| format!("{}: {error}", settings::FILE))?;
        if file == current {
            return Ok(None);
        }
        settings::check(file)?;
        // Whoever sends it would not be able to confirm it, nor to update the board any more.
        let access = settings::access(file).map_err(text)?;
        if access.update_key.as_ref() != Some(&self.key) {
            return Err("\"update.key\" can only be changed on the card".into());
        }
        trial::install_settings(file).map_err(text)?;
        Ok(Some(settings::changes(&current, file)))
    }
}

/// What a request asks for, if it is something that is known.
fn parse<'a>(method: &str, path: &'a str) -> Option<Action<'a>> {
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let action = match (method, parts.as_slice()) {
        ("PUT", ["update"]) => Action::Install,
        ("POST", ["update", "confirm"]) => Action::Confirm,
        ("POST", ["update", "restart"]) => Action::Restart,
        ("PUT", ["update", "settings"]) => Action::Settings,
        ("PUT", ["update", "programs", name]) => Action::Program(name),
        ("PUT", ["update", "projects", name]) => Action::Project(name),
        ("PUT", ["update", "examples", name]) => Action::Example(name),
        ("GET", ["programs"]) => Action::Programs,
        ("POST", ["programs", name, "start"]) => Action::Start(name),
        ("POST", ["programs", name, "stop"]) => Action::Stop(name),
        ("DELETE", ["programs", name]) => Action::RemoveProgram(name),
        ("GET", ["files"]) => Action::Files,
        ("GET", ["files", _, _, position]) => {
            let path = path.strip_prefix("/files/")?.rsplit_once('/')?.0;
            Action::ReadFile(path, position.parse().ok()?)
        }
        ("PUT", ["files", _, _]) => Action::WriteFile(path.strip_prefix("/files/")?),
        ("DELETE", ["files", _, _]) => Action::RemoveFile(path.strip_prefix("/files/")?),
        ("GET", ["messages", position]) => Action::Messages(position.parse().ok()?),
        ("GET", ["logs"]) => Action::Logs,
        ("GET", ["logs", number]) => Action::Log(number.parse().ok()?),
        _ => return None,
    };
    let is_valid = match action {
        Action::Program(name) => update::is_program(name),
        Action::Example(name) => update::is_example(name),
        Action::Project(name)
        | Action::Start(name)
        | Action::Stop(name)
        | Action::RemoveProgram(name) => update::is_program_name(name),
        Action::ReadFile(path, _) | Action::WriteFile(path) | Action::RemoveFile(path) => {
            split(path).is_ok()
        }
        _ => true,
    };
    is_valid.then_some(action)
}

/// The program and the name in the path of a file that a program has saved.
fn split(path: &str) -> Result<(&str, &str), String> {
    let parts = path.split_once('/');
    parts
        .filter(|(program, name)| update::is_program_name(program) && !name.is_empty())
        .ok_or_else(|| format!("{path}: not a valid name"))
}

/// Writes an example or its source. Returns `false` if it was already there.
fn write_example(name: &str, content: &[u8]) -> Result<bool, String> {
    if !trial::is_idle() {
        return Err(text(trial::Error::Busy));
    }
    let directory = match name.ends_with(".rs") {
        true => programs::SOURCES,
        false => programs::EXAMPLES,
    };
    let path = format!("{directory}/{name}");
    let result = fat::create_directory(programs::EXAMPLES)
        .and_then(|_| fat::create_directory(directory))
        .and_then(|_| fat::write(&path, content, clock::local_time()));
    match &result {
        Ok(true) => note!("update", "{path} written, {} KiB", kibibytes(content.len())),
        Ok(false) => {}
        Err(error) => error!("update", "{path}: {error}"),
    }
    result.map_err(|error| format!("{path}: {error}"))
}
