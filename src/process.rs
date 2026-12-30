//! Programes en mode usuari (EL0).
//!
//! Un programa s'executa dins d'una tasca normal. Només veu la seva memòria, i per a
//! tota la resta ha de cridar el kernel amb `svc` (vegeu programs/src/abi.rs). Si fa
//! res que no pot fer, s'atura ell sol i el kernel continua.

use crate::{
    abi, console, elf, fat, heap, irq, println, sched,
    space::{self, AddressSpace, USER},
    timer,
};
use alloc::{string::String, sync::Arc, vec, vec::Vec};
use core::{
    arch::asm,
    fmt::{self, Write},
    sync::atomic::{
        AtomicUsize,
        Ordering::{Acquire, Release},
    },
};

/// Més que això no es pot dormir d'una vegada: uns 49 dies.
const MAX_SLEEP_MS: usize = u32::MAX as usize;

/// Estat del processador a EL0: mode EL0t en AArch64, amb les IRQ activades. La
/// resta d'excepcions asíncrones queden emmascarades, com al kernel.
const USER_PSTATE: u64 = 0x340;

// Classes d'excepció (camp EC d'ESR_EL1).
const CLASS_UNKNOWN: u64 = 0x00;
const CLASS_WAIT: u64 = 0x01;
const CLASS_FLOATING_POINT: u64 = 0x07;
const CLASS_SYSTEM_CALL: u64 = 0x15;
const CLASS_SYSTEM_REGISTER: u64 = 0x18;
const CLASS_INSTRUCTION_ABORT: u64 = 0x20;
const CLASS_UNALIGNED_PC: u64 = 0x22;
const CLASS_DATA_ABORT: u64 = 0x24;
const CLASS_BREAKPOINT: u64 = 0x3C;

/// Registres del programa mentre no s'executa. `user_run` i `user_exit` (`boot.s`)
/// en depenen de l'ordre.
#[repr(C)]
#[derive(Default)]
struct Registers {
    general: [usize; 31],
    stack_pointer: usize,
    program_counter: usize,
    pstate: u64,
    /// Causa de l'última excepció.
    syndrome: u64,
    /// Adreça que l'ha provocada, si és un accés a memòria.
    fault_address: usize,
}

unsafe extern "C" {
    // Definida a boot.s.
    fn user_run(registers: *mut Registers);
}

pub enum Error {
    File(fat::Error),
    NotExecutable,
    Memory(space::Error),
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
            | fat::Error::Corrupt => Self::Card,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::File(error) => return error.fmt(f),
            Error::NotExecutable => "no es un executable ELF valid",
            Error::Memory(space::Error::BadAddress) => "demana unes adreces que no pot tenir",
            Error::Memory(space::Error::NoMemory) => "no hi ha prou memoria",
            Error::Memory(space::Error::TooMany) => "hi ha massa programes en marxa",
        })
    }
}

/// Com ha acabat un programa.
pub enum Exit {
    Code(i32),
    Fault(Fault),
}

/// Error que ha aturat un programa.
pub struct Fault {
    syndrome: u64,
    address: usize,
    program_counter: usize,
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Exit::Code(code) => write!(f, "acabat amb el codi {code}"),
            Exit::Fault(fault) => write!(f, "aturat, {fault}"),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let address = self.address;
        let class = exception_class(self.syndrome);
        match class {
            CLASS_UNKNOWN | CLASS_WAIT | CLASS_SYSTEM_REGISTER => {
                write!(f, "instruccio desconeguda o reservada al kernel")
            }
            CLASS_FLOATING_POINT => write!(f, "els registres de coma flotant no es poden usar"),
            CLASS_INSTRUCTION_ABORT => write!(f, "execucio no permesa a {address:#x}"),
            CLASS_UNALIGNED_PC => write!(f, "salt a una adreca mal alineada"),
            CLASS_DATA_ABORT if AddressSpace::is_stack_guard(address) => {
                write!(f, "desbordament de pila")
            }
            CLASS_DATA_ABORT => {
                let is_write = self.syndrome & 1 << 6 != 0;
                let action = if is_write { "escriptura" } else { "lectura" };
                write!(f, "{action} no permesa a {address:#x}")
            }
            CLASS_BREAKPOINT => write!(f, "instruccio brk"),
            _ => write!(f, "excepcio de classe {class:#04x}"),
        }?;
        write!(f, " (instruccio a {:#x})", self.program_counter)
    }
}

fn exception_class(syndrome: u64) -> u64 {
    syndrome >> 26 & 0x3F
}

/// Programa a la memòria, a punt per executar-se.
pub struct Process {
    space: AddressSpace,
    registers: Registers,
    arguments: String,
    handles: [Option<Handle>; abi::MAX_HANDLES],
}

