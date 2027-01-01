//! Task scheduler: preemptive round robin, for all cores.
//!
//! There is a single queue of ready tasks, and each core takes the first one. The switch
//! happens when the task sleeps, yields or ends and, if it does not, at each timer tick. A
//! task may go on on a different core.
//!
//! The context switch is done while holding `LOCK`: the incoming task releases it. This
//! way no other core can resume the outgoing one, or free its stack, before the switch is
//! complete.

use crate::{irq, lock::Lock, mmu, smp, space::AddressSpace, timer};
use alloc::{
    alloc::{alloc, dealloc},
    boxed::Box,
    collections::{BinaryHeap, VecDeque},
    vec::Vec,
};
use core::{
    alloc::Layout,
    arch::{asm, naked_asm},
    cell::UnsafeCell,
    cmp::Ordering,
    mem, ptr,
    sync::atomic::{AtomicBool, Ordering::Acquire},
};

/// Registers saved by `context_switch`: x19-x30, SP_EL0 and TPIDR_EL0.
const SAVED_REGISTERS: usize = 14;
/// Position of x30, the return address, among the saved registers.
const SAVED_X30: usize = 11;

struct Task {
    /// It is never repeated.
    number: u64,
    name: &'static str,
    /// How long it has been running, in units of `timer::now`.
    busy: u64,
    /// What it has to run. `None` once it has started.
    entry: Option<Box<dyn FnOnce() + Send>>,
    /// Where its registers are saved while it is not running.
    stack_pointer: usize,
    /// Page tables it needs (value of TTBR0).
    tables: u64,
    /// While it runs a program, whether the program must stop. Otherwise, null.
    must_leave: *const AtomicBool,
    /// Next one in the `finished` list.
    next_finished: *mut Task,
    _stack: Stack,
}

/// What happens to the task leaving the core.
enum Fate {
    Ready,
    /// It sleeps until `timer::now` reaches this value.
    Sleeping(u64),
    Finished,
}

/// Tasks move between queues as pointers from `Box::into_raw`, because `context_switch`
/// writes their `stack_pointer` when they are already in the queue.
struct Scheduler {
    ready: VecDeque<*mut Task>,
    sleeping: BinaryHeap<Sleeper>,
    /// List of finished tasks that still have to be freed.
    finished: *mut Task,
    /// Live tasks. Both queues always have capacity for all of them, so that switching
    /// tasks never allocates memory.
    count: usize,
    /// Number of the next task.
    next_number: u64,
    cores: [Core; smp::CORES],
}

#[derive(Clone, Copy)]
struct Core {
    /// Whether it has already called `run`. Before that it cannot be preempted.
    scheduling: bool,
    /// Task it is running, or null if it is idle.
    current: *mut Task,
    /// Saved registers of the idle loop in `run`.
    idle_stack_pointer: usize,
    /// When `current` was chosen, and how long there has been any task before that, in units of
    /// `timer::now`.
    since: u64,
    busy: u64,
}

struct Sleeper {
    deadline: u64,
    task: *mut Task,
}

// `BinaryHeap` pops the largest first: the order is reversed so that it is the one that has
// to wake up earliest.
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

// SAFETY: it is only accessed while holding `LOCK`, and what each task runs is
// `Send`.
unsafe impl Sync for Global {}

static LOCK: Lock = Lock::new();
static SCHEDULER: Global = Global(UnsafeCell::new(Scheduler {
    ready: VecDeque::new(),
    sleeping: BinaryHeap::new(),
    finished: ptr::null_mut(),
    count: 0,
    next_number: 1,
    cores: [Core {
        scheduling: false,
        current: ptr::null_mut(),
        idle_stack_pointer: 0,
        since: 0,
        busy: 0,
    }; smp::CORES],
}));

/// Stack of a task. The memory comes from the allocator, but the task accesses it through
/// another address, which has an unmapped area below.
struct Stack {
    memory: *mut u8,
}

impl Stack {
    /// Aligned to its size, as `mmu::map_stack` requires.
    const LAYOUT: Layout = match Layout::from_size_align(mmu::STACK_SIZE, mmu::STACK_SIZE) {
        Ok(layout) => layout,
        Err(_) => unreachable!(),
    };

