//! Arrencada i aturada dels quatre nuclis.
//!
//! El firmware deixa els nuclis 1-3 esperant una adreça on saltar, a la primera
//! pàgina de la RAM. Com que la MMU no la mapeja, es fa en dos passos:
//!
//! 1. `capture`, amb la MMU apagada: salten a `secondary_entry` (`boot.s`), que
//!    els prepara i els deixa esperant dins del kernel, encara sense caches.
//! 2. `start`, amb la MMU activa al nucli 0: activen la seva i entren a Rust.

use crate::{irq, mmu, sched, timer};
use core::{
    arch::asm,
    sync::atomic::{
        AtomicU64, AtomicUsize,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
};

pub const CORES: usize = 4;

/// On l'armstub del firmware busca l'adreça de salt del nucli 0; les dels altres
/// venen a continuació.
const SPIN_TABLE: usize = 0xD8;

const START_TIMEOUT_MS: u64 = 500;

unsafe extern "C" {
    // Definits a boot.s.
    fn secondary_entry();
    static secondary_release: AtomicU64;
}

/// Nuclis que ja executen Rust, sense comptar el 0.
static ONLINE: AtomicUsize = AtomicUsize::new(0);

/// Nucli que ha tingut un error fatal, més 1. 0: cap.
static FATAL: AtomicUsize = AtomicUsize::new(0);

/// Número del nucli que executa la crida (0-3).
pub fn core_id() -> usize {
    let mpidr: usize;
    // SAFETY: només llegeix un registre de sistema.
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack)) };
    mpidr & 0x3
}

/// Pas 1. S'ha de cridar abans de `mmu::init`.
pub fn capture() {
    for core in 1..CORES {
        let slot = (SPIN_TABLE + core * size_of::<usize>()) as *mut usize;
        // SAFETY: és l'adreça que consulta l'armstub, i amb la MMU apagada
        // l'escriptura va directament a la RAM.
        unsafe { slot.write_volatile(secondary_entry as *const () as usize) };
    }
    // SAFETY: només espera les escriptures i desperta els nuclis.
    unsafe { asm!("dsb sy", "sev", options(nostack)) };
}

/// Pas 2. Engega els nuclis capturats, que passen a executar tasques. Retorna quants
/// n'hi ha en marxa, comptant el 0. Cal que la MMU estigui activa.
pub fn start() -> usize {
    // SAFETY: els nuclis que esperen només el llegeixen. Ho fan sense cache, i
    // per això cal fer arribar el valor fins a la RAM (cvac).
    unsafe {
        secondary_release.store(1, Release);
        asm!(
            "dc cvac, {}",
            "dsb sy",
            "sev",
            in(reg) &raw const secondary_release,
            options(nostack)
        );
    }

    let deadline = timer::uptime_ms() + START_TIMEOUT_MS;
    while ONLINE.load(Acquire) < CORES - 1 && timer::uptime_ms() < deadline {
        core::hint::spin_loop();
    }
    ONLINE.load(Acquire) + 1
}

/// Hi salten els nuclis 1-3 des de `boot.s`, amb la MMU activa i pila pròpia.
#[unsafe(no_mangle)]
extern "C" fn secondary_main() -> ! {
    irq::init_core();
    timer::init();
    irq::enable();
    ONLINE.fetch_add(1, Release);
    sched::run()
}

/// Declara un error fatal en aquest nucli i atura els altres, perquè no tapin el
/// missatge. Retorna `false` si un altre nucli ja ho havia fet: llavors és
/// aquest el que s'ha d'aturar.
pub fn stop_others() -> bool {
    if !mmu::enabled() {
        return true; // encara no hi ha cap altre nucli en marxa
    }
    let me = core_id();
    match FATAL.compare_exchange(0, me + 1, AcqRel, Relaxed) {
        Ok(_) => {
            for core in (0..CORES).filter(|&core| core != me) {
                irq::send_stop(core);
            }
            true
        }
        // Un segon error mentre s'informava del primer.
        Err(owner) => owner == me + 1,
    }
}

/// Indica si aquest nucli està informant d'un error fatal.
pub fn is_fatal() -> bool {
    FATAL.load(Relaxed) == core_id() + 1
}
