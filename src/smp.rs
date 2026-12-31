//! Starting and stopping the four cores.
//!
//! The firmware leaves cores 1-3 waiting for an address to jump to, in the first page of
//! RAM. Since the MMU does not map it, it is done in two steps:
//!
//! 1. `capture`, with the MMU off: they jump to `secondary_entry` (`boot.s`), which sets them
//!    up and leaves them waiting inside the kernel, still without caches.
//! 2. `start`, with the MMU enabled on core 0: they enable theirs and enter Rust.

use crate::{hang, irq, mmu, sched, timer};
use core::{
    arch::asm,
    sync::atomic::{
        AtomicU64, AtomicUsize,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
};

pub const CORES: usize = 4;

/// Where the firmware's armstub looks for the jump address of core 0; those of the others
/// follow.
const SPIN_TABLE: usize = 0xD8;

const START_TIMEOUT_MS: u64 = 500;

unsafe extern "C" {
    // Defined in boot.s.
    fn secondary_entry();
    static secondary_release: AtomicU64;
}

/// Cores already running Rust, not counting core 0.
static ONLINE: AtomicUsize = AtomicUsize::new(0);

/// Core that had a fatal error, plus 1. 0: none.
static FATAL: AtomicUsize = AtomicUsize::new(0);

/// Number of the core making the call (0-3).
pub fn core_id() -> usize {
    let mpidr: usize;
    // SAFETY: it only reads a system register.
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack)) };
    mpidr & 0x3
}

/// Step 1. Must be called before `mmu::init`.
pub fn capture() {
    for core in 1..CORES {
        let slot = (SPIN_TABLE + core * size_of::<usize>()) as *mut usize;
        // SAFETY: it is the address that the armstub checks, and with the MMU off the
        // write goes directly to RAM.
        unsafe { slot.write_volatile(secondary_entry as *const () as usize) };
    }
    // SAFETY: it only waits for the writes and wakes up the cores.
    unsafe { asm!("dsb sy", "sev", options(nostack)) };
}

/// Step 2. Starts the captured cores, which go on to run tasks. Returns how many are
/// running, counting core 0. The MMU must be enabled.
pub fn start() -> usize {
    // SAFETY: the waiting cores only read it. They do so uncached, and that is why the
    // value must be pushed all the way to RAM (cvac).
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

/// Cores 1-3 jump here from `boot.s`, with the MMU enabled and their own stack.
#[unsafe(no_mangle)]
extern "C" fn secondary_main() -> ! {
    irq::init_core();
    timer::init();
    hang::init_core();
    irq::enable();
    ONLINE.fetch_add(1, Release);
    sched::run()
}

/// Declares a fatal error on this core and stops the others, so that they do not bury the
/// message. Returns `false` if another core had already done so: in that case this one is
/// the one that must stop.
pub fn stop_others() -> bool {
    if !mmu::enabled() {
        return true; // no other core is running yet
    }
    let me = core_id();
    match FATAL.compare_exchange(0, me + 1, AcqRel, Relaxed) {
        Ok(_) => {
            for core in (0..CORES).filter(|&core| core != me) {
                irq::send_stop(core);
            }
            true
        }
        // A second error while reporting the first one.
        Err(owner) => owner == me + 1,
    }
}

/// Tells whether this core is reporting a fatal error.
pub fn is_fatal() -> bool {
    FATAL.load(Relaxed) == core_id() + 1
}

/// Tells whether another core is reporting a fatal error, and this one must stop.
pub fn must_stop() -> bool {
    ![0, core_id() + 1].contains(&FATAL.load(Relaxed))
}
