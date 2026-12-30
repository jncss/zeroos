//! Planificador de tasques: torn rotatori amb expropiació, per a tots els nuclis.
//!
//! Hi ha una sola llista de tasques, i cada nucli agafa la següent que estigui a
//! punt. El canvi es fa quan la tasca s'adorm, cedeix el torn o acaba i, si no ho
//! fa, a cada tick del timer. Una tasca pot continuar en un nucli diferent.
//!
//! El canvi de context es fa amb `LOCK` agafat: qui l'allibera és la tasca que
//! entra. Així cap altre nucli no pot reprendre la que surt abans que els seus
//! registres estiguin desats.

use crate::{irq, lock::Lock, smp, timer};
use core::{
    arch::{asm, naked_asm},
    cell::UnsafeCell,
};

/// Tasques que hi pot haver alhora.
pub const MAX_TASKS: usize = 32;
const STACK_SIZE: usize = 16 << 10;
const PAGE: usize = 4 << 10;

/// Registres que desa `context_switch`: x19-x30.
const SAVED_REGISTERS: usize = 12;
/// Posició de x30, l'adreça de retorn, entre els registres desats.
const SAVED_X30: usize = 11;

#[derive(Clone, Copy)]
enum State {
    /// Posició lliure.
    Free,
    /// Esperant un nucli.
    Ready,
    Running,
    /// Adormida fins que `timer::now` arribi a aquest valor.
    Sleeping(u64),
}

#[derive(Clone, Copy)]
struct Task {
    state: State,
    name: &'static str,
    entry: fn(usize),
    argument: usize,
    /// On té desats els registres, quan no s'està executant.
    stack_pointer: usize,
}

struct Scheduler {
    tasks: [Task; MAX_TASKS],
    /// Última tasca triada: la cerca continua a partir d'aquí, i així totes
    /// tenen el seu torn.
    last: usize,
    cores: [Core; smp::CORES],
}

#[derive(Clone, Copy)]
struct Core {
    /// Si ja ha cridat `run`. Abans no se li pot treure l'execució.
    scheduling: bool,
    /// Tasca que executa, o `None` si està inactiu.
    current: Option<usize>,
    /// Registres desats del bucle d'inactivitat de `run`.
    idle_stack_pointer: usize,
}

struct Global(UnsafeCell<Scheduler>);

// SAFETY: només s'hi accedeix amb `LOCK` agafat.
unsafe impl Sync for Global {}

static LOCK: Lock = Lock::new();
static SCHEDULER: Global = Global(UnsafeCell::new(Scheduler {
    tasks: [Task {
        state: State::Free,
        name: "",
        entry: |_| {},
        argument: 0,
        stack_pointer: 0,
    }; MAX_TASKS],
    last: 0,
    cores: [Core {
        scheduling: false,
        current: None,
        idle_stack_pointer: 0,
    }; smp::CORES],
}));

#[repr(C, align(4096))]
struct Stack {
    /// La MMU no la mapeja: un desbordament provoca una excepció.
    guard: [u8; PAGE],
    memory: [u8; STACK_SIZE],
}

struct Stacks(UnsafeCell<[Stack; MAX_TASKS]>);

// SAFETY: cada pila només la fa servir la seva tasca o, abans que comenci,
// `spawn` amb `LOCK` agafat.
unsafe impl Sync for Stacks {}

static STACKS: Stacks = Stacks(UnsafeCell::new(
    [const {
        Stack {
            guard: [0; PAGE],
            memory: [0; STACK_SIZE],
        }
    }; MAX_TASKS],
));

/// Crea una tasca que executa `entry(argument)` i acaba quan la funció retorna.
/// Retorna `false` si ja n'hi ha `MAX_TASKS`.
#[must_use]
pub fn spawn(name: &'static str, entry: fn(usize), argument: usize) -> bool {
    with_scheduler(|scheduler| {
        let Some(id) = scheduler
            .tasks
            .iter()
            .position(|task| matches!(task.state, State::Free))
        else {
            return false;
        };

        // Prepara la pila com si la tasca hagués cridat `context_switch` just
        // abans de la primera instrucció de `task_start`.
        let stack_top = STACKS.0.get() as usize + (id + 1) * size_of::<Stack>();
        let stack_pointer = stack_top - SAVED_REGISTERS * size_of::<usize>();
        let registers = stack_pointer as *mut [usize; SAVED_REGISTERS];
        let mut initial = [0; SAVED_REGISTERS];
        initial[SAVED_X30] = task_start as *const () as usize;
        // SAFETY: és dins de la pila d'una posició lliure, que ningú no fa servir.
        unsafe { registers.write(initial) };

        scheduler.tasks[id] = Task {
            state: State::Ready,
            name,
            entry,
            argument,
            stack_pointer,
        };
        true
    })
}

/// Dedica el nucli actual a executar tasques. Cal que tingui activats el timer i
/// les interrupcions.
pub fn run() -> ! {
    with_scheduler(|scheduler| scheduler.cores[smp::core_id()].scheduling = true);
    schedule(State::Ready);
    loop {
        // Cap tasca a punt: dorm fins al pròxim tick, que en torna a buscar.
        // SAFETY: només adorm el nucli.
        unsafe { asm!("wfi", options(nostack)) };
    }
}

/// Cedeix el torn a una altra tasca, si n'hi ha cap a punt.
#[allow(dead_code)]
pub fn yield_now() {
    give_up_core(State::Ready);
}

/// Adorm la tasca actual almenys `ms` mil·lisegons; se'n pot passar fins a un
/// tick, o més si tots els nuclis estan ocupats. El nucli queda lliure per a les
/// altres.
pub fn sleep_ms(ms: u64) {
    give_up_core(State::Sleeping(timer::now() + timer::from_ms(ms)));
}

