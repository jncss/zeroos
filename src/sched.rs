//! Planificador de tasques: torn rotatori amb expropiació, per a tots els nuclis.
//!
//! Hi ha una sola cua de tasques a punt, i cada nucli n'agafa la primera. El canvi
//! es fa quan la tasca s'adorm, cedeix el torn o acaba i, si no ho fa, a cada tick
//! del timer. Una tasca pot continuar en un nucli diferent.
//!
//! El canvi de context es fa amb `LOCK` agafat: qui l'allibera és la tasca que
//! entra. Així cap altre nucli no pot reprendre la que surt, ni alliberar-ne la
//! pila, abans que se n'hagi acabat el canvi.

use crate::{irq, lock::Lock, mmu, smp, space::AddressSpace, timer};
use alloc::{
    alloc::{alloc, dealloc},
    boxed::Box,
    collections::{BinaryHeap, VecDeque},
};
use core::{
    alloc::Layout,
    arch::{asm, naked_asm},
    cell::UnsafeCell,
    cmp::Ordering,
    mem, ptr,
};

/// Registres que desa `context_switch`: x19-x30, SP_EL0 i TPIDR_EL0.
const SAVED_REGISTERS: usize = 14;
/// Posició de x30, l'adreça de retorn, entre els registres desats.
const SAVED_X30: usize = 11;

struct Task {
    name: &'static str,
    /// El que ha d'executar. `None` quan ja ha començat.
    entry: Option<Box<dyn FnOnce() + Send>>,
    /// On té desats els registres, quan no s'està executant.
    stack_pointer: usize,
    /// Taules de pàgines que necessita (valor de TTBR0).
    tables: u64,
    /// Següent de la llista `finished`.
    next_finished: *mut Task,
    _stack: Stack,
}

/// Què passa amb la tasca que deixa el nucli.
enum Fate {
    Ready,
    /// S'adorm fins que `timer::now` arribi a aquest valor.
    Sleeping(u64),
    Finished,
}

/// Les tasques es mouen entre cues com a punters de `Box::into_raw`, perquè
/// `context_switch` n'escriu `stack_pointer` quan ja són a la cua.
struct Scheduler {
    ready: VecDeque<*mut Task>,
    sleeping: BinaryHeap<Sleeper>,
    /// Llista de tasques acabades que encara s'han d'alliberar.
    finished: *mut Task,
    /// Tasques vives. Les dues cues tenen sempre capacitat per a totes, de manera
    /// que canviar de tasca no demana mai memòria.
    count: usize,
    cores: [Core; smp::CORES],
}

#[derive(Clone, Copy)]
struct Core {
    /// Si ja ha cridat `run`. Abans no se li pot treure l'execució.
    scheduling: bool,
    /// Tasca que executa, o nul si està inactiu.
    current: *mut Task,
    /// Registres desats del bucle d'inactivitat de `run`.
    idle_stack_pointer: usize,
}

struct Sleeper {
    deadline: u64,
    task: *mut Task,
}

// `BinaryHeap` treu primer el més gran: s'inverteix l'ordre perquè sigui el que
// s'ha de despertar abans.
impl Ord for Sleeper {
    fn cmp(&self, other: &Self) -> Ordering {
        other.deadline.cmp(&self.deadline)
    }
}

impl PartialOrd for Sleeper {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Sleeper {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline
    }
}

impl Eq for Sleeper {}

struct Global(UnsafeCell<Scheduler>);

// SAFETY: només s'hi accedeix amb `LOCK` agafat, i el que executa cada tasca és
// `Send`.
unsafe impl Sync for Global {}

static LOCK: Lock = Lock::new();
static SCHEDULER: Global = Global(UnsafeCell::new(Scheduler {
    ready: VecDeque::new(),
    sleeping: BinaryHeap::new(),
    finished: ptr::null_mut(),
    count: 0,
    cores: [Core {
        scheduling: false,
        current: ptr::null_mut(),
        idle_stack_pointer: 0,
    }; smp::CORES],
}));

/// Pila d'una tasca. La memòria surt de l'assignador, però la tasca hi accedeix
/// per una altra adreça, que té a sota una zona sense mapejar.
struct Stack {
    memory: *mut u8,
}

