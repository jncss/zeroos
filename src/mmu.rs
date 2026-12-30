//! MMU i caches.
//!
//! Mapa d'identitat (adreça virtual = física), tret de les piles de les tasques:
//!
//! | Adreces                   | Contingut                | Mapejat com a       |
//! |---------------------------|--------------------------|---------------------|
//! | 0x0000_0000 - 0x0000_0FFF | armstub, punters nuls    | res                 |
//! | 0x0000_1000 - 0x001F_FFFF | piles i kernel           | pàgines de 4 KB     |
//! | 0x0020_0000 - 0x1BFF_FFFF | RAM lliure               | normal, RW          |
//! | 0x1C00_0000 - 0x3EFF_FFFF | memòria de la GPU, forats| res                 |
//! | 0x3F00_0000 - 0x401F_FFFF | perifèrics               | dispositiu, RW      |
//! | 0x8000_0000 - 0xBFFF_FFFF | piles de les tasques     | pàgines de 4 KB     |
//!
//! De la memòria de la GPU només se'n mapeja el framebuffer, sense cache.

use crate::{lock::Lock, mmio, smp};
use alloc::alloc::alloc_zeroed;
use core::{
    alloc::Layout,
    arch::{asm, naked_asm},
    cell::UnsafeCell,
    ops::Range,
    slice,
};

const PAGE: usize = 4 << 10;
const BLOCK: usize = 2 << 20;
const GIB: usize = 1 << 30;

/// Final de la RAM de l'ARM: 512 MB menys gpu_mem de sd/config.txt.
pub const RAM_END: usize = (512 - 64) << 20;

/// Mida de la pila de cada tasca.
pub const STACK_SIZE: usize = 16 << 10;
/// Zona on es mapegen les piles de les tasques. Hi cap el doble de tota la RAM.
const STACKS: usize = 0x8000_0000;
const _: () = assert!(2 * RAM_END <= GIB);

// Descriptors de les taules.
const TABLE: u64 = 0b11; // nivells 1 i 2: apunta a una altra taula
const BLOCK_ENTRY: u64 = 0b01; // nivell 2: bloc de 2 MB
const PAGE_ENTRY: u64 = 0b11; // nivell 3: pàgina de 4 KB
const READ_ONLY: u64 = 1 << 7;
const INNER_SHAREABLE: u64 = 0b11 << 8;
const ACCESSED: u64 = 1 << 10;
const NO_EXEC_EL1: u64 = 1 << 53;
const NO_EXEC_EL0: u64 = 1 << 54;

// Tipus de memòria: índexs de MAIR_EL1 (bits 2-4 del descriptor).
const NORMAL: u64 = 0 << 2;
const DEVICE: u64 = 1 << 2;
const UNCACHED: u64 = 2 << 2;
/// 0: normal, write-back amb assignació. 1: dispositiu nGnRnE, el mateix
/// comportament que tenien els perifèrics amb la MMU apagada. 2: normal sense
/// cache, que agrupa les escriptures.
const MAIR: u64 = 0x44_00_FF;

const CODE: u64 = NORMAL | INNER_SHAREABLE | ACCESSED | NO_EXEC_EL0 | READ_ONLY;
const DATA: u64 = NORMAL | INNER_SHAREABLE | ACCESSED | NO_EXEC_EL0 | NO_EXEC_EL1;
const CONSTANTS: u64 = DATA | READ_ONLY;
const FRAMEBUFFER: u64 = UNCACHED | ACCESSED | NO_EXEC_EL0 | NO_EXEC_EL1;
const PERIPHERALS: u64 = DEVICE | ACCESSED | NO_EXEC_EL0 | NO_EXEC_EL1;

/// TTBR0 amb adreces de 32 bits i pàgines de 4 KB; el recorregut de les taules
/// passa per la cache. TTBR1 desactivat. Adreces físiques de 32 bits.
const TCR: u64 = 32 // T0SZ
    | 0b01 << 8 // IRGN0: write-back
    | 0b01 << 10 // ORGN0: write-back
    | 0b11 << 12 // SH0: inner shareable
    | 1 << 23; // EPD1

