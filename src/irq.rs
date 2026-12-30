//! Interrupcions.
//!
//! N'hi ha dos controladors: el local, amb registres per a cada nucli (timers de
//! l'ARM i avisos entre nuclis), i el dels perifèrics (UART, GPIO...), que penja
//! del local per una sola línia.

use crate::{mmio, sched, smp, timer};
use core::arch::asm;

// Controlador local. Cada nucli té el seu registre, l'un darrere l'altre.
const TIMER_CONTROL: usize = mmio::LOCAL + 0x40;
const MAILBOX_CONTROL: usize = mmio::LOCAL + 0x50;
const IRQ_SOURCE: usize = mmio::LOCAL + 0x60;
/// Bústia 0 de cada nucli: escriure-hi un valor diferent de 0 l'interromp. No té
/// res a veure amb la mailbox de la GPU.
const MAILBOX_SET: usize = mmio::LOCAL + 0x80;

const FIQ_CONTROL: usize = mmio::IRQ + 0x0C;
const DISABLE_IRQS: [usize; 3] = [mmio::IRQ + 0x1C, mmio::IRQ + 0x20, mmio::IRQ + 0x24];

/// Timer físic de l'EL1 (CNTPNSIRQ), tant a TIMER_CONTROL com a IRQ_SOURCE.
const TIMER: u32 = 1 << 1;
/// Bústia 0, a IRQ_SOURCE.
const MAILBOX: u32 = 1 << 4;

/// Desactiva les interrupcions dels perifèrics, que el firmware pot haver deixat
/// activades. Només cal fer-ho una vegada, des del nucli 0.
pub fn init() {
    mmio::write(FIQ_CONTROL, 0);
    for reg in DISABLE_IRQS {
        mmio::write(reg, u32::MAX);
    }
}

/// Deixa passar el timer i els avisos cap al nucli actual. Les interrupcions
/// continuen emmascarades fins que es crida `enable`.
pub fn init_core() {
    let core = smp::core_id();
    mmio::write(TIMER_CONTROL + core * 4, TIMER);
    mmio::write(MAILBOX_CONTROL + core * 4, 1);
}

/// Avisa un altre nucli que s'ha d'aturar per sempre.
pub fn send_stop(core: usize) {
    mmio::write(MAILBOX_SET + core * 16, 1);
}

pub fn enable() {
    // SAFETY: els vectors i la pila estan a punt des de `boot.s`. Sense `nomem`,
    // el compilador no mou accessos a memòria a través d'aquest punt.
    unsafe { asm!("msr daifclr, #2", options(nostack)) };
}

pub fn disable() {
    // SAFETY: emmascarar interrupcions sempre és segur.
    unsafe { asm!("msr daifset, #2", options(nostack)) };
}

/// Indica si el nucli actual accepta interrupcions.
pub fn enabled() -> bool {
    let daif: u64;
    // SAFETY: només llegeix un registre de sistema.
    unsafe { asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack)) };
    daif & (1 << 7) == 0
}

/// Executa `f` sense interrupcions i després restaura l'estat anterior.
pub fn without<R>(f: impl FnOnce() -> R) -> R {
    let daif: u64;
    // SAFETY: només llegeix un registre de sistema.
    unsafe { asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack)) };
    disable();
    let result = f();
    // SAFETY: restaura el valor que hi havia en entrar.
    unsafe { asm!("msr daif, {}", in(reg) daif, options(nostack)) };
    result
}

/// Hi salta `irq_entry` (`boot.s`), amb les interrupcions emmascarades.
#[unsafe(no_mangle)]
extern "C" fn irq_handler() {
    // Pot ser 0 si la línia ha baixat abans de llegir-la: no cal fer res.
    let source = mmio::read(IRQ_SOURCE + smp::core_id() * 4);
    if source & MAILBOX != 0 {
        crate::halt(); // `send_stop` és l'únic avís que hi ha
    }
    // Si s'ignorés, tornaria a saltar sense parar.
    let unknown = source & !(TIMER | MAILBOX);
    assert!(unknown == 0, "interrupcio inesperada: {unknown:#x}");

    if source & TIMER != 0 {
        timer::on_interrupt();
        // Al final de tot: pot canviar de tasca, i llavors no retorna fins que
        // torni a tocar a la que s'ha interromput.
        sched::on_tick();
    }
}
