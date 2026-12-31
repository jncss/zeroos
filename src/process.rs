//! User mode programs (EL0).
//!
//! A program runs inside a normal task. It only sees its own memory, and for everything
//! else it has to call the kernel with `svc` (see programs/src/abi.rs). If it does
//! anything it is not allowed to, only that program stops and the kernel goes on.

use crate::{
    abi, console, elf, fat, heap, irq,
    pins::Pin,
    println, sched, settings,
    socket::{self, Listener, Socket},
    space::{self, AddressSpace, USER},
    timer,
};
use alloc::{string::String, sync::Arc, vec, vec::Vec};
use core::{
    arch::asm,
    fmt::{self, Write},
    net::Ipv4Addr,
    sync::atomic::{
        AtomicUsize,
        Ordering::{Acquire, Release},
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
            Error::NotExecutable | Error::Memory(space::Error::BadAddress) => Self::NotExecutable,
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
            // Programs cannot write.
            | fat::Error::DifferentSize
            | fat::Error::NotWritten
            | fat::Error::NotWritable
            | fat::Error::BadName
            | fat::Error::Full => Self::Card,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::File(error) => return error.fmt(f),
            Error::NotExecutable => "it is not a valid ELF executable",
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
}

impl Exit {
    pub fn is_failure(&self) -> bool {
        !matches!(self, Exit::Code(0))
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

/// Program in memory, ready to run.
pub struct Process {
    space: AddressSpace,
    registers: Registers,
    arguments: String,
    handles: [Option<Handle>; abi::MAX_HANDLES],
}

/// What a program identifies with a number: the position in `Process::handles`.
enum Handle {
    File(fat::File),
    /// Content, in the format of `abi::OPEN_DIRECTORY`.
    Directory(Vec<u8>),
    /// Result of a program started by this one, as returned by `abi::WAIT`. `RUNNING` if it
    /// has not ended yet.
    Child(Arc<AtomicUsize>),
    Connection(Socket),
    Port(Listener),
    Pin(Pin),
}

const RUNNING: usize = usize::MAX;

impl Process {
    /// Loads a program from the microSD card.
    pub fn load(path: &str, arguments: String) -> Result<Self, Error> {
        let mut space = AddressSpace::new()?;
        let image = fat::read(path)?;
        let program = elf::parse(&image).ok_or(Error::NotExecutable)?;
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
            arguments,
            handles: [const { None }; abi::MAX_HANDLES],
        })
    }

    /// Runs it until it ends. Must be called from a task.
    pub fn run(mut self) -> Exit {
        // SAFETY: the kernel does not use it. It is cleared so that the program does not
        // find the value of a previous one.
        unsafe { asm!("msr tpidr_el0, xzr", options(nomem, nostack)) };
        let mut running = Running {
            registers: self.registers,
            arguments: &self.arguments,
            handles: &mut self.handles,
        };
        // SAFETY: `run_until_exit` does not replace the address space.
        unsafe { sched::with_space(&mut self.space, |space| running.run_until_exit(space)) }
    }
}

/// A `Process` without the address space, which is active while it runs.
struct Running<'a> {
    registers: Registers,
    arguments: &'a str,
    handles: &'a mut [Option<Handle>; abi::MAX_HANDLES],
}

