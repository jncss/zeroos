//! `println!`: writes to both the HDMI screen and the UART.

use crate::{lock::Lock, screen, uart};
use core::fmt;

static LOCK: Lock = Lock::new();

struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        uart::write(s); // the UART first: it has fewer things that can fail
        screen::write(s);
        Ok(())
    }
}

/// Writes a whole message, not mixed with any other: neither from an interrupt nor from
/// another core.
pub fn print(args: fmt::Arguments) {
    LOCK.with(|| {
        let _ = fmt::Write::write_fmt(&mut Console, args);
    });
}

#[macro_export]
macro_rules! println {
    () => { $crate::console::print(format_args!("\n")) };
    ($($arg:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}
