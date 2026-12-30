//! Memòria dinàmica: dona suport a `Box`, `Vec`, `String` i la resta d'`alloc`.
//!
//! És un assignador *buddy*. Cada bloc fa una potència de dos i està alineat a la
//! seva mida. Per obtenir un bloc petit se'n parteix un de gran per la meitat
//! tantes vegades com calgui, i en alliberar-lo es torna a ajuntar amb la seva
//! parella si també és lliure. Tot plegat són, com a molt, unes desenes de passos,
//! i això limita el temps que es passa amb les interrupcions emmascarades.

use crate::lock::Lock;
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ptr,
};

/// Els blocs van de 2^5 = 32 bytes a 2^27 = 128 MB.
const MIN_ORDER: usize = 5;
const MAX_ORDER: usize = 27;
const ORDERS: usize = MAX_ORDER - MIN_ORDER + 1;

/// Memòria que els programes no poden gastar. El kernel s'atura si no en té per a les
/// seves coses, com les piles i les cues: no ha de dependre del que facin ells.
const RESERVE: usize = 32 << 20;
/// Els blocs més grans que aquest (64 KB) tampoc no surten mai de la reserva. Només en
/// demana el contingut dels fitxers, i qui el demana sap què fer si no n'hi ha.
const MAX_RESERVED_ORDER: usize = 16;

/// Els primers 2 MB són del kernel (ho comprova linker.ld).
const START: usize = 2 << 20;

#[global_allocator]
static HEAP: Heap = Heap {
    lock: Lock::new(),
    buddy: UnsafeCell::new(Buddy {
        free_lists: [0; ORDERS],
        pair_maps: [0; ORDERS],
        free_bytes: 0,
    }),
};

struct Heap {
    lock: Lock,
    buddy: UnsafeCell<Buddy>,
}

// SAFETY: a `buddy` només s'hi accedeix amb `lock` agafat.
unsafe impl Sync for Heap {}

struct Buddy {
    /// Primer bloc lliure de cada mida, o 0.
    free_lists: [usize; ORDERS],
    /// Adreça d'un mapa de bits per a cada mida, amb un bit per parella de blocs:
    /// 1 si n'hi ha exactament un de lliure.
    pair_maps: [usize; ORDERS],
    free_bytes: usize,
}

/// El que hi ha escrit al principi de cada bloc lliure.
struct Links {
    previous: usize,
    next: usize,
}

/// Posa a disposició d'`alloc` la RAM lliure fins a `end`. S'ha de cridar un sol
/// cop, després de `mmu::init`. Fins llavors, demanar memòria falla.
pub fn init(end: usize) {
    HEAP.with(|buddy| {
        // Els mapes de bits van al principi de tot.
        let mut address = START;
        for order in MIN_ORDER..=MAX_ORDER {
            let pairs = (end >> (order + 1)) + 1;
            buddy.pair_maps[order - MIN_ORDER] = address;
            address += pairs.div_ceil(64) * size_of::<u64>();
        }
        address = address.next_multiple_of(1 << MIN_ORDER);
        assert!(address < end, "no hi ha prou RAM");
        // SAFETY: és RAM lliure, mapejada i que encara no fa servir ningú.
        unsafe { ptr::write_bytes(START as *mut u8, 0, address - START) };

        // La resta es reparteix en blocs tan grans com permeti l'alineació.
        while end - address >= 1 << MIN_ORDER {
            let order = (address.trailing_zeros() as usize)
                .min((end - address).ilog2() as usize)
                .min(MAX_ORDER);
            // SAFETY: és memòria lliure que no s'havia lliurat abans.
            unsafe { buddy.release(address, order) };
            address += 1 << order;
        }
    });
}

/// Bytes que queden lliures. Poden estar repartits en molts blocs.
pub fn free_bytes() -> usize {
    HEAP.with(|buddy| buddy.free_bytes)
}

/// Indica si ja només queda la reserva. Llavors no s'ha d'acceptar cap feina nova dels
/// programes que gasti memòria del kernel.
pub fn is_low() -> bool {
    free_bytes() < RESERVE
}

/// Memòria plena de zeros per a un programa, que no surt mai de la reserva. És nul si
/// no n'hi ha prou. S'allibera amb `dealloc`.
pub fn allocate_for_program(layout: Layout) -> *mut u8 {
    let block = order_for(layout)
        .and_then(|order| HEAP.with(|buddy| buddy.take(order, true)))
        .map_or(ptr::null_mut(), |block| block as *mut u8);
    if !block.is_null() {
        // SAFETY: el bloc és nou i fa almenys `layout.size()` bytes.
        unsafe { ptr::write_bytes(block, 0, layout.size()) };
    }
    block
}

impl Heap {
    fn with<R>(&self, f: impl FnOnce(&mut Buddy) -> R) -> R {
        // SAFETY: el bloqueig garanteix que no hi ha cap altra referència.
        self.lock.with(|| f(unsafe { &mut *self.buddy.get() }))
    }
}

