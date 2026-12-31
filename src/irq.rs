//! Interrupts.
//!
//! There are two controllers: the local one, with registers for each core (ARM timers and
//! notifications between cores), and the peripheral one (UART, GPIO...), which hangs from
//! the local one through a single line.

use crate::{hang, mmio, sched, smp, timer};
use core::arch::asm;

// Local controller. Each core has its own register, one after another.
const TIMER_CONTROL: usize = mmio::LOCAL + 0x40;
const MAILBOX_CONTROL: usize = mmio::LOCAL + 0x50;
const IRQ_SOURCE: usize = mmio::LOCAL + 0x60;
/// Mailbox 0 of each core: writing a value other than 0 interrupts it. It has nothing to do
/// with the GPU mailbox.
const MAILBOX_SET: usize = mmio::LOCAL + 0x80;

const FIQ_CONTROL: usize = mmio::IRQ + 0x0C;
const DISABLE_IRQS: [usize; 3] = [mmio::IRQ + 0x1C, mmio::IRQ + 0x20, mmio::IRQ + 0x24];

/// EL1 physical timer (CNTPNSIRQ), both in TIMER_CONTROL and in IRQ_SOURCE.
const TIMER: u32 = 1 << 1;
/// Virtual timer, as an FIQ, in TIMER_CONTROL: the alarm of `hang`.
const ALARM: u32 = 1 << 7;
/// Mailbox 0, in IRQ_SOURCE.
const MAILBOX: u32 = 1 << 4;

/// Disables the peripheral interrupts, which the firmware may have left enabled. It only
/// needs to be done once, from core 0.
pub fn init() {
    mmio::write(FIQ_CONTROL, 0);
    for reg in DISABLE_IRQS {
        mmio::write(reg, u32::MAX);
    }
}

/// Lets the timer and the notifications through to the current core. Interrupts stay masked
/// until `enable` is called.
pub fn init_core() {
    let core = smp::core_id();
    mmio::write(TIMER_CONTROL + core * 4, TIMER | ALARM);
    mmio::write(MAILBOX_CONTROL + core * 4, 1);
}

/// Notifies another core that it must stop forever.
pub fn send_stop(core: usize) {
    mmio::write(MAILBOX_SET + core * 16, 1);
}

/// Lets interrupts in, and the alarm of `hang` too.
pub fn enable() {
    // SAFETY: the vectors and the stack are ready since `boot.s`. Without `nomem`, the
    // compiler does not move memory accesses across this point.
    unsafe { asm!("msr daifclr, #3", options(nostack)) };
}

/// Lets only the alarm of `hang` in. Exceptions mask it.
pub fn enable_alarm() {
    // SAFETY: it never returns to what it interrupts.
    unsafe { asm!("msr daifclr, #1", options(nostack)) };
}

/// Masks everything, even the alarm of `hang`.
pub fn disable_all() {
    // SAFETY: masking interrupts is always safe.
    unsafe { asm!("msr daifset, #3", options(nostack)) };
}

/// The alarm of `hang` still gets in.
pub fn disable() {
    // SAFETY: masking interrupts is always safe.
    unsafe { asm!("msr daifset, #2", options(nostack)) };
}

/// Tells whether the current core accepts interrupts.
pub fn enabled() -> bool {
    let daif: u64;
    // SAFETY: it only reads a system register.
    unsafe { asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack)) };
    daif & (1 << 7) == 0
}

/// Runs `f` without interrupts and then restores the previous state.
pub fn without<R>(f: impl FnOnce() -> R) -> R {
    let daif: u64;
    // SAFETY: it only reads a system register.
    unsafe { asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack)) };
    disable();
    let result = f();
    // SAFETY: it restores the value found on entry.
    unsafe { asm!("msr daif, {}", in(reg) daif, options(nostack)) };
    result
}

/// `irq_entry` (`boot.s`) jumps here, with interrupts masked. Returns whether what was
/// interrupted, if it is a program, must not go on.
#[unsafe(no_mangle)]
extern "C" fn irq_handler() -> bool {
    // It may be 0 if the line went down before it was read: nothing needs to be done.
    let source = mmio::read(IRQ_SOURCE + smp::core_id() * 4);
    if source & MAILBOX != 0 {
        crate::halt(); // `send_stop` is the only notification there is
    }
    // If it were ignored, it would fire again endlessly.
    let unknown = source & !(TIMER | MAILBOX);
    assert!(unknown == 0, "unexpected interrupt: {unknown:#x}");

    if source & TIMER != 0 {
        timer::on_interrupt();
        hang::on_tick();
        // At the very end: it may switch tasks, and then it does not return until it is the
        // turn of the interrupted one again.
        return sched::on_tick();
    }
    false
}
