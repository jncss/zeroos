//! Time, using the ARM generic counter and timer.

use crate::smp;
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// Timer interrupts per second, on each core.
pub const TICK_HZ: u64 = 100;

/// One counter per core. Each one is only written by its own core, in `on_interrupt`:
/// that is why `load` and `store` are enough.
static TICKS: [AtomicU64; smp::CORES] = [const { AtomicU64::new(0) }; smp::CORES];

fn frequency() -> u64 {
    let hz: u64;
    // SAFETY: it only reads a system register.
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) hz, options(nomem, nostack)) };
    hz
}

/// Current value of the counter, the same for all cores.
pub fn now() -> u64 {
    let t: u64;
    // SAFETY: it only reads a system register; the isb prevents early reads.
    unsafe { asm!("isb", "mrs {}, cntpct_el0", out(reg) t, options(nostack)) };
    t
}

/// Starts the periodic interrupt of the current core.
pub fn init() {
    let first = now() + frequency() / TICK_HZ;
    // SAFETY: it programs the EL1 physical timer; ENABLE=1, IMASK=0.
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

/// Handles the timer interrupt and programs the next one.
pub fn on_interrupt() {
    let ticks = &TICKS[smp::core_id()];
    ticks.store(ticks.load(Relaxed) + 1, Relaxed);

    // Added to the previous deadline, not to the current time, so that delay does not
    // build up. SAFETY: it only touches the EL1 physical timer; the new deadline lowers
    // the line.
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

/// Timer interrupts handled by a core.
pub fn ticks(core: usize) -> u64 {
    TICKS[core].load(Relaxed)
}

/// Converts milliseconds to the units of `now`.
pub fn from_ms(ms: u64) -> u64 {
    ms * frequency() / 1000
}

/// Milliseconds since the counter was started.
pub fn uptime_ms() -> u64 {
    now() / (frequency() / 1000)
}

/// Busy-waits until a condition is met. Returns `false` if more than `timeout_ms` go by
/// without it being met.
pub fn wait_until(timeout_ms: u64, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = uptime_ms() + timeout_ms;
    loop {
        // The time is checked before the condition: if the task is preempted in between,
        // time in which nothing could be checked does not count as a timeout.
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

/// Busy wait, for very short waits. It does not need interrupts.
pub fn delay_us(us: u64) {
    let start = now();
    // +1: rounds up, never waits less than requested.
    let wait = us * frequency() / 1_000_000 + 1;
    while now() - start < wait {
        core::hint::spin_loop();
    }
}
