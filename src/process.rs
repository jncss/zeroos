//! User mode programs (EL0).
//!
//! A program runs inside a normal task. It only sees its own memory, and for everything
//! else it has to call the kernel with `svc` (see programs/src/abi.rs). If it does
//! anything it is not allowed to, only that program stops and the kernel goes on.

use crate::{
    abi, clock, console,
    data::{self, Edited, Folder},
    elf, fat, heap, i2c, irq,
    pins::Pin,
    programs::{self, Kind},
    pwm, random, sched,
    settings::{self, Permissions},
    socket::{self, Listener, Name, Socket, Source, Watch},
    space::{self, AddressSpace, USER},
    spi, timer, trial,
};
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::{
    arch::asm,
    fmt::{self, Write},
    net::Ipv4Addr,
    sync::atomic::{
        AtomicBool, AtomicUsize,
        Ordering::{AcqRel, Acquire, Release},
    },
};

/// It is not possible to sleep or wait longer than this at once: about 49 days.
const MAX_WAIT_MS: usize = u32::MAX as usize;

/// Processor state in EL0: EL0t mode in AArch64, with IRQs enabled. The other asynchronous
/// exceptions stay masked, as in the kernel.
const USER_PSTATE: u64 = 0x340;

// Exception classes (EC field of ESR_EL1).
const CLASS_UNKNOWN: u64 = 0x00;
const CLASS_WAIT: u64 = 0x01;
const CLASS_FLOATING_POINT: u64 = 0x07;
const CLASS_SYSTEM_CALL: u64 = 0x15;
const CLASS_SYSTEM_REGISTER: u64 = 0x18;
const CLASS_INSTRUCTION_ABORT: u64 = 0x20;
const CLASS_UNALIGNED_PC: u64 = 0x22;
const CLASS_DATA_ABORT: u64 = 0x24;
const CLASS_BREAKPOINT: u64 = 0x3C;

/// Registers of the program while it is not running. `user_run` and `user_exit` (`boot.s`)
/// depend on their order.
#[repr(C)]
#[derive(Default)]
struct Registers {
    general: [usize; 31],
    stack_pointer: usize,
    program_counter: usize,
    pstate: u64,
    /// Cause of the last exception.
    syndrome: u64,
    /// Address that caused it, if it is a memory access.
    fault_address: usize,
}

unsafe extern "C" {
    // Defined in boot.s.
    fn user_run(registers: *mut Registers);
}

pub enum Error {
    File(fat::Error),
    NotExecutable,
    /// It was built for this version of the system calls.
    OtherVersion(u32),
    /// It is in Lua, and what runs it is missing.
    NoInterpreter,
    /// It is in Lua, and its path cannot be told to the interpreter.
    BadPath,
    Memory(space::Error),
}

impl Error {
    /// Whether it makes sense to try again without changing anything on the card.
    pub fn is_temporary(&self) -> bool {
        use fat::Error::{Card, NoMemory};
        matches!(
            self,
            Error::File(Card(_) | NoMemory)
                | Error::Memory(space::Error::NoMemory | space::Error::TooMany)
        )
    }
}

impl From<fat::Error> for Error {
    fn from(error: fat::Error) -> Self {
        Error::File(error)
    }
}

impl From<space::Error> for Error {
    fn from(error: space::Error) -> Self {
        Error::Memory(error)
    }
}

impl From<Error> for abi::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::File(error) => error.into(),
            Error::BadPath => Self::Invalid,
            Error::NotExecutable
            | Error::OtherVersion(_)
            | Error::NoInterpreter
            | Error::Memory(space::Error::BadAddress) => Self::NotExecutable,
            Error::Memory(space::Error::NoMemory) => Self::NoMemory,
            Error::Memory(space::Error::TooMany) => Self::TooMany,
        }
    }
}

