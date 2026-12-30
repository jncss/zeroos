//! Pantalla de text per HDMI, sobre un framebuffer que reserva el firmware.

use crate::{
    mailbox::{self, Message},
    mmio,
};
use core::{
    cell::UnsafeCell,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

/// La GPU ho amplia a la resolució del monitor: a 1080p, exactament el doble.
const WIDTH: usize = 960;
const HEIGHT: usize = 540;
const BYTES_PER_PIXEL: usize = 4;

const GLYPH_WIDTH: usize = 8;
const GLYPH_HEIGHT: usize = 16;
const MAX_COLUMNS: usize = WIDTH / GLYPH_WIDTH;
const MAX_ROWS: usize = HEIGHT / GLYPH_HEIGHT;

const FOREGROUND: u32 = 0xFFD0_D0D0;
const BACKGROUND: u32 = 0xFF00_0000;

/// Spleen 8x16 (vegeu font/LICENSE): 256 caràcters Latin-1 de 16 bytes, un per
/// fila, amb el píxel de l'esquerra al bit alt.
static FONT: &[u8; 256 * GLYPH_HEIGHT] = include_bytes!("../font/spleen-8x16.bin");

struct Screen {
    /// Adreça del framebuffer, o 0 si no n'hi ha.
    base: usize,
    /// Bytes entre una fila de píxels i la següent.
    pitch: usize,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    /// Text que es veu (0: buit). Permet desplaçar-lo sense llegir el
    /// framebuffer, que és molt lent perquè no passa per la cache.
    cells: [[u8; MAX_COLUMNS]; MAX_ROWS],
}

struct Global(UnsafeCell<Screen>);

// SAFETY: només s'hi accedeix des d'`init`, amb un sol nucli, i des de `write`, amb
// el bloqueig de la consola. Gràcies a `BUSY`, mai de forma reentrant.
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

/// Si dibuixar provoca una excepció, evita que el missatge d'error torni a
/// dibuixar i falli indefinidament. Llavors només surt per la UART.
static BUSY: AtomicBool = AtomicBool::new(false);

fn with_screen(f: impl FnOnce(&mut Screen)) {
    if BUSY.load(Relaxed) {
        return;
    }
    BUSY.store(true, Relaxed);
    // SAFETY: vegeu `Sync`.
    f(unsafe { &mut *SCREEN.0.get() });
    BUSY.store(false, Relaxed);
}

/// Demana el framebuffer al firmware i esborra la pantalla. Retorna la memòria
/// que ocupa, perquè la MMU la mapegi, o `None` si no hi ha pantalla.
///
/// S'ha de cridar abans de `mmu::init` i d'activar les interrupcions.
pub fn init() -> Option<Range<usize>> {
    let (width, height) = (WIDTH as u32, HEIGHT as u32);
    #[rustfmt::skip]
    let mut message = Message([
        36 * 4, 0,
        0x48003, 8, 0, width, height, // mida física
        0x48004, 8, 0, width, height, // mida virtual: respostes a 10 i 11
        0x48009, 8, 0, 0, 0,          // desplaçament
        0x48005, 4, 0, 32,            // bits per píxel: resposta a 20
        0x48007, 4, 0, 2,             // ignora el canal alfa
        0x40001, 8, 0, 4096, 0,       // reserva: adreça a 28 i mida a 29
        0x40008, 4, 0, 0,             // bytes per fila: resposta a 33
        0, 0,
    ]);
    if !mailbox::call(&mut message) {
        return None;
    }

    // El firmware pot concedir valors diferents dels demanats.
    let reply = message.0.map(|word| word as usize);
    let (width, height, depth) = (reply[10], reply[11], reply[20]);
    let base = reply[28] & 0x3FFF_FFFF; // d'adreça de la GPU a adreça física
    let (size, pitch) = (reply[29], reply[33]);
    let memory = base..base + size;
    if depth != BYTES_PER_PIXEL * 8
        || pitch < width * BYTES_PER_PIXEL
        || size < pitch * height
        || memory.start < 2 << 20 // on hi ha el kernel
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

/// Escriu text a la posició del cursor. No fa res si no hi ha pantalla. Cal
/// tenir el bloqueig de la consola.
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
        // Els primers 256 caràcters d'Unicode són els de Latin-1.
        self.set_cell(self.column, self.row, u8::try_from(c).unwrap_or(b'?'));
        self.column += 1;
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // Última fila: puja tot el text una línia.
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

    /// Canvia un caràcter, i només el dibuixa si és diferent del que hi havia.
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
    // SAFETY: només es crida amb adreces de dins del framebuffer, que `init` ha
    // comprovat que hi cap sencer.
    unsafe { (address as *mut u32).write_volatile(color) };
}
