//! The programs that the kernel runs: those of the start, and those asked for over the network.

pub mod projects;

use crate::{
    clock, cron, data, fat,
    lock::Mutex,
    origins,
    process::{self, Exit, Group, Process},
    sched,
    settings::{self, Needs, Permissions},
    socket, timer, trial,
    update::{self, MAIN},
};
use alloc::{format, string::String, sync::Arc, vec::Vec};
use core::fmt;

/// Directory of the microSD card with the programs.
pub const DIRECTORY: &str = "programs";
/// Those that are only there to be moved to the other one.
pub const EXAMPLES: &str = "examples";
/// How they are made, for people to read.
pub const SOURCES: &str = "examples/src";

/// Runs the programs in Lua. It is a program too, and by itself it is like any other.
pub const INTERPRETER: &str = "programs/lua.elf";

/// What a program is, as the extension of its file tells. With the same name, the first ones are used.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// For the processor.
    Native,
    /// Text, for the interpreter: see `Process::load`.
    Lua,
    /// The same, with a directory instead of a file: see `projects`.
    Project,
}

impl Kind {
    /// Name of the file, or of the directory, of a program.
    pub fn file(self, name: &str) -> String {
        match self {
            Kind::Native => format!("{name}.elf"),
            Kind::Lua => format!("{name}.lua"),
            Kind::Project => name.into(),
        }
    }
}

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
    /// Only for those that start with the board, and until they have started.
    turn: Option<Turn>,
}

/// When a program starts with the board.
#[derive(Clone, Copy)]
struct Turn {
    /// Its place among all of them.
    place: usize,
    needs: Needs,
}

/// What a program is waiting for, to start.
#[derive(Clone, Copy, PartialEq)]
enum Wait {
    Network,
    Time,
    /// Those before it have to start first.
    Turn,
    /// Its delay, in seconds.
    Delay(u32),
}

impl fmt::Display for Wait {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Wait::Network => f.write_str("the network"),
            Wait::Time => f.write_str("the time"),
            Wait::Turn => f.write_str("its turn"),
            Wait::Delay(seconds) => write!(f, "{seconds} s"),
        }
    }
}

enum Status {
    /// It has not started yet.
    Held(Wait),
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
    fn state(&self) -> (&'static str, String) {
        match &self.status {
            _ if self.group.is_stopping() && self.is_active() => ("stopping", String::new()),
            _ if self.group.is_stopping() => ("stopped", String::new()),
            Status::Held(wait) => ("held", format!("{wait}")),
            Status::Running => ("running", String::new()),
            Status::Waiting(end) => ("waiting", end.clone()),
            Status::Ended(end) => ("ended", end.clone()),
        }
    }
}

/// Starts the programs chosen in the settings or, if they do not say anything, all of them: one
/// after another, in order. Those that wait for the network or the time let the others go ahead.
pub fn start_all() -> Result<(), fat::Error> {
    let file = trial::settings().unwrap_or_default();
    if let Err(error) = settings::check_delays(&file) {
        warning!("programs", "{}: {error}", settings::FILE);
    }
    for name in settings::limited(&file) {
        // With a wrong name, it would seem that the right one is limited.
        if exists(name) == Ok(false) {
            warning!(
                "programs",
                "{name} has limits in the settings, but is not on the card"
            );
        }
    }
    projects::recover();
    check_files()?;
    for (place, name) in startup(&file)?.into_iter().enumerate() {
        let needs = settings::needs(&file, &name);
        if let Err(error) = launch(&name, "", Some(Turn { place, needs })) {
            error!(&name, "{error}");
        }
    }
    Ok(())
}

/// The programs that start with the board, in order.
fn startup(file: &[u8]) -> Result<Vec<String>, fat::Error> {
    match settings::startup(file) {
        Some(names) => Ok(names.map(String::from).collect()),
        None => on_card(),
    }
}