impl From<fat::Error> for abi::Error {
    fn from(error: fat::Error) -> Self {
        match error {
            fat::Error::NotFound => Self::NotFound,
            fat::Error::NotAFile => Self::NotAFile,
            fat::Error::NotADirectory => Self::NotADirectory,
            fat::Error::NoMemory => Self::NoMemory,
            fat::Error::Card(_)
            | fat::Error::NotMounted
            | fat::Error::NotFat32
            | fat::Error::Corrupt
            | fat::Error::DifferentSize
            | fat::Error::NotWritten
            | fat::Error::NotWritable => Self::Card,
            fat::Error::BadName | fat::Error::BeyondEnd => Self::Invalid,
            fat::Error::NotEmpty => Self::NotEmpty,
            fat::Error::Exists => Self::Exists,
            fat::Error::Full => Self::Full,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::File(error) => return error.fmt(f),
            Error::NotExecutable => "it is not a valid ELF executable",
            Error::NoInterpreter => {
                return write!(
                    f,
                    "{} is missing: it runs the programs in Lua",
                    programs::INTERPRETER
                );
            }
            Error::BadPath => "its path has spaces, or is too long with the arguments",
            Error::OtherVersion(version) => {
                let (advice, own) = match *version > abi::VERSION {
                    true => ("newer ZeroOS: update the kernel", abi::VERSION),
                    false => ("older ZeroOS: build it again", abi::OLDEST_VERSION),
                };
                return write!(
                    f,
                    "it was built for a {advice} (system calls {version}, and here {own})"
                );
            }
            Error::Memory(space::Error::BadAddress) => "it asks for addresses it cannot have",
            Error::Memory(space::Error::NoMemory) => "not enough memory",
            Error::Memory(space::Error::TooMany) => "too many programs running",
        })
    }
}

/// How a program ended.
pub enum Exit {
    Code(i32),
    Fault(Fault),
    /// Because of `Group::stop`.
    Stopped,
}

impl Exit {
    pub fn is_failure(&self) -> bool {
        !matches!(self, Exit::Code(0) | Exit::Stopped)
    }
}

/// Error that stopped a program.
pub struct Fault {
    syndrome: u64,
    address: usize,
    program_counter: usize,
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Exit::Code(code) => write!(f, "ended with code {code}"),
            Exit::Fault(fault) => write!(f, "stopped, {fault}"),
            Exit::Stopped => f.write_str("stopped, as requested"),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let address = self.address;
        let class = exception_class(self.syndrome);
        match class {
            CLASS_UNKNOWN | CLASS_WAIT | CLASS_SYSTEM_REGISTER => {
                write!(f, "instruction unknown or reserved to the kernel")
            }
            CLASS_FLOATING_POINT => write!(f, "floating-point registers cannot be used"),
            CLASS_INSTRUCTION_ABORT => write!(f, "execution not allowed at {address:#x}"),
            CLASS_UNALIGNED_PC => write!(f, "jump to a misaligned address"),
            CLASS_DATA_ABORT if AddressSpace::is_stack_guard(address) => {
                write!(f, "stack overflow")
            }
            CLASS_DATA_ABORT => {
                let is_write = self.syndrome & 1 << 6 != 0;
                let action = if is_write { "write" } else { "read" };
                write!(f, "{action} not allowed at {address:#x}")
            }
            CLASS_BREAKPOINT => write!(f, "brk instruction"),
            _ => write!(f, "exception of class {class:#04x}"),
        }?;
        write!(f, " (instruction at {:#x})", self.program_counter)
    }
}

fn exception_class(syndrome: u64) -> u64 {
    syndrome >> 26 & 0x3F
}

/// A program started by the kernel and all the ones that come from it, which stop together.
pub struct Group {
    is_stopping: AtomicBool,
    running: AtomicUsize,
    memory: AtomicUsize,
}

impl Group {
    pub const fn new() -> Self {
        Self {
            is_stopping: AtomicBool::new(false),
            running: AtomicUsize::new(0),
            memory: AtomicUsize::new(0),
        }
    }

    /// Asks all its programs to end, whatever they are doing. There is no way back.
    pub fn stop(&self) {
        self.is_stopping.store(true, Release);
    }

    pub fn is_stopping(&self) -> bool {
        self.is_stopping.load(Acquire)
    }

    /// How many programs it has now.
    pub fn running(&self) -> usize {
        self.running.load(Acquire)
    }

    /// Bytes that all of them take up.
    pub fn memory(&self) -> usize {
        self.memory.load(Acquire)
    }

    /// `sched::TaskInfo::program` of its tasks.
    pub fn mark(&self) -> usize {
        &raw const self.is_stopping as usize
    }

    /// Sleeps, unless it has to stop.
    pub fn sleep_ms(&self, ms: u64) {
        /// How long it can take to notice it.
        const CHECK_MS: u64 = 100;
        let end = timer::now() + timer::from_ms(ms);
        loop {
            sched::sleep_until(end.min(timer::now() + timer::from_ms(CHECK_MS)));
            if self.is_stopping() || timer::now() >= end {
                break;
            }
        }
    }
}

