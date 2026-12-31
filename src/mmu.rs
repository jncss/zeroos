//! MMU and caches.
//!
//! Identity map (virtual address = physical), except for the task stacks:
//!
//! | Addresses                 | Content                  | Mapped as           |
//! |---------------------------|--------------------------|---------------------|
//! | 0x0000_0000 - 0x0000_0FFF | armstub, null pointers   | nothing             |
//! | 0x0000_1000 - 0x001F_FFFF | stacks and kernel        | 4 KB pages          |
//! | 0x0020_0000 - 0x1BFF_FFFF | free RAM                 | normal, RW          |
//! | 0x1C00_0000 - 0x3EFF_FFFF | GPU memory, holes        | nothing             |
//! | 0x3F00_0000 - 0x401F_FFFF | peripherals              | device, RW          |
//! | 0x8000_0000 - 0xBFFF_FFFF | task stacks              | 4 KB pages          |
//! | 0xC000_0000 - 0xFFFF_FFFF | program (`space.rs`)     | 4 KB pages          |
//!
//! Each program has its own level 1 table, which only differs from that of the kernel in
//! the last GB. The rest is there, but programs cannot access it.
//!
//! Of the GPU memory, only the framebuffer is mapped, uncached.

use crate::{heap, lock::Lock, mmio, smp, space};
use alloc::boxed::Box;
use core::{
    alloc::Layout,
    arch::{asm, naked_asm},
    cell::UnsafeCell,
    ops::Range,
    slice,
};

pub const PAGE: usize = 4 << 10;
pub const BLOCK: usize = 2 << 20;
pub const GIB: usize = 1 << 30;

/// End of the ARM RAM: 512 MB minus gpu_mem in sd/config.txt.
pub const RAM_END: usize = (512 - 64) << 20;

/// Size of the stack of each task.
pub const STACK_SIZE: usize = 16 << 10;
/// Area where task stacks are mapped. Twice the whole RAM fits in it.
const STACKS: usize = 0x8000_0000;
const _: () = assert!(2 * RAM_END <= GIB);

// Table descriptors.
pub const TABLE: u64 = 0b11; // levels 1 and 2: points to another table
const BLOCK_ENTRY: u64 = 0b01; // level 2: 2 MB block
pub const PAGE_ENTRY: u64 = 0b11; // level 3: 4 KB page
const USER: u64 = 1 << 6; // accessible from EL0
const READ_ONLY: u64 = 1 << 7;
const INNER_SHAREABLE: u64 = 0b11 << 8;
const ACCESSED: u64 = 1 << 10;
/// The translation is only valid for the active ASID.
const NOT_GLOBAL: u64 = 1 << 11;
const NO_EXEC_EL1: u64 = 1 << 53;
const NO_EXEC_EL0: u64 = 1 << 54;

// Memory types: indexes into MAIR_EL1 (bits 2-4 of the descriptor).
const NORMAL: u64 = 0 << 2;
const DEVICE: u64 = 1 << 2;
const UNCACHED: u64 = 2 << 2;
/// 0: normal, write-back with allocation. 1: device nGnRnE, the same behavior that
/// peripherals had with the MMU off. 2: normal uncached, which gathers writes.
const MAIR: u64 = 0x44_00_FF;

const CODE: u64 = NORMAL | INNER_SHAREABLE | ACCESSED | NO_EXEC_EL0 | READ_ONLY;
const DATA: u64 = NORMAL | INNER_SHAREABLE | ACCESSED | NO_EXEC_EL0 | NO_EXEC_EL1;
const CONSTANTS: u64 = DATA | READ_ONLY;
const FRAMEBUFFER: u64 = UNCACHED | ACCESSED | NO_EXEC_EL0 | NO_EXEC_EL1;
const PERIPHERALS: u64 = DEVICE | ACCESSED | NO_EXEC_EL0 | NO_EXEC_EL1;

pub const USER_CODE: u64 =
    NORMAL | INNER_SHAREABLE | ACCESSED | NOT_GLOBAL | USER | NO_EXEC_EL1 | READ_ONLY;
pub const USER_CONSTANTS: u64 = USER_CODE | NO_EXEC_EL0;
pub const USER_DATA: u64 = USER_CONSTANTS & !READ_ONLY;

