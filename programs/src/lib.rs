//! Biblioteca per als programes de zeroos: `println!`, temps, fitxers, altres programes i
//! memòria dinàmica.

#![no_std]

extern crate alloc;

pub mod abi;
pub mod file;
mod memory;
pub mod process;

pub use abi::Error;
use core::{arch::asm, fmt, panic::PanicInfo};

/// Indica quina funció ha d'executar el programa: `programs::program!(main);`
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[unsafe(no_mangle)]
        extern "C" fn _start() -> ! {
            $main();
            $crate::exit(0)
        }
    };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print(format_args!("\n")) };
    ($($arg:tt)*) => {
        $crate::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}

/// Acaba el programa.
pub fn exit(code: i32) -> ! {
    let _ = call(abi::EXIT, [code as usize, 0, 0, 0]);
    unreachable!()
}

/// Adorm el programa almenys `ms` mil·lisegons.
pub fn sleep_ms(ms: u32) {
    let _ = call(abi::SLEEP_MS, [ms as usize, 0, 0, 0]);
}

/// Mil·lisegons que fa que la placa està engegada.
pub fn uptime_ms() -> u64 {
    call(abi::UPTIME_MS, [0; 4]).unwrap_or(0) as u64
}

/// Escriu un missatge a la consola. Si no passa de 256 bytes, surt sencer, sense
/// que se n'hi barregi cap altre.
pub fn print(args: fmt::Arguments) {
    let mut buffer = Buffer {
        bytes: [0; abi::MAX_WRITE],
        length: 0,
    };
    let _ = fmt::write(&mut buffer, args);
    buffer.flush();
}

/// Ajunta els trossos d'un missatge per enviar-los en una sola crida.
struct Buffer {
    bytes: [u8; abi::MAX_WRITE],
    length: usize,
}

impl Buffer {
    fn flush(&mut self) {
        let address = self.bytes.as_ptr() as usize;
        let _ = call(abi::WRITE, [address, self.length, 0, 0]);
        self.length = 0;
    }
}

impl fmt::Write for Buffer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for c in text.chars() {
            // Un caràcter no es parteix mai entre dues crides.
            if self.length + c.len_utf8() > self.bytes.len() {
                self.flush();
            }
            self.length += c.encode_utf8(&mut self.bytes[self.length..]).len();
        }
        Ok(())
    }
}

/// Número que ha donat el kernel. En descartar-lo, el kernel l'oblida.
struct Handle(usize);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = call(abi::CLOSE, [self.0, 0, 0, 0]);
    }
}

/// Crida el kernel (vegeu `abi`).
fn call(number: usize, arguments: [usize; 4]) -> Result<usize, Error> {
    let [a, b, c, d] = arguments;
    let result;
    // SAFETY: el kernel només toca x0 i la memòria que se li indica als arguments. Totes
    // les crides d'aquesta biblioteca li passen memòria que el programa té reservada.
    unsafe {
        asm!(
            "svc #0",
            in("x8") number,
            inlateout("x0") a => result,
            in("x1") b,
            in("x2") c,
            in("x3") d,
            options(nostack)
        )
    };
    Error::decode(result)
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::Invalid => "la crida no es correcta",
            Error::NotFound => "no s'ha trobat",
            Error::NotAFile => "no es un fitxer",
            Error::NotADirectory => "no es una carpeta",
            Error::Card => "la microSD no es pot llegir",
            Error::NoMemory => "no hi ha prou memoria",
            Error::NotExecutable => "no es un programa valid",
            Error::TooMany => "n'hi ha massa d'oberts o en marxa",
        })
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    exit(101)
}
