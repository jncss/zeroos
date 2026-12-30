#![no_std]
#![no_main]

extern crate alloc;

mod console;
mod gpio;
mod heap;
mod irq;
mod lock;
mod mailbox;
mod mmio;
mod mmu;
mod sched;
mod screen;
mod smp;
mod timer;
mod uart;

use core::{
    arch::{asm, global_asm},
    panic::PanicInfo,
};

global_asm!(include_str!("boot.s"));

/// Hi salta `boot.s` amb la pila i la .bss a punt, al nucli 0 i en EL1.
#[unsafe(no_mangle)]
extern "C" fn kernel_main(dtb: usize) -> ! {
    uart::init();
    gpio::led_init();
    let framebuffer = screen::init();
    // Mai més enllà del que mapeja la MMU, encara que el firmware en doni més.
    let ram_end = mailbox::arm_memory_end().map_or(mmu::RAM_END, |end| end.min(mmu::RAM_END));

    println!();
    println!("zeroos {}", env!("CARGO_PKG_VERSION"));
    println!("nivell d'excepcio: EL{}", current_el());
    println!("device tree: {dtb:#x}");

    match &framebuffer {
        Some(memory) => println!("framebuffer: {memory:#x?}"),
        None => println!("framebuffer: no disponible"),
    }

    smp::capture();
    // Després de la UART i la pantalla, perquè un error aquí es pugui veure.
    mmu::init(framebuffer);
    println!("MMU i caches activades");

    heap::init(ram_end);
    println!("memoria dinamica: {} MB", heap::free_bytes() >> 20);

    irq::init();
    irq::init_core();
    timer::init();
    irq::enable();
    println!("timer: {} interrupcions/s", timer::TICK_HZ);

    println!("nuclis en marxa: {} de {}", smp::start(), smp::CORES);

    assert!(sched::spawn("led", blink, 0));
    assert!(sched::spawn("estat", report, 0));
    sched::run()
}

/// Tasca: fa parpellejar el LED.
fn blink(_: usize) {
    loop {
        gpio::led_set(true);
        sched::sleep_ms(500);
        gpio::led_set(false);
        sched::sleep_ms(500);
    }
}

/// Tasca: informa cada segon que el sistema continua viu.
fn report(_: usize) {
    loop {
        sched::sleep_ms(1000);
        println!(
            "viu: {} ms, ticks per nucli: {:?}",
            timer::uptime_ms(),
            core::array::from_fn::<_, { smp::CORES }, _>(timer::ticks)
        );
    }
}

fn current_el() -> u64 {
    let el: u64;
    // SAFETY: només llegeix un registre de sistema.
    unsafe { asm!("mrs {}, CurrentEL", out(reg) el, options(nomem, nostack)) };
    el >> 2
}

/// Hi arriben totes les excepcions tret de les IRQ (vegeu `vectors` a `boot.s`).
#[unsafe(no_mangle)]
extern "C" fn exception_handler(vector: u64, esr: u64, elr: u64, far: u64) -> ! {
    begin_fatal();
    println!(
        "*** EXCEPCIO (nucli {}, {}, vector {vector}, classe {:#04x})",
        smp::core_id(),
        task_name(),
        esr >> 26 & 0x3F
    );
    println!("ESR={esr:#010x} ELR={elr:#x} FAR={far:#x}");
    // Classe 0x25: accés a memòria no permès, des del mateix kernel.
    if esr >> 26 & 0x3F == 0x25 && mmu::is_stack_guard(far as usize) {
        println!("desbordament de pila");
    }
    halt()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    begin_fatal();
    println!("*** nucli {}, {}: {info}", smp::core_id(), task_name());
    halt()
}

/// Atura els altres nuclis abans d'informar d'un error. Si un altre nucli ja
/// n'està informant, s'atura aquest.
fn begin_fatal() {
    irq::disable();
    if !smp::stop_others() {
        halt();
    }
    println!();
}

/// Què executava aquest nucli, per als missatges d'error.
fn task_name() -> &'static str {
    sched::current_name().unwrap_or("cap tasca")
}

/// Atura el nucli actual per sempre.
fn halt() -> ! {
    irq::disable();
    loop {
        // SAFETY: només adorm el nucli.
        unsafe { asm!("wfe", options(nomem, nostack)) };
    }
}
