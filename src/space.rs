//! Espai d'adreces d'un programa: la memòria que veu i amb quins permisos.
//!
//! Tots els programes fan servir les mateixes adreces, les de `USER`, però cadascun
//! hi té la seva memòria. La TLB els distingeix per l'ASID, un número de 8 bits: així
//! no cal buidar-la cada vegada que es canvia de tasca.

use crate::mmu::{self, BLOCK, GIB, PAGE, PAGE_ENTRY, TABLE, Table};
use alloc::{
    alloc::{alloc_zeroed, dealloc},
    boxed::Box,
    vec::Vec,
};
use core::{
    alloc::Layout,
    arch::asm,
    ops::Range,
    ptr,
    sync::atomic::{
        AtomicU64,
        Ordering::{Acquire, Relaxed, Release},
    },
};

/// Zona dels programes: l'últim GB de les adreces de 32 bits. Ha de coincidir amb
/// programs/linker.ld.
pub const USER: Range<usize> = 3 * GIB..4 * GIB;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    NoMemory,
    /// Fora de `USER`, buida o a sobre d'una altra zona.
    BadAddress,
    /// Ja hi ha 255 programes en marxa.
    TooMany,
}

/// Què hi pot fer el programa. No hi ha res que es pugui escriure i executar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    Code,
    Constants,
    Data,
}

pub struct AddressSpace {
    regions: Vec<Region>,
    level1: Box<Table>,
    level2: Box<Table>,
    /// Les taules de nivell 3, que cobreixen 2 MB cadascuna, i la seva posició a
    /// `level2`.
    level3: Vec<(usize, Box<Table>)>,
    asid: Asid,
}

impl AddressSpace {
    pub fn new() -> Result<Self, Error> {
        let asid = Asid::allocate().ok_or(Error::TooMany)?;
        let level1 = Table::allocate().ok_or(Error::NoMemory)?;
        let level2 = Table::allocate().ok_or(Error::NoMemory)?;
        mmu::copy_kernel_entries(&level1);
        level1.set(USER.start / GIB, level2.address() | TABLE);
        Ok(Self {
            regions: Vec::new(),
            level1,
            level2,
            level3: Vec::new(),
            asid,
        })
    }

    /// Valor de TTBR0 per fer-lo servir.
    pub fn tables(&self) -> u64 {
        self.level1.address() | (self.asid.0 as u64) << 48
    }