impl Running<'_> {
    fn run_until_exit(&mut self, space: &mut AddressSpace) -> Exit {
        loop {
            // SAFETY: the address space of the program is active, and `pstate` is that of
            // EL0: the program cannot change it, except for the condition bits.
            unsafe { user_run(&mut self.registers) };
            irq::enable();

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
    }

    fn system_call(
        &mut self,
        space: &mut AddressSpace,
        number: usize,
        [a, b, c, d]: [usize; 4],
    ) -> Result<usize, abi::Error> {
        match number {
            abi::WRITE => {
                let mut buffer = [0; abi::MAX_WRITE];
                let text = &mut buffer[..b.min(abi::MAX_WRITE)];
                check(space.read(a, text))?;
                console::print(format_args!("{}", Text(text)));
                Ok(text.len())
            }
            abi::SLEEP_MS => {
                sched::sleep_ms(a.min(MAX_WAIT_MS) as u64);
                Ok(0)
            }
            abi::UPTIME_MS => Ok(timer::uptime_ms() as usize),
            abi::ARGUMENTS => {
                let text = self.arguments.as_bytes();
                check(space.write(a, &text[..b.min(text.len())]))?;
                Ok(text.len())
            }

            abi::ALLOCATE => space.allocate(a).map_err(|error| match error {
                space::Error::NoMemory | space::Error::TooMany => abi::Error::NoMemory,
                space::Error::BadAddress => abi::Error::Invalid,
            }),
            abi::FREE => check(space.free(a)),

            abi::OPEN_FILE => {
                let path = read_path(space, a, b)?;
                self.open(|_| Ok(Handle::File(fat::open(&path)?)))
            }
            abi::OPEN_DIRECTORY => {
                let path = read_path(space, a, b)?;
                self.open(|_| Ok(Handle::Directory(encode_directory(&fat::list(&path)?)?)))
            }
            abi::SIZE => match self.handle(a)? {
                Handle::File(file) => Ok(file.size),
                Handle::Directory(content) => Ok(content.len()),
                _ => Err(abi::Error::Invalid),
            },
            abi::READ => {
                let size = d.min(abi::MAX_READ);
                match self.handle(a)? {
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

            abi::START => {
                let path = read_path(space, a, b)?;
                let arguments = read_text(space, c, d)?;
                self.open(|_| Ok(Handle::Child(start(path, arguments)?)))
            }
            abi::WAIT => match self.handle(a)? {
                Handle::Child(result) => loop {
                    match result.load(Acquire) {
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
                check(port != 0)?;
                self.open(|_| {
                    let socket = Socket::open(Ipv4Addr::from_bits(address), port)?;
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

    /// Stores what `create` creates, with the ones there already are, and returns its number.
    fn open(
        &mut self,
        create: impl FnOnce(&[Option<Handle>]) -> Result<Handle, abi::Error>,
    ) -> Result<usize, abi::Error> {
        let number = self
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(abi::Error::TooMany)?;
        if heap::is_low() {
            return Err(abi::Error::NoMemory);
        }
        self.handles[number] = Some(create(self.handles)?);
        Ok(number)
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

/// Copies a path from the memory of the program, and checks that it can be used.
fn read_path(space: &AddressSpace, address: usize, size: usize) -> Result<String, abi::Error> {
    let path = read_text(space, address, size)?;
    match is_private(&path) {
        true => Err(abi::Error::Forbidden),
        false => Ok(path),
    }
}

/// Whether what is there could give away the password of the Wi-Fi network or the key of the
/// updates: programs can use the network.
fn is_private(path: &str) -> bool {
    /// It has the settings on trial and the log.
    const SYSTEM: &str = "system";
    fat::names(path).enumerate().any(|(depth, name)| {
        (depth == 0 && name == SYSTEM)
            // Computers keep there what has been deleted, for example.
            || name.starts_with('.')
            // Also the copies that some editors make, such as `settings.txt~`.
            || name.starts_with(settings::FILE)
            || name.starts_with(settings::OLD_FILE)
    })
}

/// Starts a program in its own task. Errors while loading it are seen here; the result
/// will be stored in the returned value.
fn start(path: String, arguments: String) -> Result<Arc<AtomicUsize>, Error> {
    let process = Process::load(&path, arguments)?;
    let result = Arc::new(AtomicUsize::new(RUNNING));
    let child_result = result.clone();
    let is_started = sched::spawn("program", move || {
        let exit = process.run();
        let result = match &exit {
            Exit::Code(code) => *code as u32 as usize,
            Exit::Fault(_) => {
                println!("program {path}: {exit}");
                abi::FAULTED
            }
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
fn encode_directory(entries: &[fat::Entry]) -> Result<Vec<u8>, fat::Error> {
    let size = entries.iter().map(|entry| 11 + entry.name.len()).sum();
    let mut content = Vec::new();
    content
        .try_reserve_exact(size)
        .map_err(|_| fat::Error::NoMemory)?;
    for entry in entries {
        content.extend_from_slice(&(entry.size as u64).to_le_bytes());
        content.push(entry.is_directory as u8);
        content.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        content.extend_from_slice(entry.name.as_bytes());
    }
    Ok(content)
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
