//! Espai d'adreces d'un programa: la memòria que veu i amb quins permisos.
//!
//! Tots els programes fan servir les mateixes adreces, les de `USER`, però cadascun
//! hi té la seva memòria. La TLB els distingeix per l'ASID, un número de 8 bits: així
//! no cal buidar-la cada vegada que es canvia de tasca.

use crate::{
    heap,
    mmu::{self, BLOCK, GIB, PAGE, PAGE_ENTRY, TABLE, Table},
};
use alloc::{alloc::dealloc, boxed::Box, vec::Vec};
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

const STACK_SIZE: usize = 64 << 10;
/// La pila va al final de tot de la zona.
const STACK_START: usize = USER.end - STACK_SIZE;
/// Espai que sempre queda lliure sota la pila, perquè desbordar-la sigui un error.
const STACK_GUARD: usize = 1 << 20;

/// Les zones que demana el programa comencen en múltiples d'això (vegeu `abi`).
const ALLOCATION_ALIGNMENT: usize = 64 << 10;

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
    /// Per ordre d'adreça, i sense que se'n solapi cap.
    regions: Vec<Region>,
    level1: Box<Table>,
    level2: Box<Table>,
    /// Les taules de nivell 3, que cobreixen 2 MB cadascuna, amb la seva posició a
    /// `level2`, que és per on estan ordenades.
    level3: Vec<(usize, Box<Table>)>,
    asid: Asid,
}

impl AddressSpace {
    /// Espai que només té la pila.
    pub fn new() -> Result<Self, Error> {
        let asid = Asid::allocate().ok_or(Error::TooMany)?;
        let level1 = Table::allocate().ok_or(Error::NoMemory)?;
        let level2 = Table::allocate().ok_or(Error::NoMemory)?;
        mmu::copy_kernel_entries(&level1);
        level1.set(USER.start / GIB, level2.address() | TABLE);
        let mut space = Self {
            regions: Vec::new(),
            level1,
            level2,
            level3: Vec::new(),
            asid,
        };
        space.map(STACK_START..USER.end, Access::Data, Region::new)?;
        Ok(space)
    }

    /// Valor de TTBR0 per fer-lo servir.
    pub fn tables(&self) -> u64 {
        self.level1.address() | (self.asid.0 as u64) << 48
    }

    /// Afegeix un segment del programa: `size` bytes a partir de `start`, que comencen
    /// amb una còpia de `data` i continuen amb zeros. S'arrodoneix a pàgines senceres.
    pub fn load(
        &mut self,
        start: usize,
        size: usize,
        data: &[u8],
        access: Access,
    ) -> Result<(), Error> {
        let end = start.checked_add(size).ok_or(Error::BadAddress)?;
        let is_valid = size != 0
            && start >= USER.start
            && end <= STACK_START - STACK_GUARD
            && data.len() <= size;
        if !is_valid {
            return Err(Error::BadAddress);
        }
        let pages = start & !(PAGE - 1)..end.next_multiple_of(PAGE);
        let index = self.position(pages.start);
        if self
            .regions
            .get(index)
            .is_some_and(|region| region.start < pages.end)
        {
            return Err(Error::BadAddress);
        }

        self.map(pages, access, |pages, access| {
            let offset = start - pages.start;
            let region = Region::new(pages, access)?;
            // SAFETY: `data` cap a la zona, que és nova i encara no la veu ningú.
            unsafe {
                ptr::copy_nonoverlapping(data.as_ptr(), region.memory.add(offset), data.len());
            }
            if access == Access::Code {
                mmu::sync_code(region.memory as usize, region.layout.size());
            }
            Some(region)
        })
    }

    /// Dona al programa `size` bytes de memòria nova, plena de zeros, i en retorna
    /// l'adreça.
    pub fn allocate(&mut self, size: usize) -> Result<usize, Error> {
        if size == 0 || size > USER.len() {
            return Err(Error::BadAddress);
        }
        let size = size.next_multiple_of(PAGE);
        // El primer forat on càpiga, deixant sempre una pàgina lliure entre dues zones
        // perquè passar-se del final sigui un error.
        let mut start = USER.start;
        for region in &self.regions {
            if start + size < region.start.min(STACK_START - STACK_GUARD) {
                break;
            }
            start = (region.end() + PAGE).next_multiple_of(ALLOCATION_ALIGNMENT);
        }
        if start + size >= STACK_START - STACK_GUARD {
            return Err(Error::NoMemory);
        }
        self.map(start..start + size, Access::Data, |pages, access| {
            let mut region = Region::new(pages, access)?;
            region.is_allocation = true;
            Some(region)
        })?;
        Ok(start)
    }

    /// Desfà un `allocate`. Retorna `false` si `start` no en ve de cap.
    #[must_use]
    pub fn free(&mut self, start: usize) -> bool {
        let index = self.position(start);
        if !self
            .regions
            .get(index)
            .is_some_and(|region| region.start == start && region.is_allocation)
        {
            return false;
        }
        let region = self.regions.remove(index);
        for page in (region.start..region.end()).step_by(PAGE) {
            if let Some(table) = self.table(page) {
                table.set(mmu::page_index(page), 0);
            }
        }
        // El programa pot haver passat per qualsevol nucli: tots (`is`) n'han d'oblidar
        // les traduccions abans que s'alliberi la memòria.
        // SAFETY: el programa no s'executa mentre la seva tasca és aquí.
        unsafe {
            asm!("dsb ishst", options(nostack));
            for page in (region.start..region.end()).step_by(PAGE) {
                let operand = ((self.asid.0 as usize) << 48) | (page / PAGE);
                asm!("tlbi vae1is, {}", in(reg) operand, options(nostack));
            }
            asm!("dsb ish", "isb", options(nostack));
        }
        true
    }