/// Tells about the files that seem to be programs, but cannot be started.
fn check_files() -> Result<(), fat::Error> {
    let files = files()?;
    for (name, kind) in files.iter().filter(|(_, kind)| *kind != Kind::Native) {
        let file = kind.file(name);
        if !update::is_program_name(name) {
            warning!("programs", "{file}: {NAME_RULE}");
        } else if let Some(other) = files
            .iter()
            .filter(|other| is_before(other, name, *kind))
            .map(|(_, other)| other)
            .min()
        {
            let other = other.file(name);
            warning!("programs", "{file} is not used, as there is also {other}");
        } else if *kind == Kind::Project && !projects::is_project(&path_of(name, *kind)) {
            warning!("programs", "{file}: {MAIN} is missing");
        }
    }
    Ok(())
}

/// A program on the card: its name as it is there, and what it is.
fn find(name: &str) -> Result<Option<(String, Kind)>, String> {
    let programs = all_on_card().map_err(|error| format!("{DIRECTORY}: {error}"))?;
    let mut programs = programs.into_iter();
    Ok(programs.find(|(other, _)| is_same(other, name)))
}

/// Whether a program is on the card.
pub fn exists(name: &str) -> Result<bool, String> {
    Ok(find(name)?.is_some())
}

/// Name of the file of a program, or of its directory.
pub fn file_of(name: &str) -> Result<String, String> {
    let (name, kind) = find(name)?.ok_or(MISSING)?;
    Ok(kind.file(&name))
}

/// Starts a program that is not running. `arguments` is a text for it.
pub fn start(name: &str, arguments: &str) -> Result<(), String> {
    let (name, _) = find(name)?.ok_or(MISSING)?;
    launch(&name, arguments, None)
}