/// Counts a program in its group until it is dropped.
struct Member(Arc<Group>);

impl Member {
    fn new(group: &Arc<Group>) -> Self {
        group.running.fetch_add(1, Release);
        Self(group.clone())
    }
}

impl Drop for Member {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Release);
    }
}

/// Program in memory, ready to run.
pub struct Process {
    space: AddressSpace,
    registers: Registers,
    /// That of its file, without the extension.
    name: String,
    arguments: String,
    folder: Folder,
    permissions: Permissions,
    /// `abi::MAX_HANDLES` at most.
    handles: Vec<Option<Handle>>,
    /// The last one, as fields are dropped in order: when it is no longer counted, its ports and
    /// pins are already free.
    member: Member,
}

/// What a program identifies with a number: the position in `Process::handles`.
enum Handle {
    File(fat::File),
    Edited(Edited),
    /// Content, in the format of `abi::OPEN_DIRECTORY`.
    Directory(Vec<u8>),
    /// Result of a program started by this one, as returned by `abi::WAIT`. `RUNNING` if it
    /// has not ended yet.
    Child(Arc<AtomicUsize>),
    Connection(Socket),
    Port(Listener),
    /// It is only kept so that it is dropped with the program.
    Name(#[expect(dead_code)] Name),
    Pin(Pin),
    I2c(i2c::Device),
    Spi(spi::Device),
    Pwm(pwm::Channel),
}

const RUNNING: usize = usize::MAX;

/// Reads a program, or tells why this kernel could not run it.
pub fn check_image(image: &[u8]) -> Result<elf::Program<'_>, Error> {
    let program = elf::parse(image).ok_or(Error::NotExecutable)?;
    let version = program.version(&abi::NOTE_OWNER, abi::NOTE_TYPE);
    let version = version.unwrap_or(abi::UNMARKED_VERSION);
    match (abi::OLDEST_VERSION..=abi::VERSION).contains(&version) {
        true => Ok(program),
        false => Err(Error::OtherVersion(version)),
    }
}

impl Process {
    /// Loads a program from the microSD card. `parent` is the directory of the program that
    /// starts it, if there is one, and what it can use: it cannot give any more to others.
    ///
    /// If it is in Lua, what runs is the interpreter, but everything else is as if it was the program itself: its
    /// name, its directory and what it can use. Before the arguments, it finds the path of the program.
    pub fn load(
        path: &str,
        arguments: String,
        group: &Arc<Group>,
        parent: Option<(&Folder, Permissions)>,
    ) -> Result<Self, Error> {
        let member = Member::new(group);
        let permissions = permissions(path, parent.map(|(_, permissions)| permissions))?;
        let parent = parent.map(|(folder, _)| folder);
        let mut space = AddressSpace::new()?;
        let (image, arguments) = match is_script(path) {
            true => (read_interpreter()?, script_arguments(path, &arguments)?),
            false => (fat::read(path)?, arguments),
        };
        let program = check_image(&image)?;
        for segment in program.segments() {
            let segment = segment.ok_or(Error::NotExecutable)?;
            space.load(segment.start, segment.size, segment.data, segment.access)?;
        }
        Ok(Self {
            space,
            registers: Registers {
                stack_pointer: USER.end,
                program_counter: program.entry,
                pstate: USER_PSTATE,
                ..Default::default()
            },
            name: name_of(path).into(),
            arguments,
            folder: Folder::new(path, parent, !permissions.files),
            permissions,
            handles: Vec::new(),
            member,
        })
    }

    /// Runs it until it ends. Must be called from a task.
    pub fn run(mut self) -> Exit {
        // SAFETY: the kernel does not use it. It is cleared so that the program does not
        // find the value of a previous one.
        unsafe { asm!("msr tpidr_el0, xzr", options(nomem, nostack)) };
        let group = &self.member.0;
        let mut running = Running {
            registers: self.registers,
            name: &self.name,
            arguments: &self.arguments,
            folder: &self.folder,
            permissions: self.permissions,
            handles: &mut self.handles,
            group,
        };
        // SAFETY: `run_until_exit` does not replace the address space.
        unsafe {
            sched::with_space(&mut self.space, &group.is_stopping, |space| {
                group.memory.fetch_add(space.size(), AcqRel);
                let exit = running.run_until_exit(space);
                group.memory.fetch_sub(space.size(), AcqRel);
                exit
            })
        }
    }
}

