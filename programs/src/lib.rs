//! Library for zeroos programs: `println!`, time, files, other programs, network, web pages,
//! pins and dynamic memory.

#![no_std]

extern crate alloc;

pub mod abi;
pub mod file;
mod memory;
pub mod net;
pub mod pin;
pub mod process;
pub mod web;

pub use abi::Error;
use core::{arch::asm, fmt, panic::PanicInfo};

/// Tells which function the program must run: `programs::program!(main);`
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

/// Ends the program.
pub fn exit(code: i32) -> ! {
    let _ = call(abi::EXIT, [code as usize, 0, 0, 0]);
    unreachable!()
}

/// Puts the program to sleep for at least `ms` milliseconds.
pub fn sleep_ms(ms: u32) {
    let _ = call(abi::SLEEP_MS, [ms as usize, 0, 0, 0]);
}

/// Milliseconds the board has been running.
pub fn uptime_ms() -> u64 {
    call(abi::UPTIME_MS, [0; 4]).unwrap_or(0) as u64
}

/// Writes a message to the console. If it is no longer than 256 bytes, it comes out whole,
/// not mixed with any other.
pub fn print(args: fmt::Arguments) {
    let mut buffer = Buffer {
        bytes: [0; abi::MAX_WRITE],
        length: 0,
    };
    let _ = fmt::write(&mut buffer, args);
    buffer.flush();
}

/// Joins the pieces of a message to send them in a single call.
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
            // A character is never split between two calls.
            if self.length + c.len_utf8() > self.bytes.len() {
                self.flush();
            }
            self.length += c.encode_utf8(&mut self.bytes[self.length..]).len();
        }
        Ok(())
    }
}

/// Number given by the kernel. When it is dropped, the kernel forgets it.
struct Handle(usize);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = call(abi::CLOSE, [self.0, 0, 0, 0]);
    }
}

/// Calls the kernel (see `abi`).
fn call(number: usize, arguments: [usize; 4]) -> Result<usize, Error> {
    let [a, b, c, d] = arguments;
    let result;
    // SAFETY: the kernel only touches x0 and the memory given in the arguments. All the
    // calls in this library pass memory that the program owns.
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
            Error::Invalid => "the call is not valid",
            Error::NotFound => "not found",
            Error::NotAFile => "it is not a file",
            Error::NotADirectory => "it is not a directory",
            Error::Card => "the microSD card cannot be read or written",
            Error::NoMemory => "not enough memory",
            Error::NotExecutable => "it is not a valid program",
            Error::TooMany => "too many of them open or running",
            Error::Unreachable => "there is no network, or no way to get there",
            Error::Timeout => "there is no answer",
            Error::Refused => "the other end refuses it",
            Error::Lost => "the connection has been lost",
            Error::Forbidden => "programs are not allowed to use it",
            Error::InUse => "it is already in use",
            Error::Full => "there is no space left for it",
        })
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    exit(101)
}