impl Stack {
    /// Alineada a la seva mida, com demana `mmu::map_stack`.
    const LAYOUT: Layout = match Layout::from_size_align(mmu::STACK_SIZE, mmu::STACK_SIZE) {
        Ok(layout) => layout,
        Err(_) => unreachable!(),
    };

    /// Reserva una pila i en retorna també el límit superior. `None` si no hi ha
    /// prou memòria.
    fn new() -> Option<(Self, usize)> {
        // SAFETY: la mida no és 0.
        let memory = unsafe { alloc(Self::LAYOUT) };
        if memory.is_null() {
            return None;
        }
        match mmu::map_stack(memory as usize) {
            Some(top) => Some((Self { memory }, top)),
            None => {
                // SAFETY: s'acaba de reservar i no la fa servir ningú.
                unsafe { dealloc(memory, Self::LAYOUT) };
                None
            }
        }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        // SAFETY: la tasca ja no s'executa, i `new` l'ha reservada i mapejada.
        unsafe {
            mmu::unmap_stack(self.memory as usize);
            dealloc(self.memory, Self::LAYOUT);
        }
    }
}

/// Crea una tasca que executa `entry` i acaba quan aquesta retorna. Retorna
/// `false` si no hi ha prou memòria per a la pila.
#[must_use]
pub fn spawn(name: &'static str, entry: impl FnOnce() + Send + 'static) -> bool {
    let Some((stack, stack_top)) = Stack::new() else {
        return false;
    };

    // Prepara la pila com si la tasca hagués cridat `context_switch` just abans de
    // la primera instrucció de `task_start`.
    let stack_pointer = stack_top - SAVED_REGISTERS * size_of::<usize>();
    let mut registers = [0; SAVED_REGISTERS];
    registers[SAVED_X30] = task_start as *const () as usize;
    // SAFETY: és dins de la pila nova, que encara no fa servir ningú.
    unsafe { (stack_pointer as *mut [usize; SAVED_REGISTERS]).write(registers) };

    let task = Box::new(Task {
        name,
        entry: Some(Box::new(entry)),
        stack_pointer,
        tables: mmu::kernel_tables(),
        next_finished: ptr::null_mut(),
        _stack: stack,
    });
    // Si no es pot posar a la cua, `task` s'allibera en sortir, ja sense bloqueig.
    let rejected = with_scheduler(|scheduler| scheduler.add(task));
    rejected.is_none()
}

/// Dedica el nucli actual a executar tasques. Cal que tingui activats el timer i
/// les interrupcions.
pub fn run() -> ! {
    with_scheduler(|scheduler| scheduler.cores[smp::core_id()].scheduling = true);
    schedule(Fate::Ready);
    loop {
        // Cap tasca a punt: dorm fins al pròxim tick, que en torna a buscar.
        // SAFETY: només adorm el nucli.
        unsafe { asm!("wfi", options(nostack)) };
    }
}

/// Cedeix el torn a una altra tasca, si n'hi ha cap a punt.
#[allow(dead_code)]
pub fn yield_now() {
    give_up_core(Fate::Ready);
}

/// Adorm la tasca actual almenys `ms` mil·lisegons; se'n pot passar fins a un
/// tick, o més si tots els nuclis estan ocupats. El nucli queda lliure per a les
/// altres.
pub fn sleep_ms(ms: u64) {
    give_up_core(Fate::Sleeping(timer::now() + timer::from_ms(ms)));
}

/// Executa `f` amb l'espai d'adreces d'un programa. Els canvis de tasca el treuen i
/// el tornen a posar.
///
/// # Safety
/// `f` no ha de substituir l'espai d'adreces per un altre.
pub unsafe fn with_space<R>(space: &mut AddressSpace, f: impl FnOnce(&mut AddressSpace) -> R) -> R {
    assert!(current_name().is_some(), "programa fora d'una tasca");
    // SAFETY: `space` dura més que `f`, i després es torna a les del kernel.
    unsafe {
        set_tables(space.tables());
        let result = f(space);
        set_tables(mmu::kernel_tables());
        result
    }
}