    /// Allocates a stack and also returns its upper limit. `None` if there is not enough
    /// memory.
    fn new() -> Option<(Self, usize)> {
        // SAFETY: the size is not 0.
        let memory = unsafe { alloc(Self::LAYOUT) };
        if memory.is_null() {
            return None;
        }
        match mmu::map_stack(memory as usize) {
            Some(top) => Some((Self { memory }, top)),
            None => {
                // SAFETY: it has just been allocated and nobody uses it.
                unsafe { dealloc(memory, Self::LAYOUT) };
                None
            }
        }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        // SAFETY: the task no longer runs, and `new` allocated and mapped it.
        unsafe {
            mmu::unmap_stack(self.memory as usize);
            dealloc(self.memory, Self::LAYOUT);
        }
    }
}

/// Creates a task that runs `entry` and ends when it returns. Returns `false` if there is
/// not enough memory for the stack.
#[must_use]
pub fn spawn(name: &'static str, entry: impl FnOnce() + Send + 'static) -> bool {
    let Some((stack, stack_top)) = Stack::new() else {
        return false;
    };

    // Prepare the stack as if the task had called `context_switch` right before the first
    // instruction of `task_start`.
    let stack_pointer = stack_top - SAVED_REGISTERS * size_of::<usize>();
    let mut registers = [0; SAVED_REGISTERS];
    registers[SAVED_X30] = task_start as *const () as usize;
    // SAFETY: it is inside the new stack, which nobody uses yet.
    unsafe { (stack_pointer as *mut [usize; SAVED_REGISTERS]).write(registers) };

    let task = Box::new(Task {
        number: 0,
        name,
        busy: 0,
        entry: Some(Box::new(entry)),
        stack_pointer,
        tables: mmu::kernel_tables(),
        must_leave: ptr::null(),
        next_finished: ptr::null_mut(),
        _stack: stack,
    });
    // If it cannot be queued, `task` is freed on return, no longer holding the lock.
    let rejected = with_scheduler(|scheduler| scheduler.add(task));
    rejected.is_none()
}

/// Dedicates the current core to running tasks. It must have the timer and interrupts
/// enabled.
pub fn run() -> ! {
    with_scheduler(|scheduler| scheduler.cores[smp::core_id()].scheduling = true);
    schedule(Fate::Ready);
    loop {
        // No task ready: sleep until the next tick, which looks for one again.
        // SAFETY: it only puts the core to sleep.
        unsafe { asm!("wfi", options(nostack)) };
    }
}

/// Yields to another task, if there is one ready.
///
/// After a fatal error it does nothing: whoever reports it uses the card without any other
/// task running.
pub fn yield_now() {
    if smp::is_fatal() {
        return;
    }
    give_up_core(Fate::Ready);
}

/// Puts the current task to sleep for at least `ms` milliseconds; it may take up to one
/// tick longer, or more if all cores are busy. The core is left free for the others, except
/// after a fatal error.
pub fn sleep_ms(ms: u64) {
    if smp::is_fatal() {
        return timer::delay_us(ms * 1000);
    }
    sleep_until(timer::now() + timer::from_ms(ms));
}

/// The same, until `timer::now` reaches `deadline`. Not for whoever reports a fatal error.
pub fn sleep_until(deadline: u64) {
    give_up_core(Fate::Sleeping(deadline));
}

/// Runs `f` with the address space of a program. Task switches remove it and put it
/// back. Once `must_leave` is set, the timer takes the task out of the program: see `user_run`
/// (`boot.s`).
///
/// # Safety
/// `f` must not replace the address space with another one.
pub unsafe fn with_space<R>(
    space: &mut AddressSpace,
    must_leave: &AtomicBool,
    f: impl FnOnce(&mut AddressSpace) -> R,
) -> R {
    assert!(current_name().is_some(), "program outside a task");
    // SAFETY: `space` and `must_leave` outlive `f`, and then the kernel's tables are restored.
    unsafe {
        set_space(space.tables(), must_leave);
        let result = f(space);
        set_space(mmu::kernel_tables(), ptr::null());
        result
    }
}

/// Changes the page tables and `must_leave` of the current task.
///
/// # Safety
/// See `mmu::activate`. `must_leave` must be valid until it is changed again.
unsafe fn set_space(tables: u64, must_leave: *const AtomicBool) {
    with_scheduler(|scheduler| {
        // SAFETY: it is the running task, and while holding the lock it cannot move to
        // another core. The rest is guaranteed by the caller.
        unsafe {
            let current = scheduler.cores[smp::core_id()].current;
            (*current).tables = tables;
            (*current).must_leave = must_leave;
            mmu::activate(tables);
        }
    });
}

