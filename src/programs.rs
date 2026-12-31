//! The programs that the kernel runs: those of the start, and those asked for over the network.

use crate::{
    clock, fat,
    lock::Mutex,
    println,
    process::{Exit, Group, Process},
    sched,
    settings::{self, Needs},
    socket, timer, trial,
};
use alloc::{format, string::String, sync::Arc, vec::Vec};

/// Directory of the microSD card with the programs.
pub const DIRECTORY: &str = "programs";
/// Those that are only there to be moved to the other one.
pub const EXAMPLES: &str = "examples";

/// The last time that each program was started, if it has been. There is one for each name.
static STARTED: Mutex<Vec<Program>> = Mutex::new(Vec::new());

struct Program {
    /// Without the extension.
    name: String,
    group: Arc<Group>,
    status: Status,
    /// When `status` changed, in milliseconds since the board started.
    since: u64,
    failures: u32,
}

enum Status {
    /// It has not started yet. The text tells what it waits for.
    Held(&'static str),
    Running,
    /// It has failed, and will be started again. The text tells how it ended.
    Waiting(String),
    Ended(String),
}

impl Program {
    /// Whether it still has something running, even if it is only what it has started.
    fn is_active(&self) -> bool {
        !matches!(self.status, Status::Ended(_)) || self.group.running() > 0
    }