/// A `Process` without the address space, which is active while it runs.
struct Running<'a> {
    registers: Registers,
    name: &'a str,
    arguments: &'a str,
    folder: &'a Folder,
    permissions: Permissions,
    handles: &'a mut Vec<Option<Handle>>,
    group: &'a Arc<Group>,
}

impl Running<'_> {
    fn run_until_exit(&mut self, space: &mut AddressSpace) -> Exit {
        // It can only stop here, never in the middle of a call.
        while !self.group.is_stopping() {
            // SAFETY: the address space of the program is active, and `pstate` is that of
            // EL0: the program cannot change it, except for the condition bits.
            unsafe { user_run(&mut self.registers) };
            irq::enable();
            if self.group.is_stopping() {
                break; // it may not have ended with a call or an error
            }

            let registers = &self.registers;
            if exception_class(registers.syndrome) != CLASS_SYSTEM_CALL {
                return Exit::Fault(Fault {
                    syndrome: registers.syndrome,
                    address: registers.fault_address,
                    program_counter: registers.program_counter,
                });
            }
            let [a, b, c, d, ..] = registers.general;
            let number = registers.general[8];
            if number == abi::EXIT {
                return Exit::Code(a as i32);
            }
            let result = self.system_call(space, number, [a, b, c, d]);
            self.registers.general[0] = abi::Error::encode(result);
        }
        Exit::Stopped
    }

    /// Runs something that may change how much memory the program has, and takes note of it.
    fn change_memory<R>(
        &self,
        space: &mut AddressSpace,
        change: impl FnOnce(&mut AddressSpace) -> R,
    ) -> R {
        let before = space.size();
        let result = change(space);
        let memory = &self.group.memory;
        memory.fetch_add(space.size().wrapping_sub(before), AcqRel);
        result
    }

    fn system_call(
        &mut self,
        space: &mut AddressSpace,
        number: usize,
        [a, b, c, d]: [usize; 4],
    ) -> Result<usize, abi::Error> {
        let is_allowed = match number {
            abi::ADDRESS | abi::RESOLVE | abi::CONNECT | abi::LISTEN | abi::ADD_NAME => {
                self.permissions.network
            }
            abi::OPEN_PIN | abi::OPEN_PWM | abi::OPEN_I2C | abi::OPEN_SPI => self.permissions.pins,
            // For files, see `Folder`. The others need the number of something already open.
            _ => true,
        };
        if !is_allowed {
            return Err(abi::Error::Forbidden);
        }
        match number {
            abi::WRITE => {
                let mut buffer = [0; abi::MAX_WRITE];
                let text = &mut buffer[..b.min(abi::MAX_WRITE)];
                check(space.read(a, text))?;
                console::print_program(self.name, format_args!("{}", Text(text)));
                Ok(text.len())
            }
            abi::SLEEP_MS => {
                self.group.sleep_ms(a.min(MAX_WAIT_MS) as u64);
                Ok(0)
            }
            abi::UPTIME_MS => Ok(timer::uptime_ms() as usize),
            abi::ARGUMENTS => {
                let text = self.arguments.as_bytes();
                check(space.write(a, &text[..b.min(text.len())]))?;
                Ok(text.len())
            }

            abi::ALLOCATE => self.change_memory(space, |space| {
                space.allocate(a).map_err(|error| match error {
                    space::Error::NoMemory | space::Error::TooMany => abi::Error::NoMemory,
                    space::Error::BadAddress => abi::Error::Invalid,
                })
            }),
            abi::FREE => self.change_memory(space, |space| check(space.free(a))),

            abi::OPEN_FILE => {
                let path = self.folder.to_read(&read_text(space, a, b)?)?;
                self.open(|_| Ok(Handle::File(fat::open(&path)?)))
            }
            abi::OPEN_DIRECTORY => {
                let path = read_text(space, a, b)?;
                let (folder, has_dates) = (self.folder, c == 1);
                self.open(|_| {
                    let entries = folder.list(&path)?;
                    Ok(Handle::Directory(encode_directory(&entries, has_dates)?))
                })
            }
            abi::SIZE => match self.handle(a)? {
                Handle::File(file) => Ok(file.size),
                Handle::Edited(edited) => Ok(edited.file.size()?),
                Handle::Directory(content) => Ok(content.len()),
                _ => Err(abi::Error::Invalid),
            },
            abi::READ => {
                let size = d.min(abi::MAX_READ);
                match self.handle(a)? {
                    Handle::Edited(edited) => {
                        let data = edited.file.read(b, size)?;
                        check(space.write(c, &data))?;
                        Ok(data.len())
                    }
                    Handle::File(file) => {
                        let data = file.read(b, size)?;
                        check(space.write(c, &data))?;
                        Ok(data.len())
                    }
                    Handle::Directory(content) => {
                        let rest = &content[b.min(content.len())..];
                        let data = &rest[..size.min(rest.len())];
                        check(space.write(c, data))?;
                        Ok(data.len())
                    }
                    _ => Err(abi::Error::Invalid),
                }
            }

            abi::WRITE_FILE | abi::APPEND_FILE => {
                let path = read_text(space, a, b)?;
                let content = read_content(space, c, d)?;
                match number {
                    abi::WRITE_FILE => self.folder.write(&path, &content)?,
                    _ => self.folder.append(&path, &content)?,
                }
                Ok(0)
            }
            abi::REMOVE_FILE => {
                self.folder.remove(&read_text(space, a, b)?)?;
                Ok(0)
            }

            abi::EDIT_FILE => {
                let (folder, path) = (self.folder, read_text(space, a, b)?);
                self.open(|_| Ok(Handle::Edited(folder.edit(&path)?)))
            }
            abi::WRITE_AT => {
                let edited = self.edited(a)?;
                let content = read_content(space, c, d)?;
                edited.write(self.folder, b, &content)?;
                Ok(0)
            }
            abi::SET_SIZE => {
                self.edited(a)?.set_size(self.folder, b)?;
                Ok(0)
            }
            abi::LOCK_FILE => self.lock_file(a, b, c.min(MAX_WAIT_MS) as u64),

            abi::RENAME => {
                let (from, to) = (read_text(space, a, b)?, read_text(space, c, d)?);
                self.folder.rename(&from, &to)?;
                Ok(0)
            }
            abi::CREATE_DIRECTORY => {
                let is_new = self.folder.create_directory(&read_text(space, a, b)?)?;
                Ok(is_new.into())
            }
            abi::REMOVE_DIRECTORY => {
                self.folder.remove_directory(&read_text(space, a, b)?)?;
                Ok(0)
            }
            abi::FILE_INFO => {
                let entry = self.folder.info(&read_text(space, a, b)?)?;
                let all = [entry.size as u64, date(&entry), entry.is_directory.into()];
                check(space.write(c, all.map(u64::to_le_bytes).as_flattened()))
            }
            abi::CARD_SPACE => match a {
                0 => Ok(data::free_space()? as usize),
                1 => Ok(data::card_size()? as usize),
                _ => Err(abi::Error::Invalid),
            },

            abi::START => {
                let path = self.folder.to_read(&read_text(space, a, b)?)?;
                let arguments = read_text(space, c, d)?;
                let (group, parent) = (self.group, (self.folder, self.permissions));
                self.open(|_| Ok(Handle::Child(start(path, arguments, group, parent)?)))
            }
            abi::WAIT => match self.handle(a)? {
                Handle::Child(result) => loop {
                    match result.load(Acquire) {
                        RUNNING if self.group.is_stopping() => return Err(abi::Error::Timeout),
                        RUNNING => sched::sleep_ms(1), // until the next tick
                        result => return Ok(result),
                    }
                },
                _ => Err(abi::Error::Invalid),
            },
            abi::CLOSE => {
                let handle = self.handles.get_mut(a).and_then(Option::take);
                check(handle.is_some())
            }

            abi::ADDRESS => {
                let address = socket::address(a.min(MAX_WAIT_MS) as u64)?;
                Ok(address.to_bits() as usize)
            }
            abi::RESOLVE => {
                let address = socket::resolve(read_text(space, a, b)?)?;
                Ok(address.to_bits() as usize)
            }
            abi::CONNECT => {
                let address = u32::try_from(a).map_err(|_| abi::Error::Invalid)?;
                let port = u16::try_from(b).map_err(|_| abi::Error::Invalid)?;
                check(port != 0 && c <= 1)?;
                let open = if c == 1 { Socket::start } else { Socket::open };
                self.open(|_| {
                    let socket = open(Ipv4Addr::from_bits(address), port)?;
                    Ok(Handle::Connection(socket))
                })
            }
            abi::SEND => {
                let connection = self.connection(a)?;
                let mut data = vec![0; c.min(abi::MAX_READ)];
                check(space.read(b, &mut data))?;
                connection.send(&data)
            }
            abi::RECEIVE => {
                let limit_ms = d.min(MAX_WAIT_MS) as u64;
                let data = self
                    .connection(a)?
                    .receive(c.min(abi::MAX_READ), limit_ms)?;
                check(space.write(b, &data))?;
                Ok(data.len())
            }

            abi::LISTEN => {
                let port = u16::try_from(a).map_err(|_| abi::Error::Invalid)?;
                self.open(|_| Ok(Handle::Port(Listener::open(port)?)))
            }
            abi::ACCEPT => self.open(|handles| match handles.get(a) {
                Some(Some(Handle::Port(listener))) => {
                    let limit_ms = b.min(MAX_WAIT_MS) as u64;
                    Ok(Handle::Connection(listener.accept(limit_ms)?))
                }
                _ => Err(abi::Error::Invalid),
            }),
            abi::REMOTE => {
                let (address, port) = self.connection(a)?.remote()?;
                Ok(usize::from(port) << 32 | address.to_bits() as usize)
            }
            abi::ADD_NAME => {
                let name = read_text(space, a, b)?;
                self.open(|_| Ok(Handle::Name(Name::open(&name)?)))
            }
            abi::WAIT_ANY => self.wait_any(space, a, b, c.min(MAX_WAIT_MS) as u64),

            abi::TIME => {
                let limit_ms = a.min(MAX_WAIT_MS) as u64;
                Ok(socket::wait(limit_ms, || clock::now_ms().map(Ok))? as usize)
            }
            abi::LOCAL_TIME => {
                let time = u32::try_from(a).map_err(|_| abi::Error::Invalid)?;
                Ok(clock::to_local(time.into()) as usize)
            }
            abi::RANDOM => {
                check(b <= abi::MAX_RANDOM)?;
                let bytes = random::bytes::<{ abi::MAX_RANDOM }>().ok_or(abi::Error::Timeout)?;
                check(space.write(a, &bytes[..b]))
            }

            abi::OPEN_I2C => self.open(|_| Ok(Handle::I2c(i2c::Device::open(a, b)?))),
            abi::TRANSFER_I2C => {
                let Handle::I2c(device) = self.handle(a)? else {
                    return Err(abi::Error::Invalid);
                };
                check(c.max(d) <= abi::MAX_TRANSFER)?;
                let mut data = vec![0; c];
                check(space.read(b, &mut data))?;
                let answer = device.transfer(&data, d)?;
                check(space.write(b, &answer))
            }

            abi::OPEN_SPI => self.open(|_| Ok(Handle::Spi(spi::Device::open(a, b, c)?))),
            abi::TRANSFER_SPI => {
                let Handle::Spi(device) = self.handle(a)? else {
                    return Err(abi::Error::Invalid);
                };
                check((1..=abi::MAX_TRANSFER).contains(&c))?;
                let mut data = vec![0; c];
                check(space.read(b, &mut data))?;
                device.transfer(&mut data)?;
                check(space.write(b, &data))
            }

            abi::OPEN_PWM => self.open(|_| Ok(Handle::Pwm(pwm::Channel::open(a, b)?))),
            abi::WRITE_PWM => {
                let Handle::Pwm(channel) = self.handle(a)? else {
                    return Err(abi::Error::Invalid);
                };
                channel.set(b, c)?;
                Ok(0)
            }

            abi::OPEN_PIN => self.open(|_| Ok(Handle::Pin(Pin::open(a, b)?))),
            abi::READ_PIN => Ok(self.pin(a)?.level().into()),
            abi::WRITE_PIN => {
                check(b <= 1)?;
                self.pin(a)?.set_level(b == 1)?;
                Ok(0)
            }
            _ => Err(abi::Error::Invalid),
        }
    }

    fn handle(&self, number: usize) -> Result<&Handle, abi::Error> {
        self.handles
            .get(number)
            .and_then(Option::as_ref)
            .ok_or(abi::Error::Invalid)
    }

    fn edited(&self, number: usize) -> Result<&Edited, abi::Error> {
        match self.handle(number)? {
            Handle::Edited(edited) => Ok(edited),
            _ => Err(abi::Error::Invalid),
        }
    }

    /// `abi::LOCK_FILE`.
    fn lock_file(&self, number: usize, mode: usize, limit_ms: u64) -> Result<usize, abi::Error> {
        let file = &self.edited(number)?.file;
        let access = match mode {
            abi::LOCK_NONE => {
                file.release();
                return Ok(0);
            }
            abi::LOCK_READ => fat::Access::Read,
            abi::LOCK_WRITE => fat::Access::Write,
            _ => return Err(abi::Error::Invalid),
        };
        let deadline = timer::uptime_ms() + limit_ms;
        while !file.take(access)?.ok_or(abi::Error::Invalid)? {
            if self.group.is_stopping() || timer::uptime_ms() >= deadline {
                file.release();
                return Err(abi::Error::Timeout);
            }
            sched::sleep_ms(1); // until the next tick
        }
        Ok(0)
    }

    fn connection(&self, number: usize) -> Result<&Socket, abi::Error> {
        match self.handle(number)? {
            Handle::Connection(socket) => Ok(socket),
            _ => Err(abi::Error::Invalid),
        }
    }

    fn pin(&self, number: usize) -> Result<&Pin, abi::Error> {
        match self.handle(number)? {
            Handle::Pin(pin) => Ok(pin),
            _ => Err(abi::Error::Invalid),
        }
    }

    /// `abi::WAIT_ANY`, with a list of `count`.
    fn wait_any(
        &self,
        space: &mut AddressSpace,
        address: usize,
        count: usize,
        limit_ms: u64,
    ) -> Result<usize, abi::Error> {
        const EVENTS: u32 = abi::CAN_RECEIVE | abi::CAN_SEND;
        check(count <= abi::MAX_HANDLES)?;
        let mut list = [0; 4 * abi::MAX_HANDLES];
        let list = &mut list[..4 * count];
        check(space.read(address, list))?;
        let (items, _) = list.as_chunks_mut();
        let watches = items.iter().map(|item| {
            let item = u32::from_le_bytes(*item);
            let source = match self.handle((item & !EVENTS) as usize)? {
                Handle::Port(listener) => Source::Port(listener),
                Handle::Connection(socket) => Source::Connection(socket),
                _ => return Err(abi::Error::Invalid),
            };
            Ok(Watch {
                source,
                receive: item & abi::CAN_RECEIVE != 0,
                send: item & abi::CAN_SEND != 0,
            })
        });
        let mut watches = watches.collect::<Result<Vec<_>, _>>()?;
        let ready = socket::wait_any(&mut watches, limit_ms);
        for (item, watch) in items.iter_mut().zip(&watches) {
            let mut value = u32::from_le_bytes(*item) & !EVENTS;
            value |= if watch.receive { abi::CAN_RECEIVE } else { 0 };
            value |= if watch.send { abi::CAN_SEND } else { 0 };
            *item = value.to_le_bytes();
        }
        check(space.write(address, list))?;
        Ok(ready)
    }

    /// Stores what `create` creates, with the ones there already are, and returns its number.
    fn open(
        &mut self,
        create: impl FnOnce(&[Option<Handle>]) -> Result<Handle, abi::Error>,
    ) -> Result<usize, abi::Error> {
        let free = self.handles.iter().position(Option::is_none);
        let number = free.unwrap_or(self.handles.len());
        if number == abi::MAX_HANDLES {
            return Err(abi::Error::TooMany);
        }
        if heap::is_low() {
            return Err(abi::Error::NoMemory);
        }
        let handle = Some(create(self.handles)?);
        match self.handles.get_mut(number) {
            Some(place) => *place = handle,
            None => self.handles.push(handle),
        }
        Ok(number)
    }
}