/// Starts a program, stopping it first if it is running.
pub fn restart(name: &str, arguments: &str) -> Result<(), String> {
    const MAX_WAIT_MS: u64 = 5_000;
    const CHECK_MS: u64 = 50;
    if !exists(name)? {
        return Err(MISSING.into());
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

const MISSING: &str = "there is no such program on the card";
const NAME_RULE: &str = "a name can only have letters, digits, - and _, and 32 of them at most";

/// Path of a program.
fn path_of(name: &str, kind: Kind) -> String {
    format!("{DIRECTORY}/{}", kind.file(name))
}

/// Path of the file that runs.
fn start_of(name: &str, kind: Kind) -> String {
    let path = path_of(name, kind);
    match kind {
        Kind::Project => format!("{path}/{MAIN}"),
        _ => path,
    }
}

/// Checks that a program can be changed now, and returns its name as it is on the card, and what it is.
fn find_idle(name: &str) -> Result<(String, Kind), String> {
    if !trial::is_idle() {
        return Err(format!("{}", trial::Error::Busy));
    }
    let (name, kind) = find(name)?.ok_or(MISSING)?;
    match is_active(&name) {
        true => Err("it is running: stop it first".into()),
        false => Ok((name, kind)),
    }
}

/// Checks that there can be a program with this name, before it is put with the others.
fn check_name(name: &str, kind: Kind) -> Result<(), String> {
    if !trial::is_idle() {
        return Err(format!("{}", trial::Error::Busy));
    }
    if !update::is_program_name(name) {
        return Err(format!("{name}: {NAME_RULE}"));
    }
    // Everything else about a program goes by its name.
    if let Some((other, old)) = find(name)?
        && old != kind
    {
        let other = old.file(&other);
        return Err(format!(
            "there is already a program in {other}: remove it first"
        ));
    }
    Ok(())
}

/// The same, also with what it is going to be: a file or, for a project, its path.
fn check_new(name: &str, kind: Kind, from: &str) -> Result<(), String> {
    check_name(name, kind)?;
    match kind {
        Kind::Project => projects::check(from),
        _ => check_image(
            name,
            kind,
            &fat::read(from).map_err(|error| format!("{from}: {error}"))?,
        ),
    }
}

fn check_image(name: &str, kind: Kind, image: &[u8]) -> Result<(), String> {
    match kind {
        Kind::Native => match process::check_image(image) {
            Ok(_) => Ok(()),
            Err(error) => Err(format!("{name}: {error}")),
        },
        _ => check_script(name, image),
    }
}

/// Lua can also be compiled, but not by everybody in the same way.
fn check_script(name: &str, content: &[u8]) -> Result<(), String> {
    match str::from_utf8(content) {
        Ok(text) if !text.contains('\0') && !text.starts_with('\x1b') => Ok(()),
        _ => Err(format!("{name}: it is not a text in Lua")),
    }
}

/// Saves a program, in the place of the one with the same name if there is one. Returns `false` if it
/// was already there.
pub fn add(name: &str, kind: Kind, image: &[u8]) -> Result<bool, String> {
    check_name(name, kind)?;
    check_image(name, kind, image)?;
    let is_new = fat::create_directory(DIRECTORY)
        .and_then(|_| fat::write(&path_of(name, kind), image, clock::local_time()))
        .map_err(|error| format!("{name}: {error}"))?;
    if is_new {
        note!(name, "written, {}", size_of(image));
    }
    Ok(is_new)
}

fn size_of(content: &[u8]) -> String {
    match content.len() {
        size @ ..1024 => format!("{size} bytes"),
        size => format!("{} KiB", crate::kibibytes(size)),
    }
}

/// The same as `add`, for a project: `packed` is made by `update::pack`.
pub fn add_project(name: &str, packed: &[u8]) -> Result<bool, String> {
    check_name(name, Kind::Project)?;
    fat::create_directory(DIRECTORY).map_err(|error| format!("{DIRECTORY}: {error}"))?;
    let count = projects::write(name, packed)?;
    if let Some(count) = count {
        let files = if count == 1 { "file" } else { "files" };
        note!(name, "written, {count} {files}, {}", size_of(packed));
    }
    Ok(count.is_some())
}

/// Puts a file of the card, or a directory with a project, with the programs.
pub fn move_in(from: &str, name: &str, can_replace: bool) -> Result<(), String> {
    let failed = |error| format!("{from}: {error}");
    // What is only on its way has another extension after its own.
    let file = from.strip_suffix(".new").unwrap_or(from);
    let kind = match fat::info(from).map_err(failed)?.is_directory {
        true => Kind::Project,
        false => split(file).map_or(Kind::Native, |(_, kind)| kind),
    };
    check_new(name, kind, from)?;
    fat::create_directory(DIRECTORY)
        .and_then(|_| match kind {
            Kind::Project => projects::move_in(from, name, can_replace),
            _ => fat::rename(from, &path_of(name, kind), can_replace),
        })
        .map_err(failed)?;
    note!("admin", "{from} is now the program {name}");
    origins::note(name, from);
    Ok(())
}

/// Takes a program that is not running out of the programs and the settings, and leaves it in a
/// directory.
pub fn move_out(name: &str, directory: &str, can_replace: bool) -> Result<(), String> {
    let (name, kind) = find_idle(name)?;
    let to = format!("{}/{}", directory.trim_end_matches('/'), kind.file(&name));
    fat::rename(&path_of(&name, kind), &to, can_replace)
        .map_err(|error| format!("{to}: {error}"))?;
    note!(&name, "moved to {to}");
    forget(&name, None);
    Ok(())
}

/// Gives another name to a program that is not running, also in the settings, in the schedule and to
/// what it has saved.
pub fn rename(name: &str, new_name: &str) -> Result<(), String> {
    let (name, kind) = find_idle(name)?;
    let (from, to) = (path_of(&name, kind), path_of(new_name, kind));
    check_new(new_name, kind, &from)?;
    let is_other = !is_same(&name, new_name);
    if is_other && data::exists(new_name) {
        return Err(format!(
            "there are already files of a program called {new_name}"
        ));
    }
    fat::rename(&from, &to, false).map_err(|error| format!("{to}: {error}"))?;
    note!(&name, "it is {new_name} now");
    if is_other && let Err(error) = data::rename(&name, new_name) {
        warning!(
            new_name,
            "what it had saved is still with its old name: {error}"
        );
    }
    origins::rename(&name, new_name, kind);
    if is_other {
        forget(&name, Some(new_name));
        match cron::rename_program(&name, new_name) {
            Ok(true) => note!(&name, "it is {new_name} in the schedule too"),
            Ok(false) => {}
            Err(error) => warning!(&name, "it is still in the schedule: {error}"),
        }
    }
    Ok(())
}

/// Removes a program that is not running from the card and from the settings. What it has saved
/// stays.
pub fn remove(name: &str) -> Result<(), String> {
    let (name, kind) = find_idle(name)?;
    let path = path_of(&name, kind);
    match kind {
        Kind::Project => projects::remove(&name),
        _ => fat::remove(&path),
    }
    .map_err(|error| format!("{path}: {error}"))?;
    note!(&name, "removed from the card");
    forget(&name, None);
    Ok(())
}

/// Name of a program from the path of the file that runs, if it is one.
pub fn name_of(path: &str) -> Option<&str> {
    let mut names = path.split('/').filter(|name| !name.is_empty());
    let (directory, file) = (names.next()?, names.next()?);
    let name = match names.next() {
        None => split(file)?.0,
        Some(main) => is_same(main, MAIN).then_some(file)?,
    };
    (is_same(directory, DIRECTORY) && names.next().is_none()).then_some(name)
}

/// The program that a file or directory of the card is, or is part of.
pub fn owner_of(path: &str) -> Option<(&str, Kind)> {
    let mut names = path.split('/').filter(|name| !name.is_empty());
    let (directory, file) = (names.next()?, names.next()?);
    if !is_same(directory, DIRECTORY) || file.starts_with('.') {
        return None;
    }
    match split(file) {
        Some(program) => names.next().is_none().then_some(program),
        None => {
            projects::is_project(&path_of(file, Kind::Project)).then_some((file, Kind::Project))
        }
    }
}

/// What is before the extension of a file, and what it is, if it can be a program. Projects are not files.
pub fn split(file: &str) -> Option<(&str, Kind)> {
    let (name, extension) = file.rsplit_once('.')?;
    let kind = match () {
        _ if is_same(extension, "elf") => Kind::Native,
        _ if is_same(extension, "lua") => Kind::Lua,
        _ => return None,
    };
    Some((name, kind))
}

/// Takes a program that is not on the card out of the list and the settings, where it may have
/// another name now.
fn forget(name: &str, new_name: Option<&str>) {
    origins::forget(name);
    let is_other = |program: &Program| !is_same(&program.name, name);
    STARTED.with(|programs| programs.retain(|program| is_other(program) || program.is_active()));
    let file = trial::settings().unwrap_or_default();
    let Some(file) = settings::rename_program(&file, name, new_name) else {
        return;
    };
    match trial::write_settings(file.as_bytes(), clock::local_time()) {
        Ok(()) => match new_name {
            Some(new_name) => note!(name, "it is {new_name} in the settings too"),
            None => note!(name, "removed from the settings"),
        },
        Err(error) => warning!(name, "it is still in the settings: {error}"),
    }
}

/// What is known about a program.
pub struct Info {
    pub name: String,
    /// `None` if it is no longer on the card.
    pub kind: Option<Kind>,
    /// Its place among those that start with the board, if it does.
    pub place: Option<usize>,
    /// What it waits for when it starts with the board.
    pub needs: Needs,
    /// From its next start on.
    pub permissions: Permissions,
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
    let text = |error| format!("{DIRECTORY}: {error}");
    let files = all_on_card().map_err(text)?;
    let startup = startup(&file).map_err(text)?;
    let place = |name: &str| startup.iter().position(|other| is_same(other, name));
    STARTED.with(|programs| {
        let started = programs.iter().map(|program| {
            let (state, end) = program.state();
            let is_running = matches!(program.status, Status::Running);
            Info {
                name: program.name.clone(),
                kind: files
                    .iter()
                    .find(|(name, _)| is_same(name, &program.name))
                    .map(|(_, kind)| *kind),
                place: place(&program.name),
                needs: settings::needs(&file, &program.name),
                permissions: settings::permissions(&file, &program.name),
                state,
                seconds: (timer::uptime_ms() - program.since) / 1000,
                failures: program.failures,
                children: program.group.running().saturating_sub(is_running.into()),
                end,
                memory: program.group.memory(),
                mark: program.group.mark(),
            }
        });
        let is_started = |name: &str| programs.iter().any(|program| is_same(&program.name, name));
        let idle = files.iter().filter(|(name, _)| !is_started(name));
        let idle = idle.map(|(name, kind)| Info {
            name: name.clone(),
            kind: Some(*kind),
            place: place(name),
            needs: settings::needs(&file, name),
            permissions: settings::permissions(&file, name),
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

/// Name of the program with this `Group::mark`, which must be running.
pub fn with_mark(mark: usize) -> Option<String> {
    STARTED.with(|programs| {
        let mut programs = programs.iter();
        let program = programs.find(|program| program.group.mark() == mark)?;
        Some(program.name.clone())
    })
}

/// One line for each program, with these fields separated by tabs: name; `startup` if it starts
/// with the board; state; for how many seconds; how many times it has failed; how many programs
/// started by it are running; and how it ended or, if it is `held`, what it waits for.
pub fn list() -> Result<String, String> {
    let lines = all()?.into_iter().map(|info| {
        let Info {
            name,
            place,
            state,
            seconds,
            failures,
            children,
            end,
            ..
        } = info;
        let startup = if place.is_some() { "startup" } else { "" };
        format!("{name}\t{startup}\t{state}\t{seconds}\t{failures}\t{children}\t{end}\n")
    });
    Ok(lines.collect())
}

/// The names of the files of the card are not case-sensitive.
pub fn is_same(name: &str, other: &str) -> bool {
    name.eq_ignore_ascii_case(other)
}

fn launch(name: &str, arguments: &str, turn: Option<Turn>) -> Result<(), String> {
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
            turn,
        };
        match old {
            Some(index) if programs[index].is_active() => {
                return Err(match programs[index].status {
                    Status::Held(wait) => format!("it is waiting for {wait}"),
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
        if let Some(turn) = turn {
            wait_for(turn, &task_name, &group);
        }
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
            if matches!(status, Status::Ended(_)) {
                program.turn = None;
            }
            program.status = status;
            program.since = timer::uptime_ms();
        }
    });
}

/// Waits until a program can start with the board, or until it has to stop.
fn wait_for(turn: Turn, name: &str, group: &Group) {
    const CHECK_MS: u64 = 100;
    /// Those before it normally take very little.
    const CHECK_TURN_MS: u64 = 10;
    let Turn { place, needs } = turn;
    let mut current = None;
    // Since when nothing but the delay is missing.
    let mut start = None;
    while !group.is_stopping() {
        let has_network = socket::with_host(|host| host.address()).flatten().is_some();
        let has_time = clock::now_ms().is_some();
        let missing = |needs: Needs| match needs {
            Needs { network: true, .. } if !has_network => Some(Wait::Network),
            Needs { time: true, .. } if !has_time => Some(Wait::Time),
            _ => None,
        };
        // Those that cannot start yet do not hold back the ones after them.
        let is_next = || {
            let is_before = |turn: Turn| turn.place < place && missing(turn.needs).is_none();
            STARTED.with(|programs| {
                !programs
                    .iter()
                    .filter_map(|program| program.turn)
                    .any(is_before)
            })
        };
        let wait = missing(needs).or_else(|| (!is_next()).then_some(Wait::Turn));
        let wait = match wait {
            Some(wait) => {
                start = None;
                wait
            }
            None => {
                let start = *start.get_or_insert_with(timer::uptime_ms);
                if timer::uptime_ms() - start >= u64::from(needs.delay) * 1000 {
                    break;
                }
                Wait::Delay(needs.delay)
            }
        };
        if current != Some(wait) {
            if wait != Wait::Turn {
                note!(name, "waiting for {wait}");
            }
            set_status(name, Status::Held(wait));
            current = Some(wait);
        }
        group.sleep_ms(if wait == Wait::Turn {
            CHECK_TURN_MS
        } else {
            CHECK_MS
        });
    }
    if !group.is_stopping() {
        note!(name, "starting");
        set_status(name, Status::Running);
    }
}

/// Lets the programs after this one start.
fn pass_turn(name: &str) {
    STARTED.with(|programs| {
        if let Some(program) = programs.iter_mut().find(|program| program.name == name) {
            program.turn = None;
        }
    });
}

/// Runs a program and, each time it fails, starts it again. The more it fails in a row, the
/// longer it waits.
fn keep_running(name: &str, arguments: &str, group: &Arc<Group>) {
    const MIN_WAIT_MS: u64 = 1_000;
    const MAX_WAIT_MS: u64 = 300_000;
    /// A failure after running for this long has nothing to do with the previous ones.
    const STABLE_MS: u64 = 60_000;
    let mut wait = MIN_WAIT_MS;
    let (end, is_error) = loop {
        if group.is_stopping() {
            break (format!("{}", Exit::Stopped), false);
        }
        let start = timer::uptime_ms();
        // If it is not there, or the card cannot be read, loading it tells why.
        let kind = find(name).ok().flatten().map(|(_, kind)| kind);
        let path = start_of(name, kind.unwrap_or(Kind::Native));
        let result = Process::load(&path, arguments.into(), group, None);
        pass_turn(name);
        let result = result.map(Process::run);
        // Those that fail are started again, unless they cannot even start.
        let is_loaded = result.is_ok();
        let (end, must_repeat) = match result {
            _ if group.is_stopping() => break (format!("{}", Exit::Stopped), false),
            Ok(exit) => (format!("{exit}"), exit.is_failure()),
            Err(error) => (format!("{error}"), error.is_temporary()),
        };
        if !must_repeat {
            break (end, !is_loaded);
        }
        if timer::uptime_ms() - start >= STABLE_MS {
            wait = MIN_WAIT_MS;
        }
        warning!(name, "{end}; starting it again in {} s", wait / 1000);
        set_status(name, Status::Waiting(end));
        group.sleep_ms(wait);
        set_status(name, Status::Running);
        wait = (wait * 2).min(MAX_WAIT_MS);
    };
    match is_error {
        true => error!(name, "{end}"),
        false => note!(name, "{end}"),
    }
    set_status(name, Status::Ended(end));
}

/// Names of the programs on the microSD card, without the extension.
fn on_card() -> Result<Vec<String>, fat::Error> {
    let programs = all_on_card()?;
    Ok(programs.into_iter().map(|(name, _)| name).collect())
}

/// The programs on the microSD card. There is one for each name.
fn all_on_card() -> Result<Vec<(String, Kind)>, fat::Error> {
    let files = files()?;
    let is_used = |(name, kind): &&(String, Kind)| {
        *kind == Kind::Native
            || update::is_program_name(name)
                && !files.iter().any(|other| is_before(other, name, *kind))
                && (*kind != Kind::Project || projects::is_project(&path_of(name, *kind)))
    };
    Ok(files.iter().filter(is_used).cloned().collect())
}

/// Whether one has the same name as another, and is used instead.
fn is_before((other, other_kind): &(String, Kind), name: &str, kind: Kind) -> bool {
    *other_kind < kind && is_same(other, name)
}

/// Everything in the directory that can be a program.
fn files() -> Result<Vec<(String, Kind)>, fat::Error> {
    let entries = match fat::list(DIRECTORY) {
        Err(fat::Error::NotFound) => {
            warning!("programs", "there is no {DIRECTORY} directory");
            return Ok(Vec::new());
        }
        result => result?,
    };
    let programs = entries.iter().filter_map(|entry| {
        let (name, kind) = match entry.is_directory {
            true => (entry.name.as_str(), Kind::Project),
            false => split(&entry.name)?,
        };
        // Those starting with a dot are hidden: macOS creates them.
        (!name.starts_with('.')).then(|| (name.into(), kind))
    });
    Ok(programs.collect())
}
