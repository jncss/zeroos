//! Biblioteca per als programes de zeroos: crides al kernel i `println!`.

#![no_std]

pub mod abi;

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
    call(abi::EXIT, code as usize, 0);
    unreachable!()
}

/// Adorm el programa almenys `ms` mil·lisegons.
pub fn sleep_ms(ms: u32) {
    call(abi::SLEEP_MS, ms as usize, 0);
}

/// Mil·lisegons que fa que la placa està engegada.
pub fn uptime_ms() -> u64 {
    call(abi::UPTIME_MS, 0, 0) as u64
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
        call(abi::WRITE, self.bytes.as_ptr() as usize, self.length);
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

fn call(number: usize, first: usize, second: usize) -> usize {
    let result;
    // SAFETY: el kernel només toca x0, i de la memòria només en llegeix.
    unsafe {
        asm!(
            "svc #0",
            in("x8") number,
            inlateout("x0") first => result,
            in("x1") second,
            options(nostack)
        )
    };
    result
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    exit(101)
}