    /// Copia a `buffer` memòria del programa. Retorna `false`, sense copiar res, si no
    /// és tota de la mateixa zona.
    #[must_use]
    pub fn read(&self, address: usize, buffer: &mut [u8]) -> bool {
        if buffer.is_empty() {
            return true; // l'adreça no compta
        }
        let Some((_, source)) = self.find(address, buffer.len()) else {
            return false;
        };
        // SAFETY: tot el tros és dins de la zona, i el programa no s'executa mentre
        // la seva tasca és aquí.
        unsafe { ptr::copy_nonoverlapping(source, buffer.as_mut_ptr(), buffer.len()) };
        true
    }

    /// Copia `data` a la memòria del programa. Retorna `false`, sense copiar res, si no
    /// és tota de la mateixa zona o si el programa tampoc no hi podria escriure.
    #[must_use]
    pub fn write(&mut self, address: usize, data: &[u8]) -> bool {
        if data.is_empty() {
            return true;
        }
        let Some((Access::Data, destination)) = self.find(address, data.len()) else {
            return false;
        };
        // SAFETY: com a `read`.
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len()) };
        true
    }

    /// Indica si l'adreça és a l'espai que es deixa lliure sota la pila.
    pub fn is_stack_guard(address: usize) -> bool {
        (STACK_START - STACK_GUARD..STACK_START).contains(&address)
    }

    /// Permisos de `size` bytes del programa i on són per al kernel, si són tots de la
    /// mateixa zona.
    fn find(&self, address: usize, size: usize) -> Option<(Access, *mut u8)> {
        let end = address.checked_add(size)?;
        let region = self.regions.get(self.position(address))?;
        // SAFETY: l'adreça és dins de la zona.
        (region.start <= address && end <= region.end()).then(|| unsafe {
            let memory = region.memory.add(address - region.start);
            (region.access, memory)
        })
    }

    /// Posició a `regions` de la primera zona que acaba més enllà d'`address`.
    fn position(&self, address: usize) -> usize {
        self.regions
            .partition_point(|region| region.end() <= address)
    }

    /// Mapeja la zona que crea `create`. `pages` ha d'estar lliure. Si falla, el
    /// programa no hi nota cap canvi.
    fn map(
        &mut self,
        pages: Range<usize>,
        access: Access,
        create: impl FnOnce(Range<usize>, Access) -> Option<Region>,
    ) -> Result<(), Error> {
        // Primer tot el que pot fallar.
        self.regions.try_reserve(1).map_err(|_| Error::NoMemory)?;
        for block in (pages.start & !(BLOCK - 1)..pages.end).step_by(BLOCK) {
            self.create_table(block)?;
        }
        let region = create(pages.clone(), access).ok_or(Error::NoMemory)?;

        let attributes = match access {
            Access::Code => mmu::USER_CODE,
            Access::Constants => mmu::USER_CONSTANTS,
            Access::Data => mmu::USER_DATA,
        };
        for page in pages.clone().step_by(PAGE) {
            let physical = region.memory as usize + (page - pages.start);
            if let Some(table) = self.table(page) {
                let descriptor = physical as u64 | attributes | PAGE_ENTRY;
                table.set(mmu::page_index(page), descriptor);
            }
        }
        // SAFETY: només espera que es puguin veure les entrades. No cal invalidar
        // res: les que no eren vàlides no es guarden mai a la TLB.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        self.regions.insert(self.position(pages.start), region);
        Ok(())
    }

    /// Taula de nivell 3 d'una adreça, si existeix.
    fn table(&self, address: usize) -> Option<&Table> {
        let position = self.table_position(address).ok()?;
        Some(&self.level3[position].1)
    }

    /// Crea la taula de nivell 3 d'una adreça, si encara no hi és.
    fn create_table(&mut self, address: usize) -> Result<(), Error> {
        let Err(position) = self.table_position(address) else {
            return Ok(());
        };
        self.level3.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let table = Table::allocate().ok_or(Error::NoMemory)?;
        // SAFETY: els zeros han de ser visibles abans que s'hi pugui arribar.
        unsafe { asm!("dsb ishst", options(nostack)) };
        let index = (address - USER.start) / BLOCK;
        self.level2.set(index, table.address() | TABLE);
        self.level3.insert(position, (index, table));
        Ok(())
    }

    /// Posició a `level3` de la taula d'una adreça o, si no hi és, on hauria d'anar.
    fn table_position(&self, address: usize) -> Result<usize, usize> {
        let index = (address - USER.start) / BLOCK;
        self.level3
            .binary_search_by_key(&index, |(index, _)| *index)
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
    access: Access,
    /// Si ve d'`allocate`, i per tant el programa la pot tornar.
    is_allocation: bool,
}

// SAFETY: la memòria és seva, i cap altra tasca no hi accedeix.
unsafe impl Send for Region {}

impl Region {
    /// Reserva memòria plena de zeros: no hi pot quedar res d'un altre programa.
    fn new(pages: Range<usize>, access: Access) -> Option<Self> {
        let layout = Layout::from_size_align(pages.len(), PAGE).ok()?;
        let memory = heap::allocate_for_program(layout);
        // `then` i no `then_some`: si no hi ha memòria no s'ha de crear cap `Region`,
        // perquè en descartar-la s'alliberaria l'adreça 0.
        (!memory.is_null()).then(|| Self {
            start: pages.start,
            memory,
            layout,
            access,
            is_allocation: false,
        })
    }

    fn end(&self) -> usize {
        self.start + self.layout.size()
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: ve de `new`, i `AddressSpace` ja n'ha tret les traduccions.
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
