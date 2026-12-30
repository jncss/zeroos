//! Temps amb el comptador i el timer genèrics de l'ARM.

use crate::smp;
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// Interrupcions del timer per segon, a cada nucli.
pub const TICK_HZ: u64 = 100;

/// Un comptador per nucli. Cadascun només l'escriu el seu nucli, a
/// `on_interrupt`: per això n'hi ha prou amb `load` i `store`.
static TICKS: [AtomicU64; smp::CORES] = [const { AtomicU64::new(0) }; smp::CORES];

fn frequency() -> u64 {
    let hz: u64;
    // SAFETY: només llegeix un registre de sistema.
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) hz, options(nomem, nostack)) };
    hz
}

/// Valor actual del comptador, igual per a tots els nuclis.
pub fn now() -> u64 {
    let t: u64;
    // SAFETY: només llegeix un registre de sistema; l'isb evita lectures avançades.
    unsafe { asm!("isb", "mrs {}, cntpct_el0", out(reg) t, options(nostack)) };
    t
}

/// Engega la interrupció periòdica del nucli actual.
pub fn init() {
    let first = now() + frequency() / TICK_HZ;
    // SAFETY: programa el timer físic d'EL1; ENABLE=1, IMASK=0.
    unsafe {
        asm!(
            "msr cntp_cval_el0, {}",
            "msr cntp_ctl_el0, {}",
            "isb",
            in(reg) first,
            in(reg) 1u64,
            options(nostack)
        )
    };
}

/// Atén la interrupció del timer i en programa la següent.
pub fn on_interrupt() {
    let ticks = &TICKS[smp::core_id()];
    ticks.store(ticks.load(Relaxed) + 1, Relaxed);

    // Suma a partir del termini anterior, no d'ara, perquè no s'acumuli retard.
    // SAFETY: només toca el timer físic d'EL1; el nou termini abaixa la línia.
    unsafe {
        asm!(
            "mrs {t}, cntp_cval_el0",
            "add {t}, {t}, {period}",
            "msr cntp_cval_el0, {t}",
            "isb",
            t = out(reg) _,
            period = in(reg) frequency() / TICK_HZ,
            options(nostack)
        )
    };
}

/// Interrupcions del timer que ha atès un nucli.
pub fn ticks(core: usize) -> u64 {
    TICKS[core].load(Relaxed)
}

/// Passa mil·lisegons a unitats de `now`.
pub fn from_ms(ms: u64) -> u64 {
    ms * frequency() / 1000
}

/// Mil·lisegons des que s'ha engegat el comptador.
pub fn uptime_ms() -> u64 {
    now() / (frequency() / 1000)
}

/// Espera activa fins que es compleix una condició. Retorna `false` si passen més de
/// `timeout_ms` sense complir-se.
pub fn wait_until(timeout_ms: u64, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = uptime_ms() + timeout_ms;
    loop {
        // L'hora es mira abans que la condició: si la tasca perd el torn entremig,
        // no es dona per esgotat un temps en què no s'ha pogut comprovar res.
        let expired = uptime_ms() > deadline;
        if condition() {
            return true;
        }
        if expired {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// Espera activa, per a esperes molt curtes. No necessita interrupcions.
pub fn delay_us(us: u64) {
    let start = now();
    // +1: arrodoneix amunt, mai espera menys del demanat.
    let wait = us * frequency() / 1_000_000 + 1;
    while now() - start < wait {
        core::hint::spin_loop();
    }
}
