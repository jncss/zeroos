//! Memòria dinàmica dels programes: dona suport a `Vec`, `String` i la resta d'`alloc`.
//!
//! Els blocs fan una potència de dos. Els de fins a 32 KB surten de zones de 64 KB que
//! es demanen al kernel i es van partint per la meitat; en alliberar-los queden per a la
//! pròxima petició de la mateixa mida. Els més grans es demanen i es tornen al kernel.

use crate::{abi, call};
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ptr,
};

/// Els blocs petits van de 2^4 = 16 bytes a 2^15 = 32 KB.
const MIN_ORDER: usize = 4;
const CHUNK_ORDER: usize = 16;

/// Primer bloc lliure de cada mida, o 0. Cada bloc lliure comença amb l'adreça del
/// següent.
struct Allocator(UnsafeCell<[usize; CHUNK_ORDER - MIN_ORDER]>);

// SAFETY: un programa només té un fil d'execució.
unsafe impl Sync for Allocator {}

#[global_allocator]
static ALLOCATOR: Allocator = Allocator(UnsafeCell::new([0; CHUNK_ORDER - MIN_ORDER]));

fn order_for(layout: Layout) -> usize {
    let size = layout.size().max(layout.align()).max(1 << MIN_ORDER);
    size.next_power_of_two().ilog2() as usize
}

// SAFETY: cada bloc és prou gran, està alineat a la seva mida i no se solapa amb cap
// altre. Els grans estan alineats a 64 KB, i no se'n lliura cap que necessiti més.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let order = order_for(layout);
        if order < CHUNK_ORDER {
            // SAFETY: no hi ha cap altra referència: només un fil, i `take` no en crida
            // cap altra part.
            unsafe { take(&mut *self.0.get(), order) as *mut u8 }
        } else if layout.align() > 1 << CHUNK_ORDER {
            ptr::null_mut()
        } else {
            allocate(layout.size()) as *mut u8
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: les mateixes condicions. La memòria del kernel ja ve plena de zeros.
        unsafe {
            let block = self.alloc(layout);
            if !block.is_null() && order_for(layout) < CHUNK_ORDER {
                ptr::write_bytes(block, 0, layout.size());
            }
            block
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        let order = order_for(layout);
        if order < CHUNK_ORDER {
            // SAFETY: el bloc ve d'`alloc`, i qui crida ja no el fa servir.
            unsafe { put(&mut *self.0.get(), order, block as usize) };
        } else {
            let _ = call(abi::FREE, [block as usize, 0, 0, 0]);
        }
    }
}

/// Memòria del kernel, o 0 si no n'hi ha prou.
fn allocate(size: usize) -> usize {
    call(abi::ALLOCATE, [size, 0, 0, 0]).unwrap_or(0)
}

/// Agafa un bloc de 2^`order` bytes, partint-ne un de més gran si cal. 0 si no n'hi ha.
///
/// # Safety
/// Les llistes han de ser correctes.
unsafe fn take(lists: &mut [usize; CHUNK_ORDER - MIN_ORDER], order: usize) -> usize {
    if order == CHUNK_ORDER {
        return allocate(1 << CHUNK_ORDER);
    }
    let first = lists[order - MIN_ORDER];
    if first != 0 {
        // SAFETY: és un bloc lliure, i hi ha l'adreça del següent.
        lists[order - MIN_ORDER] = unsafe { *(first as *const usize) };
        return first;
    }
    // SAFETY: les dues meitats són lliures.
    unsafe {
        let block = take(lists, order + 1);
        if block != 0 {
            put(lists, order, block + (1 << order));
        }
        block
    }
}

/// Posa un bloc a la llista de lliures.
///
/// # Safety
/// El bloc ha de ser d'aquesta mida i no l'ha de fer servir ningú.
unsafe fn put(lists: &mut [usize; CHUNK_ORDER - MIN_ORDER], order: usize, block: usize) {
    let first = &mut lists[order - MIN_ORDER];
    // SAFETY: el bloc és lliure, i una adreça hi cap.
    unsafe { *(block as *mut usize) = *first };
    *first = block;
}
