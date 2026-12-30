//! Exclusió mútua: `Lock` per a operacions curtes, `Mutex` per a les llargues.

use crate::{irq, mmu, sched, smp, timer};
use core::{
    cell::UnsafeCell,
    sync::atomic::{
        AtomicBool, AtomicUsize,
        Ordering::{Acquire, Relaxed, Release},
    },
};

/// Màxim que un error fatal espera el bloqueig: potser qui el té s'ha aturat.
const FATAL_TIMEOUT_MS: u64 = 1000;

/// Deixa el nucli sense interrupcions mentre està agafat.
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

/// Protegeix un valor durant operacions llargues, com llegir la microSD: no atura
/// les interrupcions, i qui espera dorm. Només es pot fer servir des de
/// tasques. No és reentrant.
pub struct Mutex<T> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: `with` només deixa accedir al valor des d'una tasca alhora.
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
            // Dorm fins al tick següent: cedir el torn sense parar robaria temps a
            // qui el té, i tots plegats acabarien més tard.
            sched::sleep_ms(1);
        }
        // SAFETY: `locked` garanteix que no hi ha cap altra referència.
        let result = f(unsafe { &mut *self.value.get() });
        self.locked.store(false, Release);
        result
    }
}
