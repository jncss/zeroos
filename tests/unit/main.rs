//! Tests of the parts of the kernel that do not need the board, on the computer: "make test".
//!
//! They are the files of the kernel, as they are. What they need from the board is made up below:
//! a card in memory that can lose the power, and a clock that only moves when it is told to.

#![allow(dead_code, unused_macros)]

extern crate alloc;

#[path = "../../src"]
mod kernel {
    pub mod console;
    pub mod crypto;
    pub mod dhcp;
    pub mod dns;
    pub mod elf;
    pub mod fat;
    pub mod gpio;
    pub mod mdns;
    pub mod net;
    pub mod ntp;
    pub mod pins;
    pub mod probe;
    pub mod pwm;
    pub mod services;
    pub mod settings;
    pub mod spi;
    pub mod tcp;
    pub mod update;
    #[path = "../programs/src/tls/x25519.rs"]
    pub mod x25519;
    pub mod zone;
    pub mod admin {
        pub mod agreement;
        pub mod json;
    }
    pub mod cron {
        pub mod expression;
    }
}

#[path = "../../programs/src/abi.rs"]
mod abi;
#[path = "../../programs/src/calendar.rs"]
mod calendar;

mod card;
mod devices;
mod formats;
mod messages;
mod network;
mod secrets;
mod settings_file;
mod times;

use kernel::*;

mod sd {
    use std::{
        collections::HashMap,
        fmt,
        sync::{Arc, Mutex},
    };

    pub const BLOCK: usize = 512;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Error {
        NoPower,
    }

    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("there is no power")
        }
    }

    /// Card in memory. Only what has been written takes up more, so it is quick to copy.
    #[derive(Clone)]
    pub struct Disk {
        pub image: Arc<Vec<u8>>,
        pub changes: HashMap<u32, [u8; BLOCK]>,
        /// Blocks that can still be written before the power is cut.
        pub writes_left: usize,
    }

    #[derive(Clone)]
    pub struct Card(pub Arc<Mutex<Disk>>);

    impl Card {
        pub fn read(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), Error> {
            let disk = self.0.lock().unwrap();
            for (number, block) in (first..).zip(buffer.chunks_mut(BLOCK)) {
                let start = number as usize * BLOCK;
                match disk.changes.get(&number) {
                    Some(content) => block.copy_from_slice(content),
                    None => block.copy_from_slice(&disk.image[start..start + BLOCK]),
                }
            }
            Ok(())
        }

        pub fn write(&mut self, first: u32, data: &[u8]) -> Result<(), Error> {
            let mut disk = self.0.lock().unwrap();
            for (number, block) in (first..).zip(data.chunks(BLOCK)) {
                disk.writes_left = disk.writes_left.checked_sub(1).ok_or(Error::NoPower)?;
                disk.changes.insert(number, block.try_into().unwrap());
            }
            Ok(())
        }
    }
}

mod lock {
    pub struct Mutex<T>(std::sync::Mutex<T>);

    impl<T> Mutex<T> {
        pub const fn new(value: T) -> Self {
            Self(std::sync::Mutex::new(value))
        }

        pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
            f(&mut self.0.lock().unwrap_or_else(|error| error.into_inner()))
        }
    }

    /// Only `console` uses it, and its tests go one after another.
    pub struct Lock;

    impl Lock {
        pub const fn new() -> Self {
            Self
        }

        pub fn with<R>(&self, f: impl FnOnce() -> R) -> R {
            f()
        }
    }
}

mod sched {
    pub fn sleep_ms(_: u64) {}

    /// Another task runs for a while.
    pub fn yield_now() {
        super::timer::pass_ms(1);
    }
}

mod space {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Access {
        Code,
        Constants,
        Data,
    }
}

/// The registers of a chip that is made up in `devices`.
mod mmio {
    use super::devices::CHIP;

    pub const GPIO: usize = 0x1000;
    pub const SPI: usize = 0x2000;
    pub const PWM: usize = 0x3000;
    pub const CLOCKS: usize = 0x4000;

    pub fn read(address: usize) -> u32 {
        CHIP.lock().unwrap().read(address)
    }

    pub fn write(address: usize, value: u32) {
        CHIP.lock().unwrap().write(address, value);
    }
}

mod timer {
    use std::{
        cell::Cell,
        sync::atomic::{AtomicU64, Ordering::Relaxed},
    };

    pub static NOW: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        /// Time that has gone by only for this test.
        static PASSED: Cell<u64> = const { Cell::new(0) };
    }

    pub fn pass_ms(ms: u64) {
        PASSED.set(PASSED.get() + ms);
    }

    pub fn uptime_ms() -> u64 {
        NOW.load(Relaxed) + PASSED.get()
    }

    pub fn wait_until(timeout_ms: u64, mut condition: impl FnMut() -> bool) -> bool {
        for _ in 0..timeout_ms {
            if condition() {
                return true;
            }
            pass_ms(1);
        }
        false
    }

    pub fn delay_us(_: u64) {}
}

mod clock {
    use std::sync::Mutex;

    pub static START: Mutex<Option<u64>> = Mutex::new(None);

    pub fn local_start() -> Option<u64> {
        *START.lock().unwrap()
    }
}

mod uart {
    use std::sync::Mutex;

    pub static WRITTEN: Mutex<String> = Mutex::new(String::new());

    pub fn write(text: &str) {
        *WRITTEN.lock().unwrap() += text;
    }
}

mod screen {
    use std::sync::Mutex;

    pub static WRITTEN: Mutex<String> = Mutex::new(String::new());
    pub const COPY_SIZE: usize = 0;

    #[derive(Clone, Copy, PartialEq)]
    pub enum Color {
        Normal,
        White,
        Gray,
        Blue,
        Green,
        Yellow,
        Red,
    }

    impl Color {
        pub fn code(self) -> &'static str {
            match self {
                Color::Red => "<red>",
                Color::Normal => "<normal>",
                _ => "<other>",
            }
        }
    }

    pub fn write(text: &str, _: Color) {
        *WRITTEN.lock().unwrap() += text;
    }

    pub fn set_margin() {}

    pub fn copy(_: usize, _: &mut Vec<u8>) {}
}

/// Always the same numbers, so that a failure can be repeated.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() >> 16) as usize % limit
    }

    pub fn bytes(&mut self, size: usize) -> Vec<u8> {
        (0..size).map(|_| (self.next() >> 32) as u8).collect()
    }
}
