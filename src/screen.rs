//! Text screen over HDMI, on a framebuffer reserved by the firmware.

use crate::{
    mailbox::{self, Message},
    mmio,
};
use core::{
    cell::UnsafeCell,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

/// The GPU scales it to the monitor resolution: at 1080p, exactly double.
const WIDTH: usize = 960;
const HEIGHT: usize = 540;
const BYTES_PER_PIXEL: usize = 4;

const GLYPH_WIDTH: usize = 8;
const GLYPH_HEIGHT: usize = 16;
const MAX_COLUMNS: usize = WIDTH / GLYPH_WIDTH;
const MAX_ROWS: usize = HEIGHT / GLYPH_HEIGHT;

const FOREGROUND: u32 = 0xFFD0_D0D0;
const BACKGROUND: u32 = 0xFF00_0000;

/// Spleen 8x16 (see font/LICENSE): 256 Latin-1 characters of 16 bytes, one per row, with
/// the leftmost pixel in the high bit.
static FONT: &[u8; 256 * GLYPH_HEIGHT] = include_bytes!("../font/spleen-8x16.bin");

struct Screen {
    /// Address of the framebuffer, or 0 if there is none.
    base: usize,
    /// Bytes from one row of pixels to the next.
    pitch: usize,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    /// Visible text (0: empty). It allows scrolling without reading the framebuffer,
    /// which is very slow because it is uncached.
    cells: [[u8; MAX_COLUMNS]; MAX_ROWS],
}

struct Global(UnsafeCell<Screen>);

// SAFETY: it is only accessed from `init`, with a single core, and from `write`, while
// holding the console lock. Thanks to `BUSY`, never reentrantly.
unsafe impl Sync for Global {}

static SCREEN: Global = Global(UnsafeCell::new(Screen {
    base: 0,
    pitch: 0,
    columns: 0,
    rows: 0,
    column: 0,
    row: 0,
    cells: [[0; MAX_COLUMNS]; MAX_ROWS],
}));

/// If drawing causes an exception, prevents the error message from drawing again and
/// failing endlessly. In that case it only goes out through the UART.
static BUSY: AtomicBool = AtomicBool::new(false);

fn with_screen(f: impl FnOnce(&mut Screen)) {
    if BUSY.load(Relaxed) {
        return;
    }
    BUSY.store(true, Relaxed);
    // SAFETY: see `Sync`.
    f(unsafe { &mut *SCREEN.0.get() });
    BUSY.store(false, Relaxed);
}

/// Requests the framebuffer from the firmware and clears the screen. Returns the memory it
/// takes up, for the MMU to map it, or `None` if there is no screen.
///
/// Must be called before `mmu::init` and before enabling interrupts.
pub fn init() -> Option<Range<usize>> {
    let (width, height) = (WIDTH as u32, HEIGHT as u32);
    #[rustfmt::skip]
    let mut message = Message([
        36 * 4, 0,
        0x48003, 8, 0, width, height, // physical size
        0x48004, 8, 0, width, height, // virtual size: responses at 10 and 11
        0x48009, 8, 0, 0, 0,          // offset
        0x48005, 4, 0, 32,            // bits per pixel: response at 20
        0x48007, 4, 0, 2,             // ignore the alpha channel
        0x40001, 8, 0, 4096, 0,       // allocation: address at 28 and size at 29
        0x40008, 4, 0, 0,             // bytes per row: response at 33
        0, 0,
    ]);
    if !mailbox::call(&mut message) {
        return None;
    }

    // The firmware may grant values other than the requested ones.
    let reply = message.0.map(|word| word as usize);
    let (width, height, depth) = (reply[10], reply[11], reply[20]);
    let base = reply[28] & 0x3FFF_FFFF; // from GPU address to physical address
    let (size, pitch) = (reply[29], reply[33]);
    let memory = base..base + size;
    if depth != BYTES_PER_PIXEL * 8
        || pitch < width * BYTES_PER_PIXEL
        || size < pitch * height
        || memory.start < 2 << 20 // where the kernel is
        || memory.end > mmio::PERIPHERAL_BASE
    {
        return None;
    }

    for address in (base..base + pitch * height).step_by(BYTES_PER_PIXEL) {
        write_pixel(address, BACKGROUND);
    }
    with_screen(|screen| {
        screen.base = base;
        screen.pitch = pitch;
        screen.columns = (width / GLYPH_WIDTH).min(MAX_COLUMNS);
        screen.rows = (height / GLYPH_HEIGHT).min(MAX_ROWS);
    });
    Some(memory)
}

/// Writes text at the cursor position. Does nothing if there is no screen. The console lock
/// must be held.
pub fn write(text: &str) {
    with_screen(|screen| {
        if screen.base != 0 {
            text.chars().for_each(|c| screen.put(c));
        }
    });
}

impl Screen {
    fn put(&mut self, c: char) {
        if c == '\n' {
            self.new_line();
            return;
        }
        if self.column >= self.columns {
            self.new_line();
        }
        // The first 256 Unicode characters are those of Latin-1.
        self.set_cell(self.column, self.row, u8::try_from(c).unwrap_or(b'?'));
        self.column += 1;
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // Last row: move all the text up one line.
        for row in 0..self.rows {
            for column in 0..self.columns {
                let below = if row + 1 < self.rows {
                    self.cells[row + 1][column]
                } else {
                    0
                };
                self.set_cell(column, row, below);
            }
        }
    }

    /// Changes a character, and only draws it if it differs from the one that was there.
    fn set_cell(&mut self, column: usize, row: usize, c: u8) {
        if self.cells[row][column] == c {
            return;
        }
        self.cells[row][column] = c;

        let left =
            self.base + row * GLYPH_HEIGHT * self.pitch + column * GLYPH_WIDTH * BYTES_PER_PIXEL;
        for y in 0..GLYPH_HEIGHT {
            let bits = FONT[c as usize * GLYPH_HEIGHT + y];
            for x in 0..GLYPH_WIDTH {
                let lit = bits & (0x80 >> x) != 0;
                write_pixel(
                    left + y * self.pitch + x * BYTES_PER_PIXEL,
                    if lit { FOREGROUND } else { BACKGROUND },
                );
            }
        }
    }
}

fn write_pixel(address: usize, color: u32) {
    // SAFETY: it is only called with addresses inside the framebuffer, and `init` has
    // checked that it fits entirely.
    unsafe { (address as *mut u32).write_volatile(color) };
}