/// TTBR0 with 32-bit addresses and 4 KB pages; table walks go through the cache. TTBR1
/// disabled. 32-bit physical addresses.
const TCR: u64 = 32 // T0SZ
    | 0b01 << 8 // IRGN0: write-back
    | 0b01 << 10 // ORGN0: write-back
    | 0b11 << 12 // SH0: inner shareable
    | 1 << 23; // EPD1

const SCTLR_MMU: u64 = 1 << 0;
const SCTLR_DATA_CACHE: u64 = 1 << 2;
const SCTLR_INSTRUCTION_CACHE: u64 = 1 << 12;
/// Nothing that can be written can be executed.
const SCTLR_WXN: u64 = 1 << 19;

#[repr(C, align(4096))]
pub struct Table(UnsafeCell<[u64; 512]>);

// SAFETY: statics are written by `init`, before starting the other cores. Those of the
// stack area, only by whoever holds `TABLES_LOCK`, and those of the programs, only by the
// task that prepares them.
unsafe impl Sync for Table {}

impl Table {
    const fn new() -> Self {
        Self(UnsafeCell::new([0; 512]))
    }

    /// New table, which maps nothing. `None` if there is not enough memory.
    pub fn allocate() -> Option<Box<Self>> {
        // SAFETY: a table full of zeros is valid, and it comes from the allocator with the
        // `Layout` that `Box` will use to free it.
        unsafe {
            let table = heap::allocate_for_program(Layout::new::<Self>()).cast::<Self>();
            (!table.is_null()).then(|| Box::from_raw(table))
        }
    }

    pub fn set(&self, index: usize, descriptor: u64) {
        // SAFETY: see `Sync`; indexing the array checks the index.
        unsafe { (&raw mut (*self.0.get())[index]).write_volatile(descriptor) };
    }

    pub fn get(&self, index: usize) -> u64 {
        // SAFETY: as in `set`.
        unsafe { (&raw const (*self.0.get())[index]).read_volatile() }
    }

    pub fn address(&self) -> u64 {
        self.0.get() as u64
    }
}

static LEVEL1: Table = Table::new();
/// First GB: RAM and peripherals.
static LEVEL2_LOW: Table = Table::new();
/// Second GB: local controller.
static LEVEL2_LOCAL: Table = Table::new();
/// First 2 MB: stacks and kernel.
static LEVEL3: Table = Table::new();
/// Third GB: task stacks.
static LEVEL2_STACKS: Table = Table::new();

/// Protects the tables of the stack area.
static TABLES_LOCK: Lock = Lock::new();

unsafe extern "C" {
    // Symbols from linker.ld: only their address matters.
    static _start: u8;
    static __text_end: u8;
    static __rodata_end: u8;
    static __bss_end: u8;
    static __stack_guard: u8;
    static __core_stack_size: u8;
    static __ram_used_start: u8;
}

macro_rules! address_of {
    ($symbol:ident) => {
        &raw const $symbol as usize
    };
}

/// Builds the tables and enables the MMU and the caches of core 0. Must be called only
/// once, before enabling interrupts and starting the other cores. `framebuffer` is the
/// memory of the screen, if there is one.
pub fn init(framebuffer: Option<Range<usize>>) {
    build_tables(framebuffer);
    // SAFETY: the tables map the code, the stack and the peripherals already in use to the
    // same place. The other cores are still waiting in `secondary_entry`, with their caches
    // off.
    unsafe {
        invalidate_kernel_memory();
        mmu_enable();
    }
}

fn build_tables(framebuffer: Option<Range<usize>>) {
    for index in 0..512 {
        let page = index * PAGE;
        if let Some(attributes) = first_block_attributes(page) {
            LEVEL3.set(index, page as u64 | attributes | PAGE_ENTRY);
        }
    }

    LEVEL2_LOW.set(0, LEVEL3.address() | TABLE);
    for block in (BLOCK..RAM_END).step_by(BLOCK) {
        LEVEL2_LOW.set(block / BLOCK, block as u64 | DATA | BLOCK_ENTRY);
    }
    for block in (mmio::PERIPHERAL_BASE..GIB).step_by(BLOCK) {
        LEVEL2_LOW.set(block / BLOCK, block as u64 | PERIPHERALS | BLOCK_ENTRY);
    }
    if let Some(memory) = framebuffer {
        // The GPU does not see the ARM caches: uncached, what is drawn shows up on the
        // screen right away.
        for block in (memory.start & !(BLOCK - 1)..memory.end).step_by(BLOCK) {
            LEVEL2_LOW.set(block / BLOCK, block as u64 | FRAMEBUFFER | BLOCK_ENTRY);
        }
    }
    LEVEL2_LOCAL.set(0, mmio::LOCAL as u64 | PERIPHERALS | BLOCK_ENTRY);

    LEVEL1.set(0, LEVEL2_LOW.address() | TABLE);
    LEVEL1.set(mmio::LOCAL / GIB, LEVEL2_LOCAL.address() | TABLE);
    LEVEL1.set(STACKS / GIB, LEVEL2_STACKS.address() | TABLE);
}

