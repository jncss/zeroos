//! `println!`: escriu alhora a la pantalla HDMI i a la UART.

use crate::{lock::Lock, screen, uart};
use core::fmt;

static LOCK: Lock = Lock::new();

struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        uart::write(s); // primer la UART: és la que té menys coses que puguin fallar
        screen::write(s);
        Ok(())
    }
}

/// Escriu un missatge sencer, sense que se n'hi barregi cap altre: ni d'una
/// interrupció ni d'un altre nucli.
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