/// Canvi de tasca voluntari.
fn give_up_core(state: State) {
    // Tots els bloquejos emmascaren les interrupcions. Si se'n tingués algun, la
    // tasca següent d'aquest nucli hi podria entrar com si fos seu.
    assert!(irq::enabled(), "cedir el torn amb un bloqueig agafat");
    assert!(current_name().is_some(), "cedir el torn fora d'una tasca");
    schedule(state);
}

/// Nom de la tasca que executa el nucli actual, si n'executa cap.
pub fn current_name() -> Option<&'static str> {
    with_scheduler(|scheduler| {
        let current = scheduler.cores[smp::core_id()].current?;
        Some(scheduler.tasks[current].name)
    })
}

/// Ho crida la interrupció del timer: s'ha acabat el torn de la tasca actual.
pub fn on_tick() {
    if with_scheduler(|scheduler| scheduler.cores[smp::core_id()].scheduling) {
        schedule(State::Ready);
    }
}

/// Indica si l'adreça és a la pàgina que hi ha sota la pila d'alguna tasca.
pub fn is_stack_guard(address: usize) -> bool {
    let offset = address.wrapping_sub(STACKS.0.get() as usize);
    offset < size_of::<Stacks>() && offset % size_of::<Stack>() < PAGE
}

fn with_scheduler<R>(f: impl FnOnce(&mut Scheduler) -> R) -> R {
    // SAFETY: `LOCK` garanteix que no hi ha cap altra referència. `f` no canvia de
    // context: això només ho fa `schedule`, quan ja l'ha deixada anar.
    LOCK.with(|| f(unsafe { &mut *SCHEDULER.0.get() }))
}

/// Deixa la tasca actual en l'estat indicat i passa a la següent. Retorna quan
/// torna a tocar-li, potser en un altre nucli.
fn schedule(state: State) {
    LOCK.with(|| {
        // SAFETY: té el bloqueig, i la referència no dura més que `switch_to_next`.
        let switch = unsafe { (*SCHEDULER.0.get()).switch_to_next(state) };
        if let Some((save, load)) = switch {
            // SAFETY: `load` ve d'un `context_switch` anterior o de `spawn`, i el
            // bloqueig impedeix que cap altre nucli el faci servir alhora.
            unsafe { context_switch(save, load) };
        }
    });
}

impl Scheduler {
    /// Tria la tasca següent per al nucli actual. Si no és la mateixa, retorna on
    /// s'ha de desar el punter de pila de la que surt i el valor del de la que
    /// entra.
    fn switch_to_next(&mut self, state: State) -> Option<(*mut usize, usize)> {
        let core = smp::core_id();
        let previous = self.cores[core].current;
        if let Some(id) = previous {
            self.tasks[id].state = state;
        }

        let next = self.next_ready();
        if let Some(id) = next {
            self.tasks[id].state = State::Running;
            self.last = id;
        }
        self.cores[core].current = next;
        if next == previous {
            return None;
        }

        let load = match next {
            Some(id) => self.tasks[id].stack_pointer,
            None => self.cores[core].idle_stack_pointer,
        };
        let save = match previous {
            Some(id) => &raw mut self.tasks[id].stack_pointer,
            None => &raw mut self.cores[core].idle_stack_pointer,
        };
        Some((save, load))
    }

    fn next_ready(&self) -> Option<usize> {
        let now = timer::now();
        (1..=MAX_TASKS)
            .map(|offset| (self.last + offset) % MAX_TASKS)
            .find(|&id| match self.tasks[id].state {
                State::Ready => true,
                State::Sleeping(deadline) => deadline <= now,
                State::Free | State::Running => false,
            })
    }
}

/// On comença cada tasca, quan `context_switch` hi salta per primera vegada.
extern "C" fn task_start() -> ! {
    // Encara té el bloqueig que ha agafat la tasca que ha sortit.
    let (entry, argument) = with_scheduler(|scheduler| {
        let id = scheduler.cores[smp::core_id()].current.unwrap();
        (scheduler.tasks[id].entry, scheduler.tasks[id].argument)
    });
    // SAFETY: l'ha agafat `schedule` en aquest nucli, i ja s'ha canviat de pila.
    unsafe { LOCK.release() };
    irq::enable();

    entry(argument);

    // La posició queda lliure, però ningú no en pot reutilitzar la pila fins que
    // la tasca que entra alliberi el bloqueig.
    schedule(State::Free);
    unreachable!("s'ha repres una tasca acabada");
}

/// Desa a la pila els registres que una funció ha de conservar, guarda el punter
/// de pila a `save` i reprèn el context que hi ha a `load`. La resta de registres
/// ja els ha desat qui crida o, si ve d'una interrupció, `irq_entry` (`boot.s`).
///
/// # Safety
/// `load` ha de ser un context desat que no estigui executant ningú.
#[unsafe(naked)]
unsafe extern "C" fn context_switch(save: *mut usize, load: usize) {
    naked_asm!(
        "sub sp, sp, #96",
        "stp x19, x20, [sp, #0]",
        "stp x21, x22, [sp, #16]",
        "stp x23, x24, [sp, #32]",
        "stp x25, x26, [sp, #48]",
        "stp x27, x28, [sp, #64]",
        "stp x29, x30, [sp, #80]",
        "mov x9, sp",
        "str x9, [x0]",
        "mov sp, x1",
        "ldp x19, x20, [sp, #0]",
        "ldp x21, x22, [sp, #16]",
        "ldp x23, x24, [sp, #32]",
        "ldp x25, x26, [sp, #48]",
        "ldp x27, x28, [sp, #64]",
        "ldp x29, x30, [sp, #80]",
        "add sp, sp, #96",
        "ret",
    )
}
