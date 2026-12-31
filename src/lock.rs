//! Mutual exclusion: `Lock` for short operations, `Mutex` for long ones.

use crate::{hang, irq, mmu, sched, smp, timer};
use core::{
    cell::UnsafeCell,
    sync::atomic::{
        AtomicBool, AtomicUsize,
        Ordering::{Acquire, Relaxed, Release},
    },
};

/// Longest time a fatal error waits for the lock: its holder may have stopped.
const FATAL_TIMEOUT_MS: u64 = 1000;

/// Keeps the core without interrupts while it is held.
pub struct Lock {
    /// Core holding it, plus 1. 0: free.
    owner: AtomicUsize,
    /// How many times it has been taken.
    turns: AtomicUsize,
}

impl Lock {
    pub const fn new() -> Self {
        Self {
            owner: AtomicUsize::new(0),
            turns: AtomicUsize::new(0),
        }
    }

    /// Runs `f` without interrupts and without any other core being inside.
    ///
    /// There are two exceptions, meant to make error reporting possible: if this core
    /// already holds the lock, `f` runs nested; and a fatal error does not wait for it
    /// indefinitely.
    pub fn with<R>(&self, f: impl FnOnce() -> R) -> R {
        irq::without(|| {
            // Atomics do not work without the MMU, but then only core 0 is running.
            let me = smp::core_id() + 1;
            if !mmu::enabled() || self.owner.load(Relaxed) == me {
                return f();
            }

            let deadline = timer::uptime_ms() + FATAL_TIMEOUT_MS;
            let mut seen_turns = None;
            while self
                .owner
                .compare_exchange_weak(0, me, Acquire, Relaxed)
                .is_err()
            {
                if smp::is_fatal() && timer::uptime_ms() > deadline {
                    self.owner.store(me, Relaxed);
                    break;
                }
                if smp::must_stop() {
                    crate::halt(); // without interrupts, the notification does not arrive
                }
                // While the others go on taking it, this is not a hang.
                let turns = Some(self.turns.load(Relaxed));
                if turns != seen_turns {
                    seen_turns = turns;
                    hang::on_waiting();
                }
                core::hint::spin_loop();
            }
            self.turns.fetch_add(1, Relaxed);
            let result = f();
            self.owner.store(0, Release);
            result
        })
    }

    /// Releases the lock from outside `with`.
    ///
    /// # Safety
    /// The current core must hold it, and the `with` that took it must not go on running on
    /// this core.
    pub unsafe fn release(&self) {
        self.owner.store(0, Release);
    }
}

/// Protects a value during long operations, such as reading the microSD card: it does not
/// stop interrupts, and whoever waits sleeps. It can only be used from tasks. It is not
/// reentrant.
pub struct Mutex<T> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: `with` only gives access to the value to one task at a time.
unsafe impl<T: Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        while self
            .locked
            .compare_exchange(false, true, Acquire, Relaxed)
            .is_err()
        {
            // Sleep until the next tick: yielding endlessly would take time away from the
            // holder, and everyone would finish later.
            sched::sleep_ms(1);
        }
        // SAFETY: `locked` guarantees that there is no other reference.
        let result = f(unsafe { &mut *self.value.get() });
        self.locked.store(false, Release);
        result
    }
}