const SCTLR_MMU: u64 = 1 << 0;
const SCTLR_DATA_CACHE: u64 = 1 << 2;
const SCTLR_INSTRUCTION_CACHE: u64 = 1 << 12;
/// Res que es pugui escriure es pot executar.
const SCTLR_WXN: u64 = 1 << 19;

#[repr(C, align(4096))]
struct Table(UnsafeCell<[u64; 512]>);

// SAFETY: les estàtiques les escriu `init`, abans d'engegar els altres nuclis. Les
// de la zona de les piles, només qui té `TABLES_LOCK`.
unsafe impl Sync for Table {}

impl Table {
    const fn new() -> Self {
        Self(UnsafeCell::new([0; 512]))
    }

    fn set(&self, index: usize, descriptor: u64) {
        // SAFETY: vegeu `Sync`; l'accés a l'array comprova l'índex.
        unsafe { (&raw mut (*self.0.get())[index]).write_volatile(descriptor) };
    }

    fn get(&self, index: usize) -> u64 {
        // SAFETY: com a `set`.
        unsafe { (&raw const (*self.0.get())[index]).read_volatile() }
    }

    fn address(&self) -> u64 {
        self.0.get() as u64
    }
}

static LEVEL1: Table = Table::new();
/// Primer GB: RAM i perifèrics.
static LEVEL2_LOW: Table = Table::new();
/// Segon GB: controlador local.
static LEVEL2_LOCAL: Table = Table::new();
/// Primers 2 MB: piles i kernel.
static LEVEL3: Table = Table::new();
/// Tercer GB: piles de les tasques.
static LEVEL2_STACKS: Table = Table::new();

/// Protegeix les taules de la zona de les piles.
static TABLES_LOCK: Lock = Lock::new();

unsafe extern "C" {
    // Símbols de linker.ld: només en compta l'adreça.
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

/// Construeix les taules i activa la MMU i les caches del nucli 0. S'ha de cridar
/// un sol cop, abans d'activar les interrupcions i d'engegar els altres nuclis. `framebuffer` és la memòria de la pantalla, si n'hi ha.
pub fn init(framebuffer: Option<Range<usize>>) {
    build_tables(framebuffer);
    // SAFETY: les taules mapegen al mateix lloc el codi, la pila i els
    // perifèrics que ja es fan servir. Els altres nuclis encara esperen a
    // `secondary_entry`, amb les caches apagades.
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
        // La GPU no veu les caches de l'ARM: sense cache, el que s'hi dibuixa
        // surt a la pantalla de seguida.
        for block in (memory.start & !(BLOCK - 1)..memory.end).step_by(BLOCK) {
            LEVEL2_LOW.set(block / BLOCK, block as u64 | FRAMEBUFFER | BLOCK_ENTRY);
        }
    }
    LEVEL2_LOCAL.set(0, mmio::LOCAL as u64 | PERIPHERALS | BLOCK_ENTRY);

    LEVEL1.set(0, LEVEL2_LOW.address() | TABLE);
    LEVEL1.set(mmio::LOCAL / GIB, LEVEL2_LOCAL.address() | TABLE);
    LEVEL1.set(STACKS / GIB, LEVEL2_STACKS.address() | TABLE);
}

/// Permisos d'una pàgina dels primers 2 MB, o `None` si no s'ha de mapejar.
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

/// Indica si l'adreça és a la zona sense mapejar que hi ha sota la pila d'algun
/// nucli o d'alguna tasca.
pub fn is_stack_guard(address: usize) -> bool {
    let page = address & !(PAGE - 1);
    let core_guard = (0..smp::CORES)
        .any(|core| page == address_of!(__stack_guard) - core * address_of!(__core_stack_size));
    let task_guard =
        (STACKS..STACKS + GIB).contains(&address) && address % (2 * STACK_SIZE) < STACK_SIZE;
    core_guard || task_guard
}