/// Permissions of a page in the first 2 MB, or `None` if it must not be mapped.
fn first_block_attributes(page: usize) -> Option<u64> {
    if page == 0 || is_stack_guard(page) {
        None
    } else if (address_of!(_start)..address_of!(__text_end)).contains(&page) {
        Some(CODE)
    } else if (address_of!(__text_end)..address_of!(__rodata_end)).contains(&page) {
        Some(CONSTANTS)
    } else {
        Some(DATA)
    }
}

/// Tells whether the address is in the unmapped area below the stack of some core or some
/// task.
pub fn is_stack_guard(address: usize) -> bool {
    let page = address & !(PAGE - 1);
    let core_guard = (0..smp::CORES)
        .any(|core| page == address_of!(__stack_guard) - core * address_of!(__core_stack_size));
    let task_guard =
        (STACKS..STACKS + GIB).contains(&address) && address % (2 * STACK_SIZE) < STACK_SIZE;
    core_guard || task_guard
}

/// Maps the stack of a task in the stack area and returns its upper limit, or `None` if
/// there is no memory for the table. `memory` is a block of `STACK_SIZE` bytes, aligned
/// to its size.
///
/// The address is computed from the physical one: each block of RAM gets twice its space,
/// and the lower half is left unmapped. This way there is no need to keep track of which
/// ones are in use.
pub fn map_stack(memory: usize) -> Option<usize> {
    let bottom = stack_bottom(memory);
    TABLES_LOCK.with(|| {
        let table = stack_table(bottom)?;
        for offset in (0..STACK_SIZE).step_by(PAGE) {
            let physical = (memory + offset) as u64;
            table.set(page_index(bottom + offset), physical | DATA | PAGE_ENTRY);
        }
        // SAFETY: it only waits until all cores can see the entries. Nothing needs to be
        // invalidated: invalid entries are never kept in the TLB.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        Some(bottom + STACK_SIZE)
    })
}

/// Undoes `map_stack`.
///
/// # Safety
/// No core must be using the stack.
pub unsafe fn unmap_stack(memory: usize) {
    let bottom = stack_bottom(memory);
    TABLES_LOCK.with(|| {
        let Some(table) = stack_table(bottom) else {
            return;
        };
        for offset in (0..STACK_SIZE).step_by(PAGE) {
            table.set(page_index(bottom + offset), 0);
        }
        // All cores (`is`) must forget its translation before the memory can be used
        // again.
        // SAFETY: nobody accesses it anymore.
        unsafe {
            asm!("dsb ishst", options(nostack));
            for offset in (0..STACK_SIZE).step_by(PAGE) {
                asm!("tlbi vaae1is, {}", in(reg) (bottom + offset) / PAGE, options(nostack));
            }
            asm!("dsb ish", "isb", options(nostack));
        }
    });
}

fn stack_bottom(memory: usize) -> usize {
    STACKS + 2 * memory + STACK_SIZE
}

/// Position of an address in its level 3 table.
pub fn page_index(address: usize) -> usize {
    address / PAGE % 512
}

/// Level 3 table for an address in the stack area. It is created the first time; they are
/// never freed. `TABLES_LOCK` must be held.
fn stack_table(address: usize) -> Option<&'static Table> {
    let index = (address - STACKS) / BLOCK;
    let entry = LEVEL2_STACKS.get(index);
    if entry != 0 {
        // SAFETY: it was created by this same function, and is never freed.
        return Some(unsafe { &*((entry & !(PAGE as u64 - 1)) as *const Table) });
    }
    let table = Box::leak(Table::allocate()?);
    // SAFETY: the zeros must be visible before the table can be reached.
    unsafe { asm!("dsb ishst", options(nostack)) };
    LEVEL2_STACKS.set(index, table.address() | TABLE);
    Some(table)
}

/// Value of TTBR0 for tasks that do not run any program.
pub fn kernel_tables() -> u64 {
    LEVEL1.address()
}

