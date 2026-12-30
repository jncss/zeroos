//! Programes en mode usuari (EL0).
//!
//! Un programa s'executa dins d'una tasca normal. Només veu la seva memòria, i per a
//! tota la resta ha de cridar el kernel amb `svc` (vegeu programs/src/abi.rs). Si fa
//! res que no pot fer, s'atura ell sol i el kernel continua.

use crate::{
    abi, console, elf, fat, irq, sched,
    space::{self, Access, AddressSpace, USER},
    timer,
};
use core::{
    arch::asm,
    fmt::{self, Write},
};

const STACK_SIZE: usize = 64 << 10;
/// La pila va al final de tot de la zona dels programes.
const STACK_START: usize = USER.end - STACK_SIZE;
/// Espai que sempre queda lliure sota la pila, perquè desbordar-la sigui un error.
const STACK_GUARD: usize = 1 << 20;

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
            CLASS_DATA_ABORT if (STACK_START - STACK_GUARD..STACK_START).contains(&address) => {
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

/// Carrega un programa de la microSD i l'executa fins que acaba. S'ha de cridar des
/// d'una tasca.
pub fn run(path: &str) -> Result<Exit, Error> {
    let mut space = AddressSpace::new()?;
    let entry = load(&fat::read(path)?, &mut space)?;
    let mut registers = Registers {
        stack_pointer: USER.end,
        program_counter: entry,
        pstate: USER_PSTATE,
        ..Default::default()
    };
    // SAFETY: el kernel no el fa servir. Es posa a zero perquè el programa no hi
    // trobi el valor d'un d'anterior.
    unsafe { asm!("msr tpidr_el0, xzr", options(nomem, nostack)) };
    Ok(sched::with_space(&space, || {
        run_until_exit(&mut registers, &space)
    }))
}

/// Posa el programa a la memòria i en retorna l'adreça inicial.
fn load(image: &[u8], space: &mut AddressSpace) -> Result<usize, Error> {
    let program = elf::parse(image).ok_or(Error::NotExecutable)?;
    space.map(STACK_START, STACK_SIZE, &[], Access::Data)?;
    for segment in program.segments() {
        let segment = segment.ok_or(Error::NotExecutable)?;
        let end = segment.start.saturating_add(segment.size);
        if end > STACK_START - STACK_GUARD {
            return Err(space::Error::BadAddress.into());
        }
        space.map(segment.start, segment.size, segment.data, segment.access)?;
    }
    Ok(program.entry)
}

fn run_until_exit(registers: &mut Registers, space: &AddressSpace) -> Exit {
    loop {
        // SAFETY: l'espai d'adreces del programa està actiu, i `pstate` és d'EL0: el
        // programa no el pot canviar, tret dels bits de condició.
        unsafe { user_run(registers) };
        irq::enable();

        if exception_class(registers.syndrome) != CLASS_SYSTEM_CALL {
            return Exit::Fault(Fault {
                syndrome: registers.syndrome,
                address: registers.fault_address,
                program_counter: registers.program_counter,
            });
        }
        let [first, second, ..] = registers.general;
        registers.general[0] = match registers.general[8] {
            abi::EXIT => return Exit::Code(first as i32),
            abi::WRITE => write(space, first, second),
            abi::SLEEP_MS => {
                sched::sleep_ms(first.min(MAX_SLEEP_MS) as u64);
                0
            }
            abi::UPTIME_MS => timer::uptime_ms() as usize,
            _ => abi::ERROR,
        };
    }
}

/// Escriu a la consola text del programa. Retorna quants bytes n'ha escrit.
fn write(space: &AddressSpace, address: usize, size: usize) -> usize {
    let mut buffer = [0; abi::MAX_WRITE];
    let text = &mut buffer[..size.min(abi::MAX_WRITE)];
    if !space.read(address, text) {
        return abi::ERROR;
    }
    console::print(format_args!("{}", Text(text)));
    text.len()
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