/// Mapeja la pila d'una tasca a la zona de les piles i en retorna el límit
/// superior, o `None` si no hi ha memòria per a la taula. `memory` és un bloc de
/// `STACK_SIZE` bytes, alineat a la seva mida.
///
/// L'adreça es calcula a partir de la física: a cada bloc de la RAM li'n toca el
/// doble d'espai, i la meitat de sota queda sense mapejar. Així no cal portar cap
/// registre de quines estan ocupades.
pub fn map_stack(memory: usize) -> Option<usize> {
    let bottom = stack_bottom(memory);
    TABLES_LOCK.with(|| {
        let table = stack_table(bottom)?;
        for offset in (0..STACK_SIZE).step_by(PAGE) {
            let physical = (memory + offset) as u64;
            table.set(page_index(bottom + offset), physical | DATA | PAGE_ENTRY);
        }
        // SAFETY: només espera que tots els nuclis puguin veure les entrades. No
        // cal invalidar res: les entrades no vàlides no es guarden mai a la TLB.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        Some(bottom + STACK_SIZE)
    })
}

/// Desfà `map_stack`.
///
/// # Safety
/// Cap nucli no ha de fer servir la pila.
pub unsafe fn unmap_stack(memory: usize) {
    let bottom = stack_bottom(memory);
    TABLES_LOCK.with(|| {
        let Some(table) = stack_table(bottom) else {
            return;
        };
        for offset in (0..STACK_SIZE).step_by(PAGE) {
            table.set(page_index(bottom + offset), 0);
        }
        // Tots els nuclis (`is`) n'han d'oblidar la traducció abans que la memòria
        // es pugui tornar a fer servir.
        // SAFETY: ja no hi accedeix ningú.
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

fn page_index(address: usize) -> usize {
    address / PAGE % 512
}

/// Taula de nivell 3 que correspon a una adreça de la zona de les piles. La
/// primera vegada la crea; no s'alliberen mai. Cal tenir `TABLES_LOCK`.
fn stack_table(address: usize) -> Option<&'static Table> {
    let index = (address - STACKS) / BLOCK;
    let entry = LEVEL2_STACKS.get(index);
    if entry != 0 {
        // SAFETY: l'ha creada aquesta mateixa funció, i no s'allibera mai.
        return Some(unsafe { &*((entry & !(PAGE as u64 - 1)) as *const Table) });
    }
    // SAFETY: una taula plena de zeros és vàlida, i no mapeja res.
    let table = unsafe {
        alloc_zeroed(Layout::new::<Table>())
            .cast::<Table>()
            .as_ref()?
    };
    // SAFETY: els zeros han de ser visibles abans que s'hi pugui arribar.
    unsafe { asm!("dsb ishst", options(nostack)) };
    LEVEL2_STACKS.set(index, table.address() | TABLE);
    Some(table)
}

/// Codi i constants del kernel, que són iguals que al fitxer d'on s'ha carregat.
pub fn kernel_image() -> &'static [u8] {
    let start = address_of!(_start);
    // SAFETY: està mapejat com a només de lectura.
    unsafe { slice::from_raw_parts(start as *const u8, address_of!(__rodata_end) - start) }
}

/// Indica si el nucli actual té la MMU activa.
pub fn enabled() -> bool {
    let sctlr: u64;
    // SAFETY: només llegeix un registre de sistema.
    unsafe { asm!("mrs {}, sctlr_el1", out(reg) sctlr, options(nomem, nostack)) };
    sctlr & SCTLR_MMU != 0
}

/// Descarta de les caches tota la memòria que fa servir el kernel. Fins ara s'ha
/// escrit directament a la RAM, i una línia antiga ho podria tapar: cal invalidar
/// (ivac) i no netejar, perquè la còpia bona és la de la RAM.
///
/// # Safety
/// Cap nucli no pot tenir encara les caches activades.
unsafe fn invalidate_kernel_memory() {
    // SAFETY: ho garanteix qui crida.
    unsafe {
        asm!(
            "dsb sy",
            "mrs {line}, ctr_el0",              // DminLine: log2 de paraules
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

/// Activa la MMU i les caches del nucli actual amb les taules ja construïdes.
///
/// La fan servir tots els nuclis. Els nuclis 1-3 la criden des de `boot.s` quan
/// encara no tenen pila: per això és `naked` i només toca x0 i x1.
///
/// L'armstub del firmware ja ha posat el bit SMPEN a cada nucli, sense el qual
/// l'A53 no manté la coherència de les caches.
///
/// # Safety
/// Les taules han d'estar construïdes i mapejar el codi actual a la mateixa
/// adreça.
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