/// Canvia les taules de pàgines de la tasca actual.
///
/// # Safety
/// Vegeu `mmu::activate`.
unsafe fn set_tables(tables: u64) {
    with_scheduler(|scheduler| {
        // SAFETY: és la tasca que s'està executant, i amb el bloqueig agafat no pot
        // canviar de nucli. La resta ho garanteix qui crida.
        unsafe {
            (*scheduler.cores[smp::core_id()].current).tables = tables;
            mmu::activate(tables);
        }
    });
}

/// Canvi de tasca voluntari.
fn give_up_core(fate: Fate) {
    // Tots els bloquejos emmascaren les interrupcions. Si se'n tingués algun, la
    // tasca següent d'aquest nucli hi podria entrar com si fos seu.
    assert!(irq::enabled(), "cedir el torn amb un bloqueig agafat");
    assert!(current_name().is_some(), "cedir el torn fora d'una tasca");
    schedule(fate);
}

/// Nom de la tasca que executa el nucli actual, si n'executa cap.
pub fn current_name() -> Option<&'static str> {
    with_scheduler(|scheduler| {
        let current = scheduler.cores[smp::core_id()].current;
        // SAFETY: si no és nul, és viva: s'està executant en aquest nucli.
        unsafe { current.as_ref() }.map(|task| task.name)
    })
}

/// Ho crida la interrupció del timer: s'ha acabat el torn de la tasca actual.
pub fn on_tick() {
    if with_scheduler(|scheduler| scheduler.cores[smp::core_id()].scheduling) {
        schedule(Fate::Ready);
    }
}

fn with_scheduler<R>(f: impl FnOnce(&mut Scheduler) -> R) -> R {
    // SAFETY: `LOCK` garanteix que no hi ha cap altra referència. `f` no canvia de
    // context: això només ho fa `schedule`, quan ja l'ha deixada anar.
    LOCK.with(|| f(unsafe { &mut *SCHEDULER.0.get() }))
}

/// Treu la tasca actual del nucli i passa a la següent. Retorna quan torna a
/// tocar-li, potser en un altre nucli.
fn schedule(fate: Fate) {
    let finished = LOCK.with(|| {
        // SAFETY: té el bloqueig, i la referència no dura més que `switch_to_next`.
        let switch = unsafe { (*SCHEDULER.0.get()).switch_to_next(fate) };
        if let Some((save, load)) = switch {
            // SAFETY: `load` ve d'un `context_switch` anterior o de `spawn`, i el
            // bloqueig impedeix que cap altre nucli el faci servir alhora.
            unsafe { context_switch(save, load) };
        }
        // SAFETY: el bloqueig el té ara aquest context, l'hagi agafat ell o no.
        mem::replace(
            unsafe { &mut (*SCHEDULER.0.get()).finished },
            ptr::null_mut(),
        )
    });
    // SAFETY: s'han tret de la llista amb el bloqueig agafat.
    unsafe { free_tasks(finished) };
}

/// Allibera una llista de tasques acabades.
///
/// # Safety
/// Ningú més no les ha de tenir, i ja s'ha d'haver canviat de pila.
unsafe fn free_tasks(mut task: *mut Task) {
    while !task.is_null() {
        // SAFETY: ve del `Box::into_raw` d'`add`.
        let finished = unsafe { Box::from_raw(task) };
        task = finished.next_finished;
    }
}

impl Scheduler {
    /// Posa una tasca nova a la cua. Si no hi ha memòria per fer-li lloc, la torna.
    fn add(&mut self, task: Box<Task>) -> Option<Box<Task>> {
        let count = self.count + 1;
        if self.ready.try_reserve(count - self.ready.len()).is_err()
            || self
                .sleeping
                .try_reserve(count - self.sleeping.len())
                .is_err()
        {
            return Some(task);
        }
        self.count = count;
        self.ready.push_back(Box::into_raw(task));
        None
    }

