//! What can be asked for from the administration page.
//!
//! Each request has a first line with its parameters, separated by tabs, and then its content. The
//! answer is JSON, unless it is the content of something.

use super::{
    databases, files,
    json::{self, Object},
    tools,
};
use crate::{
    calendar::Date,
    clock, console, cron, fat, heap, link, log, mailbox, net,
    origins::Origins,
    programs::{self, Kind},
    restart,
    sched::{self, TaskState},
    screen, settings, smp, socket, timer, trial,
    update::PIECE_SIZE,
};
use alloc::{format, string::String, vec, vec::Vec};
use core::fmt::Display;

pub fn run(action: &str, request: &[u8]) -> Result<Vec<u8>, String> {
    let end = request.iter().position(|&byte| byte == b'\n');
    let (line, content) = match end {
        Some(end) => (&request[..end], &request[end + 1..]),
        None => (request, &[][..]),
    };
    let line = str::from_utf8(line).map_err(|_| "it is not UTF-8 text")?;
    let mut parameters = line.split('\t');
    let mut next = || parameters.next().unwrap_or_default();
    let done = |()| String::from("{}");
    let answer = match action {
        "about" => about(),
        "status" => status(),
        "storage" => storage()?,

        "programs" => list_programs()?,
        "start" => log_order("started", next(), |name| programs::start(name, "")).map(done)?,
        "stop" => log_order("stopped", next(), programs::stop).map(done)?,

        "files" => files::list(next())?,
        "read" => return files::read(next(), number(next())?, PIECE_SIZE),
        "write" => files::write(next(), content).map(done)?,
        "append" => files::append(next(), number(next())?, content).map(done)?,
        "copy" => {
            let (from, to, position) = (next(), next(), number(next())?);
            let (position, is_last) = files::copy(from, to, position, next() == "replace")?;
            Object::new()
                .number("position", position)
                .number("done", is_last)
                .end()
        }
        "rename" => files::rename(next(), next(), next() == "replace").map(done)?,
        "mkdir" => files::create_directory(next()).map(done)?,
        "remove" => files::remove(next()).map(done)?,
        "add-program" => {
            let file = next();
            let (name, kind) = programs::split(file)
                .ok_or_else(|| format!("{file}: programs end in .elf or .lua"))?;
            programs::add(name, kind, content).map(|_| done(()))?
        }
        "move-to-programs" => {
            files::move_to_programs(next(), next(), next() == "replace").map(done)?
        }
        "move-from-programs" => {
            files::move_from_programs(next(), next(), next() == "replace").map(done)?
        }
        "rename-program" => programs::rename(next(), next()).map(done)?,
        "remove-program" => programs::remove(next()).map(done)?,

        _ if action.starts_with("db-") => databases::run(action, next(), content)?,

        "cron" => list_jobs(),
        "cron-times" => next_times(next())?,
        "save-cron" => cron::save(content).map(done)?,
        "run-job" => cron::run_now(content).map(done)?,

        "download-test" => {
            // To measure the network. It is encrypted later: nothing on the way can make it smaller.
            const MAX_SIZE: usize = 4 << 20;
            return Ok(vec![0; number::<usize>(next())?.min(MAX_SIZE)]);
        }
        "networks" => networks(next() == "scan")?,
        _ if action.starts_with("net-") => tools::run(action, next)?,

        "settings" => return trial::settings().map_err(text),
        "save-settings" => save_settings(content)?,

        "install" => Object::new().number("new", install(content)?).end(),
        "confirm" => trial::confirm(clock::local_time())
            .map_err(text)
            .map(done)?,
        "restart" => trial::restart().map_err(text).map(done)?,
        "power-off" => trial::power_off().map_err(text).map(done)?,

        "logs" => logs()?,
        "log" => {
            let content = log::read(number(next())?).map_err(text)?;
            return content
                .map(String::into_bytes)
                .ok_or("it does not exist any more".into());
        }
        "messages" => return Ok(console::messages(number(next())?)),
        "screen" => return Ok(console::screen(number(next())?)),
        "font" => return Ok(screen::FONT.to_vec()),
        _ => return Err("the kernel does not know how to do it".into()),
    };
    Ok(answer.into_bytes())
}

pub fn text(error: impl Display) -> String {
    format!("{error}")
}

fn number<T: core::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse().map_err(|_| "a number is missing".into())
}

fn log_order(
    what: &str,
    name: &str,
    order: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    order(name).inspect(|()| note!("admin", "program {name} {what}"))
}