/// What a program can use, when another one that can use `parent` starts it, or the kernel itself.
fn permissions(path: &str, parent: Option<Permissions>) -> Result<Permissions, Error> {
    let parent = parent.unwrap_or(Permissions::ALL);
    // Those that other programs have saved have no name in the settings.
    let Some(name) = programs::name_of(path) else {
        return Ok(parent);
    };
    match trial::settings() {
        Ok(file) => Ok(settings::permissions(&file, name).and(parent)),
        Err(fat::Error::NotFound) => Ok(parent),
        // It could be one of those that cannot use everything.
        Err(error) => Err(error.into()),
    }
}

/// Result of a call that can only go well or have some wrong argument.
fn check(is_valid: bool) -> Result<usize, abi::Error> {
    is_valid.then_some(0).ok_or(abi::Error::Invalid)
}

/// Copies a text from the memory of the program.
fn read_text(space: &AddressSpace, address: usize, size: usize) -> Result<String, abi::Error> {
    check(size <= abi::MAX_TEXT)?;
    let mut text = vec![0; size];
    check(space.read(address, &mut text))?;
    String::from_utf8(text).map_err(|_| abi::Error::Invalid)
}

/// Copies what a program wants to save.
fn read_content(space: &AddressSpace, address: usize, size: usize) -> Result<Vec<u8>, abi::Error> {
    check(size <= abi::MAX_SAVE)?;
    let mut content = Vec::new();
    if heap::is_low() || content.try_reserve_exact(size).is_err() {
        return Err(abi::Error::NoMemory);
    }
    content.resize(size, 0);
    check(space.read(address, &mut content))?;
    Ok(content)
}