    /// Tria la tasca següent per al nucli actual. Si no és la mateixa, retorna on
    /// s'ha de desar el punter de pila de la que surt i el valor del de la que
    /// entra.
    fn switch_to_next(&mut self, fate: Fate) -> Option<(*mut usize, usize)> {
        let core = smp::core_id();
        let previous = self.cores[core].current;
        if !previous.is_null() {
            match fate {
                Fate::Ready => self.ready.push_back(previous),
                Fate::Sleeping(deadline) => self.sleeping.push(Sleeper {
                    deadline,
                    task: previous,
                }),
                Fate::Finished => {
                    // SAFETY: és viva fins que `free_tasks` la tregui de la llista.
                    unsafe { (*previous).next_finished = self.finished };
                    self.finished = previous;
                    self.count -= 1;
                }
            }
        }

        self.wake_sleepers();
        let next = self.ready.pop_front().unwrap_or(ptr::null_mut());
        self.cores[core].current = next;
        if next == previous {
            return None;
        }

        let idle = &raw mut self.cores[core].idle_stack_pointer;
        // SAFETY: les tasques de les cues i les que s'estan executant són vives.
        // Les taules de qui surt ja no es fan servir quan se'n desmapeja la memòria.
        unsafe {
            let (load, tables) = if next.is_null() {
                (*idle, mmu::kernel_tables())
            } else {
                ((*next).stack_pointer, (*next).tables)
            };
            mmu::activate(tables);
            let save = if previous.is_null() {
                idle
            } else {
                &raw mut (*previous).stack_pointer
            };
            Some((save, load))
        }
    }

    /// Passa a la cua les tasques adormides que ja s'han de despertar.
    fn wake_sleepers(&mut self) {
        let now = timer::now();
        while self.sleeping.peek().is_some_and(|s| s.deadline <= now) {
            if let Some(sleeper) = self.sleeping.pop() {
                self.ready.push_back(sleeper.task);
            }
        }
    }
}

/// On comença cada tasca, quan `context_switch` hi salta per primera vegada.
extern "C" fn task_start() -> ! {
    // Encara té el bloqueig que ha agafat la tasca que ha sortit.
    let (entry, finished) = with_scheduler(|scheduler| {
        let current = scheduler.cores[smp::core_id()].current;
        (
            // SAFETY: és la tasca que s'està executant.
            unsafe { (*current).entry.take() },
            mem::replace(&mut scheduler.finished, ptr::null_mut()),
        )
    });
    // SAFETY: el bloqueig l'ha agafat `schedule` en aquest nucli, i ja s'ha canviat
    // de pila. Les tasques acabades s'han tret de la llista abans de deixar-lo anar.
    unsafe {
        LOCK.release();
        irq::enable();
        free_tasks(finished);
    }

    if let Some(entry) = entry {
        entry();
    }

    schedule(Fate::Finished);
    unreachable!("s'ha repres una tasca acabada");
}

/// Desa a la pila els registres que una funció ha de conservar i els que el kernel
/// no fa servir però els programes sí (SP_EL0 i TPIDR_EL0), guarda el punter
/// de pila a `save` i reprèn el context que hi ha a `load`. La resta de registres
/// ja els ha desat qui crida o, si ve d'una interrupció, `irq_entry` (`boot.s`).
///
/// # Safety
/// `load` ha de ser un context desat que no estigui executant ningú.
#[unsafe(naked)]
unsafe extern "C" fn context_switch(save: *mut usize, load: usize) {
    naked_asm!(
        "sub sp, sp, #112",
        "stp x19, x20, [sp, #0]",
        "stp x21, x22, [sp, #16]",
        "stp x23, x24, [sp, #32]",
        "stp x25, x26, [sp, #48]",
        "stp x27, x28, [sp, #64]",
        "stp x29, x30, [sp, #80]",
        "mrs x9, sp_el0",
        "mrs x10, tpidr_el0",
        "stp x9, x10, [sp, #96]",
        "mov x9, sp",
        "str x9, [x0]",
        "mov sp, x1",
        "ldp x19, x20, [sp, #0]",
        "ldp x21, x22, [sp, #16]",
        "ldp x23, x24, [sp, #32]",
        "ldp x25, x26, [sp, #48]",
        "ldp x27, x28, [sp, #64]",
        "ldp x29, x30, [sp, #80]",
        "ldp x9, x10, [sp, #96]",
        "msr sp_el0, x9",
        "msr tpidr_el0, x10",
        "add sp, sp, #112",
        "ret",
    )
}