    /// Dona al programa `size` bytes de memòria a partir de `start`, que comencen
    /// amb una còpia de `data` i continuen amb zeros. S'arrodoneix a pàgines senceres.
    pub fn map(
        &mut self,
        start: usize,
        size: usize,
        data: &[u8],
        access: Access,
    ) -> Result<(), Error> {
        let end = start.checked_add(size).ok_or(Error::BadAddress)?;
        if size == 0 || start < USER.start || end > USER.end || data.len() > size {
            return Err(Error::BadAddress);
        }
        let pages = start & !(PAGE - 1)..end.next_multiple_of(PAGE);
        let overlaps = |region: &Region| pages.start < region.end() && region.start < pages.end;
        if self.regions.iter().any(overlaps) {
            return Err(Error::BadAddress);
        }

        self.regions.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let region = Region::new(pages.clone()).ok_or(Error::NoMemory)?;
        // SAFETY: `data` cap a la zona, que és nova i encara no la veu ningú.
        unsafe {
            let destination = region.memory.add(start - pages.start);
            ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len());
        }
        let attributes = match access {
            Access::Code => mmu::USER_CODE,
            Access::Constants => mmu::USER_CONSTANTS,
            Access::Data => mmu::USER_DATA,
        };
        if access == Access::Code {
            mmu::sync_code(region.memory as usize, region.layout.size());
        }
        // Si alguna taula falla, el que ja s'hagi mapejat no ho farà servir ningú:
        // la zona s'afegeix igualment, i s'allibera amb la resta.
        let memory = region.memory as usize;
        self.regions.push(region);
        for page in pages.clone().step_by(PAGE) {
            let physical = memory + (page - pages.start);
            self.table_for(page)?.set(
                mmu::page_index(page),
                physical as u64 | attributes | PAGE_ENTRY,
            );
        }
        // SAFETY: només espera que es puguin veure les entrades. No cal invalidar
        // res: les que no eren vàlides no es guarden mai a la TLB.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        Ok(())
    }

    /// Copia a `buffer` memòria del programa. Retorna `false`, sense copiar res, si
    /// no és tota seva. Les zones no es troben mai: `buffer` ha de sortir d'una sola.
    #[must_use]
    pub fn read(&self, address: usize, buffer: &mut [u8]) -> bool {
        if buffer.is_empty() {
            return true; // l'adreça no compta
        }
        let Some(end) = address.checked_add(buffer.len()) else {
            return false;
        };
        let Some(region) = self
            .regions
            .iter()
            .find(|region| region.start <= address && end <= region.end())
        else {
            return false;
        };
        // SAFETY: tot el tros és dins de la zona, i el programa no s'executa mentre
        // la seva tasca és aquí.
        unsafe {
            let source = region.memory.add(address - region.start);
            ptr::copy_nonoverlapping(source, buffer.as_mut_ptr(), buffer.len());
        }
        true
    }

    /// Taula de nivell 3 d'una adreça. La crea si encara no hi és.
    fn table_for(&mut self, address: usize) -> Result<&Table, Error> {
        let index = (address - USER.start) / BLOCK;
        let position = match self.level3.iter().position(|(other, _)| *other == index) {
            Some(position) => position,
            None => {
                self.level3.try_reserve(1).map_err(|_| Error::NoMemory)?;
                let table = Table::allocate().ok_or(Error::NoMemory)?;
                // SAFETY: els zeros han de ser visibles abans que s'hi pugui arribar.
                unsafe { asm!("dsb ishst", options(nostack)) };
                self.level2.set(index, table.address() | TABLE);
                self.level3.push((index, table));
                self.level3.len() - 1
            }
        };
        Ok(&self.level3[position].1)
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // Cap nucli no té les taules actives. Tots (`is`) n'han d'oblidar les
        // traduccions abans que s'alliberin la memòria i l'ASID.
        // SAFETY: invalidar la TLB sempre és segur.
        unsafe {
            asm!(
                "dsb ishst",
                "tlbi aside1is, {}",
                "dsb ish",
                "isb",
                in(reg) (self.asid.0 as u64) << 48,
                options(nostack)
            )
        };
    }
}

/// Zona de memòria seguida, tant per al programa com per al kernel.
struct Region {
    /// Adreça que veu el programa.
    start: usize,
    /// La mateixa memòria, a l'adreça que veu el kernel. No és un `Box` perquè el
    /// programa la modifica sense que el compilador ho sàpiga.
    memory: *mut u8,
    layout: Layout,
}

// SAFETY: la memòria és seva, i cap altra tasca no hi accedeix.
unsafe impl Send for Region {}

impl Region {
    /// Reserva memòria plena de zeros: no hi pot quedar res d'un altre programa.
    fn new(pages: Range<usize>) -> Option<Self> {
        let layout = Layout::from_size_align(pages.len(), PAGE).ok()?;
        // SAFETY: `map` no accepta zones buides.
        let memory = unsafe { alloc_zeroed(layout) };
        // `then` i no `then_some`: si no hi ha memòria no s'ha de crear cap `Region`,
        // perquè en descartar-la s'alliberaria l'adreça 0.
        (!memory.is_null()).then(|| Self {
            start: pages.start,
            memory,
            layout,
        })
    }

    fn end(&self) -> usize {
        self.start + self.layout.size()
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: ve de `new`, i `AddressSpace::drop` ja n'ha tret les traduccions.
        unsafe { dealloc(self.memory, self.layout) };
    }
}

/// Número que distingeix l'espai d'adreces a la TLB. El 0 és el del kernel.
struct Asid(u8);

/// Un bit per ASID: 1 si està ocupat.
static ASIDS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

impl Asid {
    fn allocate() -> Option<Self> {
        (1..=u8::MAX)
            .find(|&number| {
                let (word, bit) = Self::position(number);
                word.load(Relaxed) & bit == 0 && word.fetch_or(bit, Acquire) & bit == 0
            })
            .map(Self)
    }

    fn position(number: u8) -> (&'static AtomicU64, u64) {
        (&ASIDS[number as usize / 64], 1 << (number % 64))
    }
}

impl Drop for Asid {
    fn drop(&mut self) {
        let (word, bit) = Self::position(self.0);
        word.fetch_and(!bit, Release);
    }
}