/// What does not change until the board restarts.
fn about() -> String {
    let code = mailbox::board_code();
    let model = code.map(|code| {
        // Only the new codes tell the model.
        let name = match (code >> 23 & 1, code >> 4 & 0xFF) {
            (1, 0x12) => "Raspberry Pi Zero 2 W",
            (1, 0x08) => "Raspberry Pi 3 Model B",
            (1, 0x0D) => "Raspberry Pi 3 Model B+",
            (1, 0x0E) => "Raspberry Pi 3 Model A+",
            _ => "Raspberry Pi",
        };
        format!("{name} (revision {code:x})")
    });
    let firmware = mailbox::firmware_date().map(|date| format!("{}", Date::new(date.into())));
    let serial = mailbox::serial_number().map(|serial| format!("{serial:016x}"));
    Object::new()
        .text("version", env!("CARGO_PKG_VERSION"))
        .text("model", &model.unwrap_or_default())
        .text("serial", &serial.unwrap_or_default())
        .text("firmware", &firmware.unwrap_or_default())
        .number("restarted", restart::was_restarted())
        .number("cores", smp::CORES)
        .end()
}

fn status() -> String {
    let uptime = timer::uptime_ms();
    let time = clock::at(uptime);
    let local = time.map(|time| format!("{}", Date::new(clock::to_local(time))));
    let trial = Object::new()
        .number("active", trial::is_on_trial())
        .number("leaving", trial::is_installing())
        .text("subject", trial::subject())
        .number("seconds", trial::seconds_left())
        .text("error", &trial::last_error().unwrap_or_default());
    Object::new()
        .number("uptime", uptime)
        .option("time", time)
        .text("local", &local.unwrap_or_default())
        .raw("trial", &trial.end())
        .number("memory_free", heap::free_bytes())
        .number("memory_total", heap::total_bytes())
        .raw(
            "cores",
            &json::list(sched::busy().map(microseconds).into_iter()),
        )
        .option("temperature", mailbox::temperature())
        .option("clock", mailbox::core_clock())
        .option("throttling", mailbox::throttling())
        .raw("wifi", &wifi())
        .raw("network", &network())
        .end()
}

/// Converts the units of `timer::now`.
fn microseconds(time: u64) -> String {
    format!("{}", time / (timer::from_ms(1) / 1000).max(1))
}

fn wifi() -> String {
    let Some(link) = link::current() else {
        return "null".into();
    };
    Object::new()
        .text("name", &link.name)
        .text("access_point", &address(link.access_point))
        .text("mac", &link::mac_address().map(address).unwrap_or_default())
        .number("channel", link.channel)
        .number("signal", link.signal)
        .text("security", &format!("{}", link.security))
        .number("second", link.is_second)
        .number("seconds", (timer::uptime_ms() - link.since) / 1000)
        .end()
}

pub fn address(mac: [u8; 6]) -> String {
    let [a, b, c, d, e, f] = mac;
    format!("{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}")
}

fn network() -> String {
    let config: Option<net::Config> = socket::with_host(|host| host.config()).flatten();
    let Some(config) = config else {
        return "null".into();
    };
    let optional = |address: Option<_>| address.map(text).unwrap_or_default();
    let name = socket::with_host(|host| host.name()).flatten();
    Object::new()
        .text("name", &name.unwrap_or_default())
        .text("address", &text(config.address))
        .number("prefix", config.prefix)
        .text("gateway", &optional(config.gateway))
        .text("dns", &optional(config.name_server.or(config.gateway)))
        .end()
}

fn storage() -> Result<String, String> {
    let (size, free) = fat::usage().map_err(text)?;
    Ok(Object::new()
        .number("size", size)
        .number("free", free)
        .end())
}

fn list_programs() -> Result<String, String> {
    let now = timer::uptime_ms();
    let tasks = sched::tasks();
    let programs = programs::all()?;
    let origins = Origins::read();
    let list = json::list(programs.iter().map(|program| {
        let kind = program.kind.unwrap_or(Kind::Native);
        let own = tasks.iter();
        let own = own.filter(|task| task.program != 0 && task.program == program.mark);
        let can = Object::new()
            .number("network", program.permissions.network)
            .number("pins", program.permissions.pins)
            .number("files", program.permissions.files);
        Object::new()
            .text("name", &program.name)
            .text("file", &kind.file(&program.name))
            .option("place", program.place)
            .number("network", program.needs.network)
            .number("time", program.needs.time)
            .number("delay", program.needs.delay)
            .raw("can", &can.end())
            .text("state", program.state)
            .number("seconds", program.seconds)
            .number("failures", program.failures)
            .number("children", program.children)
            .text("end", &program.end)
            .text(
                "origin",
                &origins.find(&program.name, kind).unwrap_or_default(),
            )
            .number("memory", program.memory)
            .number("busy", microseconds(own.map(|task| task.busy).sum()))
            .end()
    }));
    let tasks = json::list(tasks.iter().map(|task| {
        let program = programs
            .iter()
            .find(|program| task.program != 0 && program.mark == task.program);
        let (state, core) = match task.state {
            TaskState::Running(core) => ("running", Some(core)),
            TaskState::Ready => ("ready", None),
            TaskState::Sleeping => ("sleeping", None),
        };
        Object::new()
            .number("number", task.number)
            .text("name", task.name)
            .text("program", program.map_or("", |program| &program.name))
            .text("state", state)
            .option("core", core)
            .number("busy", microseconds(task.busy))
            .end()
    }));
    Ok(Object::new()
        .number("now", now)
        .raw("programs", &list)
        .raw("tasks", &tasks)
        .end())
}

