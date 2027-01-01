//! Address space of a program: the memory it sees and with which permissions.
//!
//! All programs use the same addresses, those in `USER`, but each one has its own memory
//! there. The TLB tells them apart by the ASID, an 8-bit number: this way it does not
//! have to be flushed every time the task changes.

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

/// Program area: the last GiB of the 32-bit addresses. Must match
/// programs/program.ld.
pub const USER: Range<usize> = 3 * GIB..4 * GIB;

const STACK_SIZE: usize = 64 << 10;
/// The stack goes at the very end of the area.
const STACK_START: usize = USER.end - STACK_SIZE;
/// Space always left free below the stack, so that overflowing it is an error.
const STACK_GUARD: usize = 1 << 20;

/// Regions requested by the program start at multiples of this (see `abi`).
const ALLOCATION_ALIGNMENT: usize = 64 << 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    NoMemory,
    /// Outside `USER`, empty or on top of another region.
    BadAddress,
    /// There are already 255 programs running.
    TooMany,
}

/// What the program can do with it. Nothing can be both written and executed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    Code,
    Constants,
    Data,
}

pub struct AddressSpace {
    /// Sorted by address, and with none overlapping.
    regions: Vec<Region>,
    level1: Box<Table>,
    level2: Box<Table>,
    /// The level 3 tables, which cover 2 MiB each, with their position in `level2`, by which
    /// they are sorted.
    level3: Vec<(usize, Box<Table>)>,
    asid: Asid,
}

impl AddressSpace {
    /// Space with only the stack.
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

    /// Value of TTBR0 to use it.
    pub fn tables(&self) -> u64 {
        self.level1.address() | (self.asid.0 as u64) << 48
    }

    /// Bytes of memory that the program has.
    pub fn size(&self) -> usize {
        let sizes = self.regions.iter().map(|region| region.layout.size());
        sizes.sum()
    }