/// Voluntary task switch.
fn give_up_core(fate: Fate) {
    // All locks mask interrupts. If one were held, the next task on this core could get
    // in as if it were its own.
    assert!(irq::enabled(), "yielding while holding a lock");
    assert!(current_name().is_some(), "yielding outside a task");
    schedule(fate);
}

/// Name of the task running on the current core, if there is one.
pub fn current_name() -> Option<&'static str> {
    name_on(smp::core_id())
}

/// Name of the task running on a core, if there is one.
pub fn name_on(core: usize) -> Option<&'static str> {
    with_scheduler(|scheduler| {
        let current = scheduler.cores[core].current;
        // SAFETY: if it is not null, it is alive: it is running, and to end it needs the lock.
        unsafe { current.as_ref() }.map(|task| task.name)
    })
}

/// Whether the current task is running a program that must stop.
pub fn must_leave() -> bool {
    with_scheduler(|scheduler| {
        let current = scheduler.cores[smp::core_id()].current;
        // SAFETY: if there is one, it is alive because it is running. The rest is guaranteed by
        // `with_space`.
        let flag = unsafe { current.as_ref().and_then(|task| task.must_leave.as_ref()) };
        flag.is_some_and(|flag| flag.load(Acquire))
    })
}

/// The program that the current task is running, as in `TaskInfo::program`.
pub fn current_program() -> usize {
    with_scheduler(|scheduler| {
        let current = scheduler.cores[smp::core_id()].current;
        // SAFETY: if there is one, it is alive because it is running.
        unsafe { current.as_ref() }.map_or(0, |task| task.must_leave as usize)
    })
}

/// What is known about a task, for whoever manages the board.
pub struct TaskInfo {
    pub number: u64,
    pub name: &'static str,
    pub state: TaskState,
    /// How long it has been running, in units of `timer::now`.
    pub busy: u64,
    /// Address of the `must_leave` of `with_space`, or 0 if it is not running a program.
    pub program: usize,
}

pub enum TaskState {
    /// On this core.
    Running(usize),
    Ready,
    Sleeping,
}

/// All the tasks, in the order they were created.
pub fn tasks() -> Vec<TaskInfo> {
    // Memory cannot be allocated inside: whatever is created in between is left out.
    let count = with_scheduler(|scheduler| scheduler.count);
    let mut tasks = Vec::with_capacity(count + 4);
    with_scheduler(|scheduler| {
        let now = timer::now();
        let mut add = |task: *mut Task, state, extra| {
            // SAFETY: those in the queues and the running ones are alive while it holds the lock.
            if let Some(task) = unsafe { task.as_ref() }
                && tasks.len() < tasks.capacity()
            {
                tasks.push(TaskInfo {
                    number: task.number,
                    name: task.name,
                    state,
                    busy: task.busy + extra,
                    program: task.must_leave as usize,
                });
            }
        };
        for (number, core) in scheduler.cores.iter().enumerate() {
            let elapsed = now.saturating_sub(core.since);
            add(core.current, TaskState::Running(number), elapsed);
        }
        for &task in &scheduler.ready {
            add(task, TaskState::Ready, 0);
        }
        for sleeper in &scheduler.sleeping {
            add(sleeper.task, TaskState::Sleeping, 0);
        }
    });
    tasks.sort_unstable_by_key(|task| task.number);
    tasks
}

/// How long each core has been running tasks, in units of `timer::now`.
pub fn busy() -> [u64; smp::CORES] {
    with_scheduler(|scheduler| {
        let now = timer::now();
        scheduler.cores.map(|core| match core.current.is_null() {
            true => core.busy,
            false => core.busy + now.saturating_sub(core.since),
        })
    })
}

/// Called by the timer interrupt: the time slice of the current task is over. Returns when it
/// is its turn again, and whether it has to leave the program it is running.
pub fn on_tick() -> bool {
    if with_scheduler(|scheduler| scheduler.cores[smp::core_id()].scheduling) {
        schedule(Fate::Ready);
    }
    must_leave()
}

fn with_scheduler<R>(f: impl FnOnce(&mut Scheduler) -> R) -> R {
    // SAFETY: `LOCK` guarantees that there is no other reference. `f` does not switch
    // contexts: only `schedule` does, once it has let go of it.
    LOCK.with(|| f(unsafe { &mut *SCHEDULER.0.get() }))
}

