#![no_std]
#![no_main]

extern crate alloc;

#[path = "../programs/src/abi.rs"]
mod abi;
mod chip;
mod clock;
mod console;
mod crypto;
mod dhcp;
mod dns;
mod elf;
mod emmc;
mod fat;
mod gpio;
mod heap;
mod irq;
mod lock;
mod mailbox;
mod mmio;
mod mmu;
mod net;
mod ntp;
mod process;
mod random;
mod scan;
mod sched;
mod screen;
mod sd;
mod sdhost;
mod sdio;
mod settings;
mod smp;
mod space;
mod timer;
mod uart;
mod wifi;
mod wpa;

use alloc::{format, string::String, sync::Arc};
use clock::{Moment, Zone};
use core::{
    arch::{asm, global_asm},
    convert::Infallible,
    hint::black_box,
    panic::PanicInfo,
    sync::atomic::{
        AtomicUsize,
        Ordering::{Acquire, Release},
    },
};
use net::Notice;
use process::Process;
use settings::Settings;
use wifi::Wifi;

global_asm!(include_str!("boot.s"));

/// Carpeta de la microSD amb els programes que s'executen en arrencar.
const PROGRAMS: &str = "programs";

/// Hi salta `boot.s` amb la pila i la .bss a punt, al nucli 0 i en EL1.
#[unsafe(no_mangle)]
extern "C" fn kernel_main(dtb: usize) -> ! {
    uart::init();
    gpio::led_init();
    let framebuffer = screen::init();
    // Mai més enllà del que mapeja la MMU, encara que el firmware en doni més.
    let ram_end = mailbox::arm_memory_end().map_or(mmu::RAM_END, |end| end.min(mmu::RAM_END));

    let sd_clock = mailbox::sd_clock();
    let wifi_clock = mailbox::wifi_clock();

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

    assert!(sched::spawn("led", blink));
    // assert!(sched::spawn("estat", report));
    // En aquest ordre: l'autoprova mesura la memòria que ningú més no ha de tocar.
    assert!(sched::spawn("inici", move || {
        self_test();
        let card = show_card(sd_clock);
        // En una tasca a part: els programes no l'han d'esperar.
        assert!(sched::spawn("wifi", move || start_wifi(wifi_clock)));
        if let Err(error) = card.and_then(|()| start_programs()) {
            println!("microSD: {error}");
        }
    }));
    sched::run()
}

/// Tasca: fa parpellejar el LED.
fn blink() {
    loop {
        gpio::led_set(true);
        sched::sleep_ms(500);
        gpio::led_set(false);
        sched::sleep_ms(500);
    }
}

/// Tasca: informa cada segon que el sistema continua viu.
fn report() {
    loop {
        sched::sleep_ms(1000);
        println!(
            "viu: {} ms, ticks per nucli: {:?}",
            timer::uptime_ms(),
            core::array::from_fn::<_, { smp::CORES }, _>(timer::ticks)
        );
    }
}

/// Comprova en arrencar que crear i acabar tasques funciona, i que en torna
/// tota la memòria.
fn self_test() {
    const ROUNDS: usize = 4;
    const TASKS: usize = 250;

    // La primera ronda no compta per a la memòria: fa créixer les cues i les taules
    // de pàgines, que ja no s'encongeixen.
    let mut free = 0;
    for round in 0..ROUNDS {
        let done = Arc::new(AtomicUsize::new(0));
        for number in 0..TASKS {
            let done = done.clone();
            assert!(sched::spawn("prova", move || {
                // Omple un tros de pila, deixa passar les altres i mira que ningú no
                // l'hagi tocada.
                let pattern = round * TASKS + number;
                let mut data = [pattern; 512];
                black_box(&mut data);
                sched::sleep_ms(number as u64 % 20);
                assert!(black_box(&data).iter().all(|&word| word == pattern));
                done.fetch_add(1, Release);
            }));
        }
        while done.load(Acquire) < TASKS {
            sched::sleep_ms(10);
        }
        drop(done);
        sched::sleep_ms(50); // que les últimes s'acabin d'alliberar
        if round == 0 {
            free = heap::free_bytes();
        }
    }
    println!(
        "autoprova: {} tasques correctes, {} bytes perduts",
        ROUNDS * TASKS,
        free as isize - heap::free_bytes() as isize
    );
}

