//! Exclusió mútua entre nuclis.

use crate::{irq, mmu, smp, timer};
use core::sync::atomic::{
    AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

/// Màxim que un error fatal espera el bloqueig: potser qui el té s'ha aturat.
const FATAL_TIMEOUT_MS: u64 = 1000;

pub struct Lock {
    /// Nucli que el té, més 1. 0: lliure.
    owner: AtomicUsize,
}

impl Lock {
    pub const fn new() -> Self {
        Self {
            owner: AtomicUsize::new(0),
        }
    }

    /// Executa `f` sense interrupcions i sense que cap altre nucli hi sigui.
    ///
    /// Hi ha dues excepcions, pensades per poder informar dels errors: si aquest
    /// nucli ja té el bloqueig, `f` s'executa niada; i un error fatal no
    /// l'espera indefinidament.
    pub fn with<R>(&self, f: impl FnOnce() -> R) -> R {
        irq::without(|| {
            // Sense MMU els atòmics no funcionen, però només corre el nucli 0.
            let me = smp::core_id() + 1;
            if !mmu::enabled() || self.owner.load(Relaxed) == me {
                return f();
            }

            let deadline = timer::uptime_ms() + FATAL_TIMEOUT_MS;
            while self
                .owner
                .compare_exchange_weak(0, me, Acquire, Relaxed)
                .is_err()
            {
                if smp::is_fatal() && timer::uptime_ms() > deadline {
                    self.owner.store(me, Relaxed);
                    break;
                }
                core::hint::spin_loop();
            }
            let result = f();
            self.owner.store(0, Release);
            result
        })
    }

    /// Allibera el bloqueig des de fora de `with`.
    ///
    /// # Safety
    /// L'ha de tenir el nucli actual, i el `with` que l'ha agafat no ha de
    /// continuar executant-se en aquest nucli.
    pub unsafe fn release(&self) {
        self.owner.store(0, Release);
    }
}