/// Whether a file is a program in Lua.
pub fn is_script(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    programs::split(file).is_some_and(|(_, kind)| kind == Kind::Lua)
}

fn read_interpreter() -> Result<Vec<u8>, Error> {
    fat::read(programs::INTERPRETER).map_err(|error| match error {
        fat::Error::NotFound => Error::NoInterpreter,
        error => error.into(),
    })
}

/// What the interpreter gets for a program, which must be there.
fn script_arguments(path: &str, arguments: &str) -> Result<String, Error> {
    if fat::info(path)?.is_directory {
        return Err(fat::Error::NotAFile.into());
    }
    let path = format!("/{}", path.trim_start_matches('/'));
    let text = match arguments {
        "" => path.clone(),
        arguments => format!("{path} {arguments}"),
    };
    let is_valid = !path.contains(char::is_whitespace) && text.len() <= abi::MAX_TEXT;
    is_valid.then_some(text).ok_or(Error::BadPath)
}

/// Name of a program from the path of its file, which can be anywhere.
fn name_of(path: &str) -> &str {
    if let Some(name) = programs::name_of(path) {
        return name;
    }
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(name, _)| name)
}

/// Starts a program in its own task. Errors while loading it are seen here; the result
/// will be stored in the returned value.
fn start(
    path: String,
    arguments: String,
    group: &Arc<Group>,
    parent: (&Folder, Permissions),
) -> Result<Arc<AtomicUsize>, Error> {
    let process = Process::load(&path, arguments, group, Some(parent))?;
    let result = Arc::new(AtomicUsize::new(RUNNING));
    let child_result = result.clone();
    let is_started = sched::spawn("program", move || {
        let exit = process.run();
        let result = match &exit {
            Exit::Code(code) => *code as u32 as usize,
            Exit::Fault(_) => {
                error!(name_of(&path), "{exit}");
                abi::FAULTED
            }
            Exit::Stopped => abi::FAULTED,
        };
        child_result.store(result, Release);
    });
    if is_started {
        Ok(result)
    } else {
        Err(space::Error::NoMemory.into())
    }
}