/// Mostra el contingut de la microSD i comprova que es llegeix bé.
fn show_card(clock: Option<u32>) -> Result<(), fat::Error> {
    fat::mount(sd::Card::new(clock)?)?;
    let entries = fat::list("/")?;
    println!("microSD: {} entrades a l'arrel", entries.len());
    for entry in &entries {
        match entry.is_directory {
            true => println!("  {:>10}  {}/", "", entry.name),
            false => println!("  {:>10}  {}", entry.size, entry.name),
        }
    }

    if let Some(largest) = entries
        .iter()
        .filter(|entry| !entry.is_directory)
        .max_by_key(|entry| entry.size)
    {
        let start = timer::uptime_ms();
        let size = fat::read(&largest.name)?.len();
        let elapsed = timer::uptime_ms() - start;
        println!(
            "lectura: {}, {} KB en {elapsed} ms",
            largest.name,
            size >> 10
        );
    }

    // El fitxer d'on s'ha carregat el kernel ha de ser igual que la memòria.
    let same = fat::read("kernel8.img")?.starts_with(mmu::kernel_image());
    let verdict = if same { "igual" } else { "DIFERENT" };
    println!("kernel8.img: {verdict} que el que s'executa");
    Ok(())
}

/// Tasca: engega el Wi-Fi i manté la connexió amb la xarxa de `wifi.txt`.
fn start_wifi(clock: Option<u32>) {
    let chip = match wifi::identify(clock) {
        Ok(chip) => chip,
        Err(error) => return println!("wifi: {error}\nwifi: {}", wifi::Pins),
    };
    println!(
        "wifi: xip {}, revisio {} (SDIO {:04x}:{:04x})",
        chip.id, chip.revision, chip.vendor, chip.model
    );
    let settings = read_settings();
    match show_wifi(chip, settings.as_ref()) {
        Ok(wifi) => {
            if let Some(settings) = settings {
                stay_connected(wifi, &settings);
            }
        }
        Err(error) => println!("wifi: {error}"),
    }
}

fn read_settings() -> Option<Settings> {
    let file = match fat::read(settings::FILE) {
        Ok(file) => file,
        Err(error) => {
            println!("wifi: {}: {error}; nomes busco xarxes", settings::FILE);
            return None;
        }
    };
    Settings::parse(&file)
        .inspect_err(|error| println!("wifi: {}: {error}", settings::FILE))
        .ok()
}

/// Engega el firmware del xip i mostra les xarxes que troba.
fn show_wifi(chip: chip::Chip, settings: Option<&Settings>) -> Result<Wifi, wifi::Error> {
    const MAX_SHOWN: usize = 20;
    let start = timer::uptime_ms();
    let mut wifi = Wifi::start(chip, settings.map(|settings| settings.country))?;
    println!(
        "wifi: firmware en marxa en {} ms",
        timer::uptime_ms() - start
    );
    println!("wifi: {}", wifi.version()?);
    let [a, b, c, d, e, f] = wifi.mac_address();
    println!("wifi: MAC {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}");

    let networks = wifi.scan()?;
    println!("wifi: {} xarxes", networks.len());
    for network in networks.iter().take(MAX_SHOWN) {
        let name = match network.name.as_str() {
            "" => "(nom ocult)",
            name => name,
        };
        println!(
            "  {:>4} dBm  canal {:>2}  {:<6}  {name}",
            network.signal, network.channel, network.security
        );
    }
    Ok(wifi)
}

