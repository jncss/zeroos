//! Library for ZeroOS programs: `println!`, date and time, files, databases, other programs, network, servers,
//! encrypted connections, web pages, MQTT, pins, I2C and SPI devices, random numbers, and dynamic
//! memory.

#![no_std]

extern crate alloc;

pub mod abi;
mod base64;
mod calendar;
pub mod crypto;
pub mod db;
pub mod file;
pub mod http;
pub mod i2c;
mod memory;
pub mod mqtt;
pub mod net;
pub mod pin;
pub mod process;
pub mod random;
pub mod server;
pub mod spi;
pub mod time;
pub mod tls;
pub mod web;

pub use abi::Error;
use core::{arch::asm, fmt, panic::PanicInfo};

/// An ELF note with the version of the system calls, which the kernel checks before starting the
/// program.
#[doc(hidden)]
#[repr(C)]
pub struct VersionNote {
    owner_size: u32,
    version_size: u32,
    kind: u32,
    owner: [u8; 8],
    version: u32,
}

impl VersionNote {
    pub const CURRENT: Self = Self {
        owner_size: abi::NOTE_OWNER.len() as u32,
        version_size: 4,
        kind: abi::NOTE_TYPE,
        owner: abi::NOTE_OWNER,
        version: abi::VERSION,
    };
}

/// Tells which function the program must run: `programs::program!(main);`. It can return nothing or
/// `Result<(), Error>`: an error is printed, and the program ends with code 1.
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[unsafe(no_mangle)]
        extern "C" fn _start() -> ! {
            $crate::Outcome::end($main())
        }

        #[used]
        #[unsafe(link_section = ".note.zeroos")]
        static VERSION_NOTE: $crate::VersionNote = $crate::VersionNote::CURRENT;
    };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print(format_args!("\n")) };
    ($($arg:tt)*) => {
        $crate::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}

/// What the main function of a program can return.
pub trait Outcome {
    fn end(self) -> !;
}

impl Outcome for () {
    fn end(self) -> ! {
        exit(0)
    }
}

impl<E: fmt::Display> Outcome for Result<(), E> {
    fn end(self) -> ! {
        if let Err(error) = self {
            println!("Error: {error}");
            exit(1);
        }
        exit(0)
    }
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

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    exit(101)
}