/// The table of what is done at certain times. The times are those that the clocks around show.
fn list_jobs() -> String {
    let (text, jobs) = cron::table();
    let jobs = jobs.iter().map(|job| {
        let object = Object::new()
            .number("number", job.number)
            .text("line", &job.line)
            .number("on", job.is_on);
        let object = match &job.content {
            Ok((expression, command)) => {
                let (action, program, arguments) = command.parts();
                let next = cron::next(expression, 1).first().copied();
                object
                    .text("when", cron::expression_of(&job.line))
                    .text("action", action)
                    .text("program", program)
                    .text("arguments", arguments)
                    .option("next", next.filter(|_| job.is_on).map(clock::to_local))
            }
            Err(error) => object.text("error", error),
        };
        let last = job.last.as_ref().map(|last| {
            Object::new()
                .option("time", last.time.map(clock::to_local))
                .text("error", last.error.as_deref().unwrap_or_default())
                .end()
        });
        object.raw("last", last.as_deref().unwrap_or("null")).end()
    });
    Object::new()
        .text("text", &text)
        .option("now", clock::local_time())
        .raw("jobs", &json::list(jobs))
        .end()
}

/// The next times of an expression, to check that it is what was meant.
fn next_times(expression: &str) -> Result<String, String> {
    const COUNT: usize = 4;
    let times = cron::next(&cron::Expression::parse(expression)?, COUNT);
    let times = times
        .into_iter()
        .map(|time| format!("{}", clock::to_local(time)));
    Ok(json::list(times))
}

fn networks(is_new: bool) -> Result<String, String> {
    if is_new && !link::ask_scan() {
        return Err("there is no Wi-Fi connection".into());
    }
    Ok(link::with_scan(|scan| {
        let networks = scan.networks.iter().map(|network| {
            Object::new()
                .text("name", &network.name)
                .text("access_point", &address(network.address))
                .number("channel", network.channel)
                .number("signal", network.signal)
                .text("security", &format!("{}", network.security))
                .end()
        });
        let age = scan.ended_at.map(|end| (timer::uptime_ms() - end) / 1000);
        Object::new()
            .number("running", scan.is_running)
            .option("age", age)
            .text("error", scan.error.as_deref().unwrap_or_default())
            .raw("networks", &json::list(networks))
            .end()
    }))
}

/// Restarts the board to try out other settings, unless what changes has no risk.
fn save_settings(file: &[u8]) -> Result<String, String> {
    let current = trial::settings().map_err(text)?;
    settings::check(file)?;
    // Otherwise nobody would be able to confirm them from here.
    if settings::access(file).map_err(text)?.account.is_none() {
        return Err("without \"admin.user\" and \"admin.password\" there would be no page".into());
    }
    let changes = settings::changes(&current, file);
    let result = if file == current {
        "same"
    } else if changes.lines().all(|line| line.starts_with("programs.")) {
        trial::write_settings(file, clock::local_time()).map_err(text)?;
        note!("admin", "settings saved");
        "saved"
    } else {
        trial::install_settings(file).map_err(text)?;
        "trying"
    };
    Ok(Object::new()
        .text("result", result)
        .raw("changes", &json::list(changes.lines().map(json::text)))
        .end())
}

/// Installs a kernel and restarts the board to try it out. Returns `false` if it is already the
/// usual one.
pub fn install(image: &[u8]) -> Result<bool, String> {
    // Any other file would not start, and there would be nobody to restart the board.
    let mark = trial::MARK.as_bytes();
    if !image.windows(mark.len()).any(|part| part == mark) {
        return Err("it is not a kernel of ZeroOS".into());
    }
    let mut copy = Vec::new();
    copy.try_reserve_exact(image.len())
        .map_err(|_| "not enough memory")?;
    copy.extend_from_slice(image);
    trial::install(copy).map_err(text)
}

fn logs() -> Result<String, String> {
    let files = log::save().and_then(|()| log::describe()).map_err(text)?;
    Ok(json::list(files.iter().map(|file| {
        Object::new()
            .number("number", file.number)
            .number("size", file.size)
            .text("date", &file.date)
            .number("errors", file.errors)
            .number("warnings", file.warnings)
            .end()
    })))
}