    /// Adds a segment of the program: `size` bytes from `start`, which begin with a copy of
    /// `data` and go on with zeros. It is rounded to whole pages.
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
            // SAFETY: `data` fits in the region, which is new and nobody sees yet.
            unsafe {
                ptr::copy_nonoverlapping(data.as_ptr(), region.memory.add(offset), data.len());
            }
            if access == Access::Code {
                mmu::sync_code(region.memory as usize, region.layout.size());
            }
            Some(region)
        })
    }

    /// Gives the program `size` bytes of new memory, full of zeros, and returns their
    /// address.
    pub fn allocate(&mut self, size: usize) -> Result<usize, Error> {
        if size == 0 || size > USER.len() {
            return Err(Error::BadAddress);
        }
        let size = size.next_multiple_of(PAGE);
        // The first gap where it fits, always leaving a free page between two regions so
        // that running past the end is an error.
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

    /// Undoes an `allocate`. Returns `false` if `start` does not come from one.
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
        // The program may have run on any core: all of them (`is`) must forget its
        // translations before the memory is freed. SAFETY: the program does not run while
        // its task is here.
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

    /// Copies memory of the program to `buffer`. Returns `false`, without copying
    /// anything, if it is not all in the same region.
    #[must_use]
    pub fn read(&self, address: usize, buffer: &mut [u8]) -> bool {
        if buffer.is_empty() {
            return true; // the address does not matter
        }
        let Some((_, source)) = self.find(address, buffer.len()) else {
            return false;
        };
        // SAFETY: the whole piece is inside the region, and the program does not run
        // while its task is here.
        unsafe { ptr::copy_nonoverlapping(source, buffer.as_mut_ptr(), buffer.len()) };
        true
    }

    /// Copies `data` to the memory of the program. Returns `false`, without copying
    /// anything, if it is not all in the same region or if the program could not write
    /// there either.
    #[must_use]
    pub fn write(&mut self, address: usize, data: &[u8]) -> bool {
        if data.is_empty() {
            return true;
        }
        let Some((Access::Data, destination)) = self.find(address, data.len()) else {
            return false;
        };
        // SAFETY: as in `read`.
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len()) };
        true
    }

    /// Tells whether the address is in the space left free below the stack.
    pub fn is_stack_guard(address: usize) -> bool {
        (STACK_START - STACK_GUARD..STACK_START).contains(&address)
    }

    /// Permissions of `size` bytes of the program and where they are for the kernel, if
    /// they are all in the same region.
    fn find(&self, address: usize, size: usize) -> Option<(Access, *mut u8)> {
        let end = address.checked_add(size)?;
        let region = self.regions.get(self.position(address))?;
        // SAFETY: the address is inside the region.
        (region.start <= address && end <= region.end()).then(|| unsafe {
            let memory = region.memory.add(address - region.start);
            (region.access, memory)
        })
    }

    /// Position in `regions` of the first region that ends beyond `address`.
    fn position(&self, address: usize) -> usize {
        self.regions
            .partition_point(|region| region.end() <= address)
    }

    /// Maps the region created by `create`. `pages` must be free. If it fails, the
    /// program does not notice any change.
    fn map(
        &mut self,
        pages: Range<usize>,
        access: Access,
        create: impl FnOnce(Range<usize>, Access) -> Option<Region>,
    ) -> Result<(), Error> {
        // First, everything that can fail.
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
        // SAFETY: it only waits until the entries can be seen. Nothing needs to be
        // invalidated: those that were not valid are never kept in the TLB.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        self.regions.insert(self.position(pages.start), region);
        Ok(())
    }

    /// Level 3 table for an address, if it exists.
    fn table(&self, address: usize) -> Option<&Table> {
        let position = self.table_position(address).ok()?;
        Some(&self.level3[position].1)
    }

    /// Creates the level 3 table for an address, if it is not there yet.
    fn create_table(&mut self, address: usize) -> Result<(), Error> {
        let Err(position) = self.table_position(address) else {
            return Ok(());
        };
        self.level3.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let table = Table::allocate().ok_or(Error::NoMemory)?;
        // SAFETY: the zeros must be visible before the table can be reached.
        unsafe { asm!("dsb ishst", options(nostack)) };
        let index = (address - USER.start) / BLOCK;
        self.level2.set(index, table.address() | TABLE);
        self.level3.insert(position, (index, table));
        Ok(())
    }

    /// Position in `level3` of the table for an address or, if it is not there, where it
    /// should go.
    fn table_position(&self, address: usize) -> Result<usize, usize> {
        let index = (address - USER.start) / BLOCK;
        self.level3
            .binary_search_by_key(&index, |(index, _)| *index)
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // No core has the tables active. All of them (`is`) must forget the translations
        // before the memory and the ASID are freed. SAFETY: invalidating the TLB is
        // always safe.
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

/// Contiguous memory region, both for the program and for the kernel.
struct Region {
    /// Address seen by the program.
    start: usize,
    /// The same memory, at the address seen by the kernel. It is not a `Box` because the
    /// program modifies it without the compiler knowing.
    memory: *mut u8,
    layout: Layout,
    access: Access,
    /// Whether it comes from `allocate`, and so the program can give it back.
    is_allocation: bool,
}

// SAFETY: it owns the memory, and no other task accesses it.
unsafe impl Send for Region {}

impl Region {
    /// Allocates memory full of zeros: nothing from another program can be left in it.
    fn new(pages: Range<usize>, access: Access) -> Option<Self> {
        let layout = Layout::from_size_align(pages.len(), PAGE).ok()?;
        let memory = heap::allocate_for_program(layout);
        // `then` and not `then_some`: if there is no memory no `Region` must be created,
        // because dropping it would free address 0.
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
        // SAFETY: it comes from `new`, and `AddressSpace` has already removed its
        // translations.
        unsafe { dealloc(self.memory, self.layout) };
    }
}

/// Number that identifies the address space in the TLB. 0 is that of the kernel.
struct Asid(u8);

/// One bit per ASID: 1 if it is in use.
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