/// Mida de bloc que necessita una petició, com a exponent de 2.
fn order_for(layout: Layout) -> Option<usize> {
    let size = layout.size().max(layout.align()).max(1 << MIN_ORDER);
    let order = size.checked_next_power_of_two()?.ilog2() as usize;
    (order <= MAX_ORDER).then_some(order)
}

// SAFETY: `Buddy` no lliura mai dos blocs que se solapin, i cada bloc és prou gran
// i està prou alineat per a la seva petició.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        order_for(layout)
            .and_then(|order| self.with(|buddy| buddy.take(order, order > MAX_RESERVED_ORDER)))
            .map_or(ptr::null_mut(), |block| block as *mut u8)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if let Some(order) = order_for(layout) {
            // SAFETY: qui crida garanteix que el bloc ve d'`alloc` amb el mateix
            // `layout`, i que ja no el fa servir.
            self.with(|buddy| unsafe { buddy.release(pointer as usize, order) });
        }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: qui crida garanteix que `new_size` és vàlida per a l'alineació.
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        if order_for(new_layout) == order_for(layout) {
            return pointer; // encara hi cap, i no en sobra prou per canviar de bloc
        }
        // SAFETY: els dos blocs són diferents, i se'n copia la mida del més petit.
        unsafe {
            let new_pointer = self.alloc(new_layout);
            if !new_pointer.is_null() {
                ptr::copy_nonoverlapping(pointer, new_pointer, layout.size().min(new_size));
                self.dealloc(pointer, layout);
            }
            new_pointer
        }
    }
}

impl Buddy {
    /// Agafa un bloc lliure de 2^`order` bytes, partint-ne un de més gran si cal. Amb
    /// `keep_reserve`, només si encara queda la reserva sencera.
    fn take(&mut self, order: usize, keep_reserve: bool) -> Option<usize> {
        if keep_reserve && self.free_bytes < (1 << order) + RESERVE {
            return None;
        }
        let mut current =
            (order..=MAX_ORDER).find(|&order| self.free_lists[order - MIN_ORDER] != 0)?;
        let block = self.free_lists[current - MIN_ORDER];
        // SAFETY: surt d'una llista de blocs lliures, i les meitats també ho són.
        unsafe {
            self.unlink(block, current);
            self.toggle_pair(block, current);
            while current > order {
                current -= 1;
                let upper_half = block + (1 << current);
                self.link(upper_half, current);
                self.toggle_pair(upper_half, current);
            }
        }
        self.free_bytes -= 1 << order;
        Some(block)
    }

    /// Torna un bloc, i l'ajunta amb la seva parella mentre aquesta sigui lliure.
    ///
    /// # Safety
    /// El bloc ha de ser de l'assignador i no l'ha de fer servir ningú.
    unsafe fn release(&mut self, mut block: usize, mut order: usize) {
        self.free_bytes += 1 << order;
        // SAFETY: el bloc és lliure, i quan el bit queda a 0 la parella també.
        unsafe {
            while !self.toggle_pair(block, order) {
                self.unlink(block ^ (1 << order), order);
                block &= !(1 << order);
                order += 1;
            }
            self.link(block, order);
        }
    }

    /// Anota que un bloc ha passat de lliure a ocupat, o a l'inrevés. Retorna si
    /// ara n'hi ha exactament un de lliure a la parella. Els blocs més grans no
    /// s'ajunten mai: es comporten com si la parella sempre estigués ocupada.
    ///
    /// # Safety
    /// El bloc ha de ser de l'assignador.
    unsafe fn toggle_pair(&mut self, block: usize, order: usize) -> bool {
        if order == MAX_ORDER {
            return true;
        }
        let pair = block >> (order + 1);
        let word = (self.pair_maps[order - MIN_ORDER] as *mut u64).wrapping_add(pair / 64);
        let bit = 1 << (pair % 64);
        // SAFETY: `init` ha reservat un bit per a cada parella.
        unsafe {
            *word ^= bit;
            *word & bit != 0
        }
    }

    /// Afegeix un bloc a la llista de lliures de la seva mida.
    ///
    /// # Safety
    /// El bloc ha de ser lliure i no ser a cap llista.
    unsafe fn link(&mut self, block: usize, order: usize) {
        let first = &mut self.free_lists[order - MIN_ORDER];
        // SAFETY: els blocs lliures són de l'assignador, i `Links` hi cap.
        unsafe {
            (block as *mut Links).write(Links {
                previous: 0,
                next: *first,
            });
            if *first != 0 {
                (*(*first as *mut Links)).previous = block;
            }
        }
        *first = block;
    }

    /// Treu un bloc de la llista de lliures de la seva mida.
    ///
    /// # Safety
    /// El bloc ha de ser en aquesta llista.
    unsafe fn unlink(&mut self, block: usize, order: usize) {
        // SAFETY: tots els enllaços apunten a blocs lliures, o valen 0.
        unsafe {
            let Links { previous, next } = (block as *const Links).read();
            if previous == 0 {
                self.free_lists[order - MIN_ORDER] = next;
            } else {
                (*(previous as *mut Links)).next = next;
            }
            if next != 0 {
                (*(next as *mut Links)).previous = previous;
            }
        }
    }
}