    /// State, and how it ended, for `list`.
    fn state(&self) -> (&'static str, &str) {
        match &self.status {
            _ if self.group.is_stopping() && self.is_active() => ("stopping", ""),
            _ if self.group.is_stopping() => ("stopped", ""),
            Status::Held(what) => ("held", what),
            Status::Running => ("running", ""),
            Status::Waiting(end) => ("waiting", end),
            Status::Ended(end) => ("ended", end),
        }
    }
}

/// Starts at once the programs chosen in the settings or, if they do not say anything,
/// all of them. Some may have to wait for the network or the time.
pub fn start_all() -> Result<(), fat::Error> {
    let file = trial::settings().unwrap_or_default();
    let names = match settings::startup(&file) {
        Some(names) => names.map(String::from).collect(),
        None => on_card()?,
    };
    for name in names {
        if let Err(error) = launch(&name, "", settings::needs(&file, &name)) {
            println!("program {name}: {error}");
        }
    }
    Ok(())
}

/// Whether a program is on the card.
pub fn exists(name: &str) -> Result<bool, String> {
    let names = on_card().map_err(|error| format!("{DIRECTORY}: {error}"))?;
    Ok(names.iter().any(|other| is_same(other, name)))
}

/// Starts a program that is not running. `arguments` is a text for it.
pub fn start(name: &str, arguments: &str) -> Result<(), String> {
    let names = on_card().map_err(|error| format!("{DIRECTORY}: {error}"))?;
    let name = names.iter().find(|other| is_same(other, name));
    launch(
        name.ok_or("there is no such program on the card")?,
        arguments,
        Needs::default(),
    )
}

/// Starts a program, stopping it first if it is running.
pub fn restart(name: &str, arguments: &str) -> Result<(), String> {
    const MAX_WAIT_MS: u64 = 5_000;
    const CHECK_MS: u64 = 50;
    if !exists(name)? {
        return Err("there is no such program on the card".into());
    }
    if stop(name).is_ok() {
        let end = timer::uptime_ms() + MAX_WAIT_MS;
        while is_active(name) {
            if timer::uptime_ms() > end {
                return Err("it does not stop".into());
            }
            sched::sleep_ms(CHECK_MS);
        }
    }
    start(name, arguments)
}

fn is_active(name: &str) -> bool {
    STARTED.with(|programs| {
        let mut programs = programs.iter();
        programs.any(|program| is_same(&program.name, name) && program.is_active())
    })
}

/// Asks a program to stop, with all the ones it has started. It takes a moment.
pub fn stop(name: &str) -> Result<(), String> {
    STARTED.with(|programs| {
        let program = programs.iter().find(|program| is_same(&program.name, name));
        let program = program.filter(|program| program.is_active());
        program.ok_or("it is not running")?.group.stop();
        Ok(())
    })
}

/// Removes a program that is not running from the card. What it has saved stays. Tells whether the
/// settings still have it among those that start with the board.
pub fn remove(name: &str) -> Result<bool, String> {
    if !trial::is_idle() {
        return Err(format!("{}", trial::Error::Busy));
    }
    let names = on_card().map_err(|error| format!("{DIRECTORY}: {error}"))?;
    let name = names.iter().find(|other| is_same(other, name));
    let name = name.ok_or("there is no such program on the card")?;
    let is_other = |program: &Program| !is_same(&program.name, name);
    if is_active(name) {
        return Err("it is running: stop it first".into());
    }
    let path = format!("{DIRECTORY}/{name}.elf");
    fat::remove(&path).map_err(|error| format!("{path}: {error}"))?;
    STARTED.with(|programs| programs.retain(|program| is_other(program) || program.is_active()));
    println!("program {name}: removed from the card");
    let file = trial::settings().unwrap_or_default();
    Ok(settings::startup(&file).is_some_and(|mut names| names.any(|other| is_same(other, name))))
}

/// What is known about a program.
pub struct Info {
    pub name: String,
    /// It starts with the board.
    pub is_startup: bool,
    /// What it waits for when it starts with the board.
    pub needs: Needs,
    pub state: &'static str,
    /// For how many seconds.
    pub seconds: u64,
    /// How many times it has failed.
    pub failures: u32,
    /// How many programs started by it are running.
    pub children: usize,
    /// How it ended.
    pub end: String,
    /// Bytes that it and the ones it has started take up.
    pub memory: usize,
    /// `Group::mark`, or 0 if it has not been started.
    pub mark: usize,
}

/// The programs that are on the card or have been started.
pub fn all() -> Result<Vec<Info>, String> {
    let file = trial::settings().unwrap_or_default();
    let is_startup = |name: &str| {
        settings::startup(&file).is_none_or(|mut names| names.any(|other| is_same(other, name)))
    };
    let names = on_card().map_err(|error| format!("{DIRECTORY}: {error}"))?;
    STARTED.with(|programs| {
        let started = programs.iter().map(|program| {
            let (state, end) = program.state();
            let is_running = matches!(program.status, Status::Running);
            Info {
                name: program.name.clone(),
                is_startup: is_startup(&program.name),
                needs: settings::needs(&file, &program.name),
                state,
                seconds: (timer::uptime_ms() - program.since) / 1000,
                failures: program.failures,
                children: program.group.running().saturating_sub(is_running.into()),
                end: end.into(),
                memory: program.group.memory(),
                mark: program.group.mark(),
            }
        });
        let is_started = |name: &str| programs.iter().any(|program| is_same(&program.name, name));
        let idle = names.iter().filter(|name| !is_started(name));
        let idle = idle.map(|name| Info {
            name: name.clone(),
            is_startup: is_startup(name),
            needs: settings::needs(&file, name),
            state: "idle",
            seconds: 0,
            failures: 0,
            children: 0,
            end: String::new(),
            memory: 0,
            mark: 0,
        });
        Ok(started.chain(idle).collect())
    })
}

/// One line for each program, with these fields separated by tabs: name; `startup` if it starts
/// with the board; state; for how many seconds; how many times it has failed; how many programs
/// started by it are running; and how it ended or, if it is `held`, what it waits for.
pub fn list() -> Result<String, String> {
    let lines = all()?.into_iter().map(|info| {
        let Info {
            name,
            state,
            seconds,
            failures,
            children,
            end,
            ..
        } = info;
        let startup = if info.is_startup { "startup" } else { "" };
        format!("{name}\t{startup}\t{state}\t{seconds}\t{failures}\t{children}\t{end}\n")
    });
    Ok(lines.collect())
}

/// The names of the files of the card are not case-sensitive.
fn is_same(name: &str, other: &str) -> bool {
    name.eq_ignore_ascii_case(other)
}

fn launch(name: &str, arguments: &str, needs: Needs) -> Result<(), String> {
    let group = Arc::new(Group::new());
    STARTED.with(|programs| {
        let mut others = programs.iter();
        let old = others.position(|program| is_same(&program.name, name));
        let new = Program {
            name: name.into(),
            group: group.clone(),
            status: Status::Running,
            since: timer::uptime_ms(),
            failures: 0,
        };
        match old {
            Some(index) if programs[index].is_active() => {
                return Err(match programs[index].status {
                    Status::Held(what) => format!("it is waiting for {what}"),
                    _ => "it is already running".into(),
                });
            }
            Some(index) => programs[index] = new,
            None => programs.push(new),
        }
        Ok(())
    })?;
    let (task_name, arguments) = (String::from(name), String::from(arguments));
    let task = move || {
        wait_for(needs, &task_name, &group);
        keep_running(&task_name, &arguments, &group)
    };
    if !sched::spawn("program", task) {
        let error = String::from("not enough memory");
        set_status(name, Status::Ended(error.clone()));
        return Err(error);
    }
    Ok(())
}

fn set_status(name: &str, status: Status) {
    STARTED.with(|programs| {
        if let Some(program) = programs.iter_mut().find(|program| program.name == name) {
            program.failures += u32::from(matches!(status, Status::Waiting(_)));
            program.status = status;
            program.since = timer::uptime_ms();
        }
    });
}

/// Waits for what a program needs before starting, or until it has to stop.
fn wait_for(needs: Needs, name: &str, group: &Group) {
    const CHECK_MS: u64 = 100;
    let has_network = || socket::with_host(|host| host.address()).flatten().is_some();
    let has_time = || clock::now_ms().is_some();
    let wait = |what, is_ready: &dyn Fn() -> bool| {
        if is_ready() {
            return;
        }
        println!("program {name}: waiting for {what}");
        set_status(name, Status::Held(what));
        while !is_ready() && !group.is_stopping() {
            group.sleep_ms(CHECK_MS);
        }
    };
    if needs.network {
        wait("the network", &has_network);
    }
    if needs.time {
        wait("the time", &has_time);
    }
    if (needs.network || needs.time) && !group.is_stopping() {
        println!("program {name}: starting");
        set_status(name, Status::Running);
    }
}

/// Runs a program and, each time it fails, starts it again. The more it fails in a row, the
/// longer it waits.
fn keep_running(name: &str, arguments: &str, group: &Arc<Group>) {
    const MIN_WAIT_MS: u64 = 1_000;
    const MAX_WAIT_MS: u64 = 300_000;
    /// A failure after running for this long has nothing to do with the previous ones.
    const STABLE_MS: u64 = 60_000;
    let path = format!("{DIRECTORY}/{name}.elf");
    let mut wait = MIN_WAIT_MS;
    let end = loop {
        if group.is_stopping() {
            break format!("{}", Exit::Stopped);
        }
        let start = timer::uptime_ms();
        let result = Process::load(&path, arguments.into(), group, None).map(Process::run);
        let (end, must_repeat) = match result {
            _ if group.is_stopping() => break format!("{}", Exit::Stopped),
            Ok(exit) => (format!("{exit}"), exit.is_failure()),
            Err(error) => (format!("{error}"), error.is_temporary()),
        };
        if !must_repeat {
            break end;
        }
        if timer::uptime_ms() - start >= STABLE_MS {
            wait = MIN_WAIT_MS;
        }
        println!(
            "program {name}: {end}; starting it again in {} s",
            wait / 1000
        );
        set_status(name, Status::Waiting(end));
        group.sleep_ms(wait);
        set_status(name, Status::Running);
        wait = (wait * 2).min(MAX_WAIT_MS);
    };
    println!("program {name}: {end}");
    set_status(name, Status::Ended(end));
}

/// Names of the programs on the microSD card, without the extension.
fn on_card() -> Result<Vec<String>, fat::Error> {
    let entries = match fat::list(DIRECTORY) {
        Err(fat::Error::NotFound) => {
            println!("programs: there is no {DIRECTORY} directory");
            return Ok(Vec::new());
        }
        result => result?,
    };
    let files = entries.iter().filter(|entry| !entry.is_directory);
    let names = files.filter_map(|entry| {
        let (name, extension) = entry.name.rsplit_once('.')?;
        // Those starting with a dot are hidden: macOS creates them.
        let is_program = extension.eq_ignore_ascii_case("elf") && !name.starts_with('.');
        is_program.then(|| name.into())
    });
    Ok(names.collect())
}