/// Takes the current task off the core and switches to the next one. Returns when it is its
/// turn again, maybe on another core.
fn schedule(fate: Fate) {
    let finished = LOCK.with(|| {
        // SAFETY: it holds the lock, and the reference does not outlive `switch_to_next`.
        let switch = unsafe { (*SCHEDULER.0.get()).switch_to_next(fate) };
        if let Some((save, load)) = switch {
            // SAFETY: `load` comes from a previous `context_switch` or from `spawn`, and
            // the lock prevents any other core from using it at the same time.
            unsafe { context_switch(save, load) };
        }
        // SAFETY: this context holds the lock now, whether it took it or not.
        mem::replace(
            unsafe { &mut (*SCHEDULER.0.get()).finished },
            ptr::null_mut(),
        )
    });
    // SAFETY: they were removed from the list while holding the lock.
    unsafe { free_tasks(finished) };
}

/// Frees a list of finished tasks.
///
/// # Safety
/// Nobody else must have them, and the stack must already have been switched.
unsafe fn free_tasks(mut task: *mut Task) {
    while !task.is_null() {
        // SAFETY: it comes from the `Box::into_raw` in `add`.
        let finished = unsafe { Box::from_raw(task) };
        task = finished.next_finished;
    }
}

impl Scheduler {
    /// Queues a new task. If there is no memory to make room for it, gives it back.
    fn add(&mut self, mut task: Box<Task>) -> Option<Box<Task>> {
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
        task.number = self.next_number;
        self.next_number += 1;
        self.ready.push_back(Box::into_raw(task));
        None
    }

    /// Chooses the next task for the current core. If it is not the same one, returns
    /// where to save the stack pointer of the outgoing one and the value of that of the
    /// incoming one.
    fn switch_to_next(&mut self, fate: Fate) -> Option<(*mut usize, usize)> {
        let core = smp::core_id();
        let previous = self.cores[core].current;
        let now = timer::now();
        let elapsed = now - self.cores[core].since;
        self.cores[core].since = now;
        if !previous.is_null() {
            self.cores[core].busy += elapsed;
            // SAFETY: it is the running task.
            unsafe { (*previous).busy += elapsed };
            match fate {
                Fate::Ready => self.ready.push_back(previous),
                Fate::Sleeping(deadline) => self.sleeping.push(Sleeper {
                    deadline,
                    task: previous,
                }),
                Fate::Finished => {
                    // SAFETY: it is alive until `free_tasks` removes it from the list.
                    unsafe { (*previous).next_finished = self.finished };
                    self.finished = previous;
                    self.count -= 1;
                }
            }
        }

        self.wake_sleepers(now);
        let next = self.ready.pop_front().unwrap_or(ptr::null_mut());
        self.cores[core].current = next;
        if next == previous {
            return None;
        }

        let idle = &raw mut self.cores[core].idle_stack_pointer;
        // SAFETY: tasks in the queues and running ones are alive. The tables of the
        // outgoing one are no longer used when its memory is unmapped.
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

    /// Moves to the queue the sleeping tasks that have to wake up.
    fn wake_sleepers(&mut self, now: u64) {
        while self.sleeping.peek().is_some_and(|s| s.deadline <= now) {
            if let Some(sleeper) = self.sleeping.pop() {
                self.ready.push_back(sleeper.task);
            }
        }
    }
}

/// Where each task starts, when `context_switch` jumps to it for the first time.
extern "C" fn task_start() -> ! {
    // It still holds the lock taken by the outgoing task.
    let (entry, finished) = with_scheduler(|scheduler| {
        let current = scheduler.cores[smp::core_id()].current;
        (
            // SAFETY: it is the running task.
            unsafe { (*current).entry.take() },
            mem::replace(&mut scheduler.finished, ptr::null_mut()),
        )
    });
    // SAFETY: the lock was taken by `schedule` on this core, and the stack has already been
    // switched. Finished tasks were removed from the list before releasing it.
    unsafe {
        LOCK.release();
        irq::enable();
        free_tasks(finished);
    }

    if let Some(entry) = entry {
        entry();
    }

    schedule(Fate::Finished);
    unreachable!("a finished task was resumed");
}

/// Saves on the stack the registers that a function must preserve and those that the kernel
/// does not use but programs do (SP_EL0 and TPIDR_EL0), stores the stack pointer in `save`
/// and resumes the context in `load`. The other registers have already been saved by the
/// caller or, if it comes from an interrupt, by `irq_entry` (`boot.s`).
///
/// # Safety
/// `load` must be a saved context that nobody is running.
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