/// Es connecta a la xarxa, i s'hi torna a connectar si es talla.
fn stay_connected(mut wifi: Wifi, settings: &Settings) {
    const MIN_WAIT_MS: u64 = 5_000;
    const MAX_WAIT_MS: u64 = 60_000;
    /// Amb mal senyal, una contrasenya bona també pot fallar algun cop.
    const MAX_REJECTIONS: usize = 3;
    let mut wait = MIN_WAIT_MS;
    let mut rejections = 0;
    loop {
        println!("wifi: em connecto a {}...", settings.name);
        let error = match wifi.connect(settings) {
            Ok(network) => {
                println!(
                    "wifi: connectat a {} (canal {}, {} dBm)",
                    network.name, network.channel, network.signal
                );
                (wait, rejections) = (MIN_WAIT_MS, 0);
                let Err(error) = serve_network(&mut wifi, settings);
                error
            }
            Err(error) => error,
        };
        println!("wifi: {error}");
        if error.is_settings() {
            rejections += 1;
            if rejections == MAX_REJECTIONS {
                return println!("wifi: no ho torno a provar; revisa {}", settings::FILE);
            }
        }
        sched::sleep_ms(wait);
        wait = (wait * 2).min(MAX_WAIT_MS);
    }
}

/// Agafa una adreça IP, o la demana, respon als pings i es posa a l'hora. Només acaba si es
/// talla la connexió.
fn serve_network(wifi: &mut Wifi, settings: &Settings) -> Result<Infallible, wifi::Error> {
    let mut host = net::Host::new(wifi.mac_address(), settings.address, random_number);
    let zone = Zone::of_country(settings.country);
    loop {
        host.poll(timer::uptime_ms());
        while let Some(frame) = host.next_outgoing() {
            wifi.send_frame(&frame)?;
        }
        while let Some(notice) = host.next_notice() {
            match notice {
                Notice::BootTime(boot_time) => show_time(boot_time, zone),
                notice => println!("xarxa: {notice}"),
            }
        }
        if let Some(frame) = wifi.receive_frame(host.deadline())? {
            host.receive(&frame, timer::uptime_ms());
        }
    }
}

/// Posa el rellotge a l'hora i la mostra.
fn show_time(boot_time: u64, zone: Zone) {
    let correction = clock::set(boot_time);
    let now = Moment((boot_time + timer::uptime_ms()) / 1000, zone);
    match correction {
        None => println!("hora: {now}"),
        Some(correction) => println!("hora: {now} (ajustada {correction:+} ms)"),
    }
}

/// Número a l'atzar, o l'hora si el xip no en dona cap.
fn random_number() -> u64 {
    random::bytes().map_or(timer::uptime_ms(), u64::from_le_bytes)
}

/// Engega alhora tots els programes de la carpeta `programs` de la microSD.
fn start_programs() -> Result<(), fat::Error> {
    let entries = match fat::list(PROGRAMS) {
        Err(fat::Error::NotFound) => {
            println!("programes: no hi ha la carpeta {PROGRAMS}");
            return Ok(());
        }
        result => result?,
    };
    for entry in entries {
        let Some((name, extension)) = entry.name.rsplit_once('.') else {
            continue;
        };
        // Els que comencen amb un punt són ocults: macOS en crea.
        let is_program = extension.eq_ignore_ascii_case("elf") && !name.starts_with('.');
        if entry.is_directory || !is_program {
            continue;
        }
        let path = format!("{PROGRAMS}/{}", entry.name);
        let name = String::from(name);
        let started = sched::spawn("programa", move || {
            match Process::load(&path, String::new()).map(Process::run) {
                Ok(exit) => println!("programa {name}: {exit}"),
                Err(error) => println!("programa {name}: {error}"),
            }
        });
        if !started {
            return Err(fat::Error::NoMemory);
        }
    }
    Ok(())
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