/// El que un programa identifica amb un número: la posició a `Process::handles`.
enum Handle {
    File(fat::File),
    /// Contingut, en el format d'`abi::OPEN_DIRECTORY`.
    Directory(Vec<u8>),
    /// Resultat d'un programa que ha engegat aquest, com el retorna `abi::WAIT`.
    /// `RUNNING` si encara no ha acabat.
    Child(Arc<AtomicUsize>),
}

const RUNNING: usize = usize::MAX;

impl Process {
    /// Carrega un programa de la microSD.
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

    /// L'executa fins que acaba. S'ha de cridar des d'una tasca.
    pub fn run(mut self) -> Exit {
        // SAFETY: el kernel no el fa servir. Es posa a zero perquè el programa no hi
        // trobi el valor d'un d'anterior.
        unsafe { asm!("msr tpidr_el0, xzr", options(nomem, nostack)) };
        let mut running = Running {
            registers: self.registers,
            arguments: &self.arguments,
            handles: &mut self.handles,
        };
        // SAFETY: `run_until_exit` no substitueix l'espai d'adreces.
        unsafe { sched::with_space(&mut self.space, |space| running.run_until_exit(space)) }
    }
}

/// Un `Process` sense l'espai d'adreces, que és actiu mentre s'executa.
struct Running<'a> {
    registers: Registers,
    arguments: &'a str,
    handles: &'a mut [Option<Handle>; abi::MAX_HANDLES],
}

impl Running<'_> {
    fn run_until_exit(&mut self, space: &mut AddressSpace) -> Exit {
        loop {
            // SAFETY: l'espai d'adreces del programa està actiu, i `pstate` és d'EL0: el
            // programa no el pot canviar, tret dels bits de condició.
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
                sched::sleep_ms(a.min(MAX_SLEEP_MS) as u64);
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
                let path = read_text(space, a, b)?;
                self.open(|| Ok(Handle::File(fat::open(&path)?)))
            }
            abi::OPEN_DIRECTORY => {
                let path = read_text(space, a, b)?;
                self.open(|| Ok(Handle::Directory(encode_directory(&fat::list(&path)?)?)))
            }
            abi::SIZE => match self.handle(a)? {
                Handle::File(file) => Ok(file.size),
                Handle::Directory(content) => Ok(content.len()),
                Handle::Child(_) => Err(abi::Error::Invalid),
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
                    Handle::Child(_) => Err(abi::Error::Invalid),
                }
            }

            abi::START => {
                let path = read_text(space, a, b)?;
                let arguments = read_text(space, c, d)?;
                self.open(|| Ok(Handle::Child(start(path, arguments)?)))
            }
            abi::WAIT => match self.handle(a)? {
                Handle::Child(result) => loop {
                    match result.load(Acquire) {
                        RUNNING => sched::sleep_ms(1), // fins al tick següent
                        result => return Ok(result),
                    }
                },
                _ => Err(abi::Error::Invalid),
            },
            abi::CLOSE => {
                let handle = self.handles.get_mut(a).and_then(Option::take);
                check(handle.is_some())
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

    /// Guarda el que crea `create` i en retorna el número.
    fn open(
        &mut self,
        create: impl FnOnce() -> Result<Handle, abi::Error>,
    ) -> Result<usize, abi::Error> {
        let number = self
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(abi::Error::TooMany)?;
        if heap::is_low() {
            return Err(abi::Error::NoMemory);
        }
        self.handles[number] = Some(create()?);
        Ok(number)
    }
}

/// Resultat d'una crida que només pot anar bé o tenir algun argument incorrecte.
fn check(is_valid: bool) -> Result<usize, abi::Error> {
    is_valid.then_some(0).ok_or(abi::Error::Invalid)
}

/// Copia un text de la memòria del programa.
fn read_text(space: &AddressSpace, address: usize, size: usize) -> Result<String, abi::Error> {
    check(size <= abi::MAX_TEXT)?;
    let mut text = vec![0; size];
    check(space.read(address, &mut text))?;
    String::from_utf8(text).map_err(|_| abi::Error::Invalid)
}

/// Engega un programa en una tasca pròpia. Els errors en carregar-lo es veuen aquí; el
/// resultat es posarà al valor que retorna.
fn start(path: String, arguments: String) -> Result<Arc<AtomicUsize>, Error> {
    let process = Process::load(&path, arguments)?;
    let result = Arc::new(AtomicUsize::new(RUNNING));
    let child_result = result.clone();
    let is_started = sched::spawn("programa", move || {
        let exit = process.run();
        let result = match &exit {
            Exit::Code(code) => *code as u32 as usize,
            Exit::Fault(_) => {
                println!("programa {path}: {exit}");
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

/// Passa el contingut d'una carpeta al format d'`abi::OPEN_DIRECTORY`.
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

/// Bytes d'un programa, que haurien de ser UTF-8 però poden no ser-ho.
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
