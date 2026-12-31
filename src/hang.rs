//! Notices that the kernel has hung, so that it ends like any other error: saved in the log
//! and with a restart.
//!
//! There are three nets, each one for what gets through the previous one:
//!
//! 1. Each core has an alarm that its own timer interrupt keeps putting off. If the core stays
//!    with interrupts masked, the alarm goes off. It arrives as an FIQ, which the kernel never
//!    masks for long, and tells where the core was.
//! 2. The timer interrupt also checks the other cores, and that tasks go on running.
//! 3. If nobody can do that either, the watchdog of the chip restarts the board.

use crate::{
    irq, restart, sched, smp,
    timer::{self, uptime_ms},
};
use core::{
    arch::asm,
    fmt,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// Longest time that a core can go without attending to its timer. The longest message takes
/// less than one second.
const LIMIT_MS: u64 = 5_000;
/// What is added for whoever waits for a lock: the one to report the error must be its holder.
const WAITING_MS: u64 = 500;
/// When the others consider that the core cannot report it.
const SILENT_MS: u64 = 8_000;
/// Longest time without the task of `beat` running. With the memory full of tasks that never
/// sleep, its turn may take about 20 seconds.
const TASKS_MS: u64 = 60_000;
const FEED_MS: u64 = 1_000;

/// When each core gave its last sign of life. 0: it has not started.
static ALIVE: [AtomicU64; smp::CORES] = [const { AtomicU64::new(0) }; smp::CORES];
/// The same, for tasks.
static LAST_BEAT: AtomicU64 = AtomicU64::new(0);
static NEXT_FEED: AtomicU64 = AtomicU64::new(0);

/// Sets the alarm of the current core. `irq::init_core` makes it an FIQ.
pub fn init_core() {
    put_off(LIMIT_MS);
    // SAFETY: it enables the virtual timer, which nobody else uses; IMASK=0.
    unsafe { asm!("msr cntv_ctl_el0, {}", "isb", in(reg) 1u64, options(nostack)) };
}

/// Gives a sign of life of the current core, which is waiting for a lock. It must only be
/// called if the lock goes on changing hands.
pub fn on_waiting() {
    put_off(LIMIT_MS + WAITING_MS);
}

fn put_off(ms: u64) {
    ALIVE[smp::core_id()].store(uptime_ms(), Relaxed);
    // SAFETY: it only changes when the virtual timer goes off.
    unsafe { asm!("msr cntv_tval_el0, {}", "isb", in(reg) timer::from_ms(ms), options(nostack)) };
}

/// Called by the timer interrupt: this core is alive. Checks the rest.
pub fn on_tick() {
    put_off(LIMIT_MS);
    irq::enable_alarm();
    let now = uptime_ms();
    if now < NEXT_FEED.load(Relaxed) {
        return;
    }
    // From here on they are later than `now`, or old.
    for (core, alive) in ALIVE.iter().enumerate() {
        let alive = alive.load(Relaxed);
        if alive != 0 && now.saturating_sub(alive) > SILENT_MS {
            panic!("core {core} ({}) does not respond", TaskOn(core));
        }
    }
    let beat = LAST_BEAT.load(Relaxed);
    if beat != 0 && now.saturating_sub(beat) > TASKS_MS {
        panic!("tasks have stopped running");
    }
    restart::feed_watchdog();
    NEXT_FEED.store(now + FEED_MS, Relaxed);
}

/// Name of the task on a core. It is only looked up when it is written, as part of a fatal
/// error: before that, it could wait forever for the lock of the scheduler.
struct TaskOn(usize);

impl fmt::Display for TaskOn {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(sched::name_on(self.0).unwrap_or("no task"))
    }
}

/// Task: shows that tasks go on running.
pub fn beat() {
    loop {
        LAST_BEAT.store(uptime_ms(), Relaxed);
        sched::sleep_ms(1000);
    }
}

/// Tells whether an exception vector is that of the alarm.
pub fn is_alarm(vector: u64) -> bool {
    vector % 4 == 2
}