/// Copies what is in the kernel's level 1 table to that of a program. It never changes
/// after `init`.
pub fn copy_kernel_entries(level1: &Table) {
    for index in 0..space::USER.start / GIB {
        level1.set(index, LEVEL1.get(index));
    }
}

/// Makes the current core translate addresses with other tables.
///
/// # Safety
/// `tables` must be `kernel_tables` or come from an `AddressSpace`, which must last until
/// others are activated.
pub unsafe fn activate(tables: u64) {
    // SAFETY: all tables map the kernel to the same place. The ASID, which is in the high
    // part of the register, changes at the same time as the address.
    unsafe {
        let current: u64;
        asm!("mrs {}, ttbr0_el1", out(reg) current, options(nomem, nostack));
        if current != tables {
            asm!("msr ttbr0_el1, {}", "isb", in(reg) tables, options(nostack));
        }
    }
}

/// Lets the four cores execute the code just written to `start..start + size`: the
/// instruction cache does not see the data cache.
pub fn sync_code(start: usize, size: usize) {
    const LINE: usize = 64;
    // SAFETY: cleaning the caches does not change the content of memory. `civac` and not
    // `cvau` because of A53 erratum 855873.
    unsafe {
        for line in (start & !(LINE - 1)..start + size).step_by(LINE) {
            asm!("dc civac, {}", in(reg) line, options(nostack));
        }
        asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack));
    }
}

/// Code and constants of the kernel, which are identical to the file it was loaded from.
pub fn kernel_image() -> &'static [u8] {
    let start = address_of!(_start);
    // SAFETY: it is mapped as read-only.
    unsafe { slice::from_raw_parts(start as *const u8, address_of!(__rodata_end) - start) }
}

/// Tells whether the current core has the MMU enabled.
pub fn enabled() -> bool {
    let sctlr: u64;
    // SAFETY: it only reads a system register.
    unsafe { asm!("mrs {}, sctlr_el1", out(reg) sctlr, options(nomem, nostack)) };
    sctlr & SCTLR_MMU != 0
}

/// Discards from the caches all the memory used by the kernel. Until now it has been
/// written directly to RAM, and an old line could hide it: it must be invalidated (ivac)
/// and not cleaned, because the good copy is the one in RAM.
///
/// # Safety
/// No core can have its caches enabled yet.
unsafe fn invalidate_kernel_memory() {
    // SAFETY: guaranteed by the caller.
    unsafe {
        asm!(
            "dsb sy",
            "mrs {line}, ctr_el0",              // DminLine: log2 of words
            "ubfx {line}, {line}, #16, #4",
            "mov {tmp}, #4",
            "lsl {line}, {tmp}, {line}",
            "2: dc ivac, {address}",
            "add {address}, {address}, {line}",
            "cmp {address}, {end}",
            "b.lo 2b",
            "dsb sy",
            line = out(reg) _,
            tmp = out(reg) _,
            address = inout(reg) address_of!(__ram_used_start) => _,
            end = in(reg) address_of!(__bss_end),
            options(nostack)
        )
    };
}

/// Enables the MMU and the caches of the current core with the tables already built.
///
/// It is used by all cores. Cores 1-3 call it from `boot.s` when they still have no stack:
/// that is why it is `naked` and only touches x0 and x1.
///
/// The firmware's armstub has already set the SMPEN bit on each core, without which the A53
/// does not keep the caches coherent.
///
/// # Safety
/// The tables must be built and map the current code to the same address.
#[unsafe(no_mangle)]
#[unsafe(naked)]
unsafe extern "C" fn mmu_enable() {
    naked_asm!(
        "ic iallu",
        "tlbi vmalle1",
        "dsb sy",
        "isb",
        "ldr x0, ={mair}",
        "msr mair_el1, x0",
        "ldr x0, ={tcr}",
        "msr tcr_el1, x0",
        "ldr x0, ={level1}",
        "msr ttbr0_el1, x0",
        "isb",
        "mrs x0, sctlr_el1",
        "ldr x1, ={flags}",
        "orr x0, x0, x1",
        "msr sctlr_el1, x0",
        "isb",
        "ret",
        ".ltorg",
        mair = const MAIR,
        tcr = const TCR,
        level1 = sym LEVEL1,
        flags = const SCTLR_MMU | SCTLR_DATA_CACHE | SCTLR_INSTRUCTION_CACHE | SCTLR_WXN,
    )
}