/// Converts the content of a directory to the format of `abi::OPEN_DIRECTORY`.
fn encode_directory(entries: &[fat::Entry], has_dates: bool) -> Result<Vec<u8>, fat::Error> {
    let header = if has_dates { 19 } else { 11 };
    let size = entries.iter().map(|entry| header + entry.name.len()).sum();
    let mut content = Vec::new();
    content
        .try_reserve_exact(size)
        .map_err(|_| fat::Error::NoMemory)?;
    for entry in entries {
        content.extend_from_slice(&(entry.size as u64).to_le_bytes());
        content.push(entry.is_directory as u8);
        content.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        if has_dates {
            content.extend_from_slice(&date(entry).to_le_bytes());
        }
        content.extend_from_slice(entry.name.as_bytes());
    }
    Ok(content)
}

/// The date of a file as `abi::OPEN_DIRECTORY` gives it.
fn date(entry: &fat::Entry) -> u64 {
    let date = entry.date.as_ref();
    date.map_or(0, |date| clock::from_local(date.seconds()))
}

/// Bytes from a program, which should be UTF-8 but may not be.
struct Text<'a>(&'a [u8]);

impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for chunk in self.0.utf8_chunks() {
            f.write_str(chunk.valid())?;
            if !chunk.invalid().is_empty() {
                f.write_char('?')?;
            }
        }
        Ok(())
    }
}
