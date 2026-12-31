//! Text screen over HDMI, on a framebuffer reserved by the firmware.

use crate::{
    mailbox::{self, Message},
    mmio,
};
use alloc::vec::Vec;
use core::{
    cell::UnsafeCell,
    fmt::{self, Write},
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

/// Colours of the text.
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
    /// In the order of their numbers.
    const ALL: [Self; 7] = [
        Self::Normal,
        Self::White,
        Self::Gray,
        Self::Blue,
        Self::Green,
        Self::Yellow,
        Self::Red,
    ];

    fn pixel(self) -> u32 {
        match self {
            Color::Normal => 0xFFD0_D0D0,
            Color::White => 0xFFFF_FFFF,
            Color::Gray => 0xFF78_8296,
            Color::Blue => 0xFF7A_A8FF,
            Color::Green => 0xFF5C_D68A,
            Color::Yellow => 0xFFF5_C35A,
            Color::Red => 0xFFFF_6E6E,
        }
    }

    /// The most similar one of those of the terminals.
    pub fn code(self) -> &'static str {
        match self {
            Color::Normal => "\x1b[0m",
            Color::White => "\x1b[1m",
            Color::Gray => "\x1b[90m",
            Color::Blue => "\x1b[94m",
            Color::Green => "\x1b[32m",
            Color::Yellow => "\x1b[33m",
            Color::Red => "\x1b[31m",
        }
    }
}

const BACKGROUND: u32 = 0xFF00_0000;

/// Spleen 8x16 (see font/LICENSE): 256 Latin-1 characters of 16 bytes, one per row, with
/// the leftmost pixel in the high bit.
pub static FONT: &[u8; 256 * GLYPH_HEIGHT] = include_bytes!("../font/spleen-8x16.bin");

const EMPTY: (u8, Color) = (0, Color::Normal);

struct Screen {
    /// Address of the framebuffer, or 0 if there is none.
    base: usize,
    /// Bytes from one row of pixels to the next.
    pitch: usize,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    /// Column where a long line goes on in the next row.
    margin: usize,
    /// The red is in the lowest byte of each pixel, instead of the blue.
    is_red_first: bool,
    /// Visible text (0: empty). It allows scrolling without reading the framebuffer,
    /// which is very slow because it is uncached.
    cells: [[(u8, Color); MAX_COLUMNS]; MAX_ROWS],
}

struct Global(UnsafeCell<Screen>);

// SAFETY: it is only accessed from `init`, with a single core, and from `write`, while
// holding the console lock. Thanks to `BUSY`, never reentrantly.
unsafe impl Sync for Global {}

static SCREEN: Global = Global(UnsafeCell::new(Screen {
    base: 0,
    pitch: 0,
    columns: MAX_COLUMNS,
    rows: MAX_ROWS,
    column: 0,
    row: 0,
    margin: 0,
    is_red_first: false,
    cells: [[EMPTY; MAX_COLUMNS]; MAX_ROWS],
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
        40 * 4, 0,
        0x48003, 8, 0, width, height, // physical size
        0x48004, 8, 0, width, height, // virtual size: responses at 10 and 11
        0x48009, 8, 0, 0, 0,          // offset
        0x48005, 4, 0, 32,            // bits per pixel: response at 20
        0x48007, 4, 0, 2,             // ignore the alpha channel
        0x48006, 4, 0, 0,             // blue in the lowest byte: response at 28
        0x40001, 8, 0, 4096, 0,       // allocation: address at 32 and size at 33
        0x40008, 4, 0, 0,             // bytes per row: response at 37
        0, 0,
    ]);
    if !mailbox::call(&mut message) {
        return None;
    }

    // The firmware may grant values other than the requested ones.
    let reply = message.0.map(|word| word as usize);
    let (width, height, depth) = (reply[10], reply[11], reply[20]);
    let base = reply[32] & 0x3FFF_FFFF; // from GPU address to physical address
    let (size, pitch) = (reply[33], reply[37]);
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
        screen.is_red_first = reply[28] == 1;
        screen.columns = (width / GLYPH_WIDTH).min(MAX_COLUMNS);
        screen.rows = (height / GLYPH_HEIGHT).min(MAX_ROWS);
        // What there was before has not been drawn.
        (screen.column, screen.row) = (0, 0);
        screen.cells.iter_mut().for_each(|row| row.fill(EMPTY));
    });
    Some(memory)
}

/// Writes text at the cursor position. Without a screen, only `cells` has it. The console lock
/// must be held.
pub fn write(text: &str, color: Color) {
    with_screen(|screen| text.chars().for_each(|c| screen.put(c, color)));
}

/// Most bytes that `copy` adds.
pub const COPY_SIZE: usize = 128 + MAX_COLUMNS * MAX_ROWS * 2;

/// Adds to `copy` what the screen shows: a line with `position`, the columns, the rows and the
/// colours, and then the character and the number of the colour of each cell. The console lock
/// must be held.
pub fn copy(position: usize, copy: &mut Vec<u8>) {
    with_screen(|screen| {
        let (columns, rows) = (screen.columns, screen.rows);
        let _ = write!(Bytes(copy), "{position} {columns} {rows}");
        for color in Color::ALL {
            let _ = write!(Bytes(copy), " {:06x}", color.pixel() & 0xFF_FFFF);
        }
        copy.push(b'\n');
        for row in &screen.cells[..screen.rows] {
            let cells = row[..screen.columns].iter();
            copy.extend(cells.flat_map(|&(c, color)| [c, color as u8]));
        }
    });
}

/// To write text in some bytes without asking for more memory.
struct Bytes<'a>(&'a mut Vec<u8>);

impl fmt::Write for Bytes<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.extend(text.bytes());
        Ok(())
    }
}

/// If the line that is being written is too long, it will go on under the cursor. The console lock
/// must be held.
pub fn set_margin() {
    with_screen(|screen| screen.margin = screen.column);
}

impl Screen {
    fn put(&mut self, c: char, color: Color) {
        if c == '\n' {
            self.new_line();
            self.margin = 0;
            return;
        }
        if self.column >= self.columns {
            self.new_line();
            self.column = self.margin;
        }
        // The first 256 Unicode characters are those of Latin-1.
        let c = u8::try_from(c).unwrap_or(b'?');
        self.set_cell(self.column, self.row, (c, color));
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
                    EMPTY
                };
                self.set_cell(column, row, below);
            }
        }
    }

    /// Changes a character, and only draws it if it differs from the one that was there.
    fn set_cell(&mut self, column: usize, row: usize, cell: (u8, Color)) {
        if self.cells[row][column] == cell {
            return;
        }
        self.cells[row][column] = cell;
        if self.base == 0 {
            return;
        }
        let (c, mut foreground) = (cell.0, cell.1.pixel());
        if self.is_red_first {
            // From ARGB to ABGR.
            foreground = foreground.swap_bytes().rotate_right(8);
        }

        let left =
            self.base + row * GLYPH_HEIGHT * self.pitch + column * GLYPH_WIDTH * BYTES_PER_PIXEL;
        for y in 0..GLYPH_HEIGHT {
            let bits = FONT[c as usize * GLYPH_HEIGHT + y];
            for x in 0..GLYPH_WIDTH {
                let lit = bits & (0x80 >> x) != 0;
                write_pixel(
                    left + y * self.pitch + x * BYTES_PER_PIXEL,
                    if lit { foreground } else { BACKGROUND },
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
