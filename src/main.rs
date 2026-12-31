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
mod fatal;
mod gpio;
mod hang;
mod heap;
mod irq;
mod lock;
mod log;
mod mailbox;
mod mmio;
mod mmu;
mod net;
mod ntp;
mod pins;
mod process;
mod random;
mod restart;
mod scan;
mod sched;
mod screen;
mod sd;
mod sdhost;
mod sdio;
mod settings;
mod smp;
mod socket;
mod space;
mod tcp;
mod timer;
mod trial;
mod uart;
mod update;
mod web;
mod wifi;
mod wpa;
mod zone;

use alloc::{format, string::String, sync::Arc, vec::Vec};
use clock::Moment;
use core::{
    arch::{asm, global_asm},
    hint::black_box,
    iter,
    panic::PanicInfo,
    sync::atomic::{
        AtomicUsize,
        Ordering::{Acquire, Release},
    },
};
use net::Notice;
use process::Process;
use settings::Settings;
use update::Guard;
use web::Site;
use wifi::Wifi;
use zone::Zone;

global_asm!(include_str!("boot.s"));

/// Directory of the microSD card with the programs.
const PROGRAMS: &str = "programs";

/// `boot.s` jumps here with the stack and .bss ready, on core 0 and in EL1.
#[unsafe(no_mangle)]
extern "C" fn kernel_main(dtb: usize) -> ! {
    // First of all: if this kernel is on trial and does not work, the watchdog must already
    // be running.
    let command_line = mailbox::command_line();
    let command_line = command_line.split(|&byte| byte == 0).next().unwrap_or(&[]);
    let command_line = str::from_utf8(command_line).unwrap_or_default().trim();
    let is_trial = trial::is_mark(command_line);
    restart::init(command_line);
    match is_trial {
        true => restart::start_watchdog(),
        false => restart::stop_watchdog(),
    }

    uart::init();
    gpio::led_init();
    let framebuffer = screen::init();
    // Never beyond what the MMU maps, even if the firmware offers more.
    let ram_end = mailbox::arm_memory_end().map_or(mmu::RAM_END, |end| end.min(mmu::RAM_END));

    let sd_clock = mailbox::sd_clock();
    let wifi_clock = mailbox::wifi_clock();

    println!();
    println!("zeroos {}", env!("CARGO_PKG_VERSION"));
    println!("exception level: EL{}", current_el());
    println!("device tree: {dtb:#x}");
    let cause = match (is_trial, restart::was_restarted()) {
        (true, _) => "restarted to try out this kernel",
        (false, true) => "restarted by itself",
        (false, false) => "plugged in",
    };
    println!("start: {cause} ({:#x})", restart::status());
    if is_trial {
        println!("command line: {command_line}");
    }

    match &framebuffer {
        Some(memory) => println!("framebuffer: {memory:#x?}"),
        None => println!("framebuffer: not available"),
    }

    smp::capture();
    // After the UART and the screen, so that an error here can be seen.
    mmu::init(framebuffer);
    println!("MMU and caches enabled");

    heap::init(ram_end);
    println!("dynamic memory: {} MB", heap::free_bytes() >> 20);

    irq::init();
    irq::init_core();
    timer::init();
    hang::init_core();
    irq::enable();
    println!("timer: {} interrupts/s", timer::TICK_HZ);

    println!("cores running: {} of {}", smp::start(), smp::CORES);

    if is_trial {
        trial::begin();
        assert!(sched::spawn("trial", trial::watch));
    }
    assert!(sched::spawn("beat", hang::beat));
    assert!(sched::spawn("led", blink));
    // assert!(sched::spawn("status", report));
    // In this order: the self-test measures memory that nobody else must touch.
    assert!(sched::spawn("init", move || {
        self_test();
        let card = show_card(sd_clock, is_trial);
        if card.is_ok() {
            // First of all: the log needs to know whether there is something on trial.
            trial::take_settings();
            assert!(sched::spawn("log", move || log::run(sd_clock)));
        }
        // In a separate task: programs must not wait for it.
        assert!(sched::spawn("wifi", move || start_wifi(wifi_clock)));
        if let Err(error) = card.and_then(|()| start_programs()) {
            println!("microSD: {error}");
        }
    }));
    sched::run()
}

/// Task: blinks the LED.
fn blink() {
    loop {
        gpio::led_set(true);
        sched::sleep_ms(500);
        gpio::led_set(false);
        sched::sleep_ms(500);
    }
}

/// Task: reports every second that the system is still alive.
fn report() {
    loop {
        sched::sleep_ms(1000);
        println!(
            "alive: {} ms, ticks per core: {:?}",
            timer::uptime_ms(),
            core::array::from_fn::<_, { smp::CORES }, _>(timer::ticks)
        );
    }
}

/// Checks at boot that creating and ending tasks works, and that all their memory is given
/// back.
fn self_test() {
    const ROUNDS: usize = 4;
    const TASKS: usize = 250;

    // The first round does not count for memory: it makes the queues and the page tables
    // grow, and they do not shrink afterwards.
    let mut free = 0;
    for round in 0..ROUNDS {
        let done = Arc::new(AtomicUsize::new(0));
        for number in 0..TASKS {
            let done = done.clone();
            assert!(sched::spawn("test", move || {
                // Fill a piece of stack, let the others run and check that nobody has
                // touched it.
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
        sched::sleep_ms(50); // let the last ones be freed
        if round == 0 {
            free = heap::free_bytes();
        }
    }
    println!(
        "self-test: {} tasks correct, {} bytes lost",
        ROUNDS * TASKS,
        free as isize - heap::free_bytes() as isize
    );
}

/// Shows the content of the microSD card and checks that it is read correctly.
fn show_card(clock: Option<u32>, is_trial: bool) -> Result<(), fat::Error> {
    fat::mount(sd::Card::new(clock)?)?;
    let entries = fat::list("/")?;
    println!("microSD: {} entries in the root", entries.len());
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
        println!("read: {}, {} KB in {elapsed} ms", largest.name, size >> 10);
    }

    // The file the kernel was loaded from must be identical to memory.
    match trial::kernel_path(is_trial) {
        Ok(path) => match fat::read(&path) {
            Ok(file) if file.starts_with(mmu::kernel_image()) => {
                println!("{path}: matches the running kernel");
            }
            Ok(_) => println!("{path}: DIFFERS from the running kernel"),
            Err(error) => println!("{path}: {error}"),
        },
        Err(error) => println!("{error}"),
    }
    Ok(())
}

/// Task: starts the Wi-Fi and keeps the connection to the network in `settings.txt`.
fn start_wifi(clock: Option<u32>) {
    /// Time that the chip is off before each attempt to start it. If the board is unplugged
    /// for just a moment, the chip keeps some charge and may start badly.
    const OFF_MS: [u64; 4] = [200, 1_000, 3_000, 10_000];
    let settings = read_settings();
    for (attempt, off_ms) in (1..).zip(OFF_MS) {
        let error = match start_chip(clock, off_ms, settings.as_ref()) {
            Ok(wifi) => {
                if let Some(settings) = settings {
                    stay_connected(wifi, &settings);
                }
                return;
            }
            Err(error) => error,
        };
        if !error.is_temporary() || attempt == OFF_MS.len() {
            return println!("wifi: {error}\nwifi: {}", wifi::Pins);
        }
        println!("wifi: {error}; restarting the chip");
    }
}

/// Turns on the chip, identifies it, and starts its firmware.
fn start_chip(
    clock: Option<u32>,
    off_ms: u64,
    settings: Option<&Settings>,
) -> Result<Wifi, wifi::Error> {
    let chip = wifi::identify(clock, off_ms)?;
    println!(
        "wifi: chip {}, revision {} (SDIO {:04x}:{:04x})",
        chip.id, chip.revision, chip.vendor, chip.model
    );
    show_wifi(chip, settings)
}

fn read_settings() -> Option<Settings> {
    let file = match trial::settings() {
        Ok(file) => file,
        Err(error) => {
            println!("wifi: {}: {error}; only scanning", settings::FILE);
            if fat::open(settings::OLD_FILE).is_ok() {
                let (old, new) = (settings::OLD_FILE, settings::FILE);
                println!("wifi: {old} is now called {new}: rename it");
            }
            if fat::open(settings::MISPLACED_FILE).is_ok() {
                let file = settings::MISPLACED_FILE;
                println!("wifi: found {file}: move it out of system, next to config.txt");
            }
            return None;
        }
    };
    let unknown = settings::unknown_lines(&file);
    if !unknown.is_empty() {
        println!("{}: ignoring unknown lines: {unknown:?}", settings::FILE);
    }
    Settings::parse(&file)
        .inspect_err(|error| println!("wifi: {}: {error}", settings::FILE))
        .ok()
}

/// Starts the firmware of the chip and shows the networks it finds.
fn show_wifi(chip: chip::Chip, settings: Option<&Settings>) -> Result<Wifi, wifi::Error> {
    const MAX_SHOWN: usize = 20;
    let start = timer::uptime_ms();
    let mut wifi = Wifi::start(chip, settings.map(|settings| settings.country))?;
    println!(
        "wifi: firmware running in {} ms",
        timer::uptime_ms() - start
    );
    println!("wifi: {}", wifi.version()?);
    let [a, b, c, d, e, f] = wifi.mac_address();
    println!("wifi: MAC {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}");

    let networks = wifi.scan()?;
    println!("wifi: {} networks", networks.len());
    for network in networks.iter().take(MAX_SHOWN) {
        let name = match network.name.as_str() {
            "" => "(hidden name)",
            name => name,
        };
        println!(
            "  {:>4} dBm  channel {:>2}  {:<6}  {name}",
            network.signal, network.channel, network.security
        );
    }
    Ok(wifi)
}

/// Connects to the network, and connects again if the connection is lost.
fn stay_connected(mut wifi: Wifi, settings: &Settings) {
    const MIN_WAIT_MS: u64 = 5_000;
    const MAX_WAIT_MS: u64 = 60_000;
    /// With a weak signal, a correct password may also fail once in a while.
    const MAX_REJECTIONS: usize = 3;
    let mut wait = MIN_WAIT_MS;
    let mut rejections = 0;
    let key = settings.update_key.as_deref();
    let guard = key.and_then(|key| Guard::new(key, random::bytes));
    if key.is_some() && guard.is_none() {
        println!("update: not available: there are no random numbers");
    }
    let mut server = web::Server::new(guard);
    loop {
        println!("wifi: connecting to {}...", settings.ssid);
        let error = match wifi.connect(settings) {
            Ok(network) => {
                println!(
                    "wifi: connected to {} (channel {}, {} dBm)",
                    network.name, network.channel, network.signal
                );
                (wait, rejections) = (MIN_WAIT_MS, 0);
                match serve_network(&mut wifi, settings, &mut server) {
                    Ok(()) => return,
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        println!("wifi: {error}");
        if error.is_settings() {
            rejections += 1;
            if rejections == MAX_REJECTIONS {
                return println!("wifi: not trying again; check {}", settings::FILE);
            }
        }
        sched::sleep_ms(wait);
        wait = (wait * 2).min(MAX_WAIT_MS);
    }
}

/// Makes the network available until the connection is lost or the board is about to restart.
fn serve_network(
    wifi: &mut Wifi,
    settings: &Settings,
    server: &mut web::Server,
) -> Result<(), wifi::Error> {
    socket::start(net::Host::new(
        wifi.mac_address(),
        settings.address,
        settings.time_server.clone(),
        web::PORT,
        random_number,
    ));
    let result = attend_network(wifi, settings.zone, server);
    socket::stop();
    if result.is_ok() {
        wifi.leave();
    }
    result
}

/// Takes an IP address, or asks for one, answers pings, sets the clock, shows a web page,
/// receives updates and handles the connections of the programs.
fn attend_network(
    wifi: &mut Wifi,
    zone: Zone,
    server: &mut web::Server,
) -> Result<(), wifi::Error> {
    /// How often it checks whether the programs want something, or the board is about to
    /// restart.
    const CHECK_MS: u64 = 10;
    let mut board = Board { zone };
    let mut has_visitors = false;
    while !restart::is_coming() {
        let now = timer::uptime_ms();
        // Programs cannot use the network meanwhile: nothing here waits for the chip.
        let work = socket::with_host(|host| {
            let visitor = server.serve(host.accepted(), now, &mut board);
            host.poll(now);
            let frames: Vec<_> = iter::from_fn(|| host.next_outgoing()).collect();
            let notices: Vec<_> = iter::from_fn(|| host.next_notice()).collect();
            let deadline = host.deadline().min(server.deadline(host.accepted()));
            (visitor, frames, notices, deadline)
        });
        let Some((visitor, frames, notices, deadline)) = work else {
            return Ok(());
        };
        if let Some(visitor) = visitor
            && !has_visitors
        {
            has_visitors = true;
            println!("web: first visit, from {visitor}");
        }
        for frame in &frames {
            wifi.send_frame(frame)?;
        }
        for notice in notices {
            match notice {
                Notice::BootTime(boot_time) => show_time(boot_time, zone),
                Notice::Address(config) | Notice::FixedAddress(config) => {
                    println!("net: {notice}\nweb: http://{}/", config.address);
                }
                notice => println!("net: {notice}"),
            }
        }
        if let Some(frame) = wifi.receive_frame(deadline.min(now + CHECK_MS))? {
            socket::with_host(|host| host.receive(&frame, timer::uptime_ms()));
        }
    }
    Ok(())
}

/// What the web server shows and does.
struct Board {
    zone: Zone,
}

impl Board {
    /// For the dates of the files, in seconds since 1970.
    fn local_time(&self) -> Option<u64> {
        let time = clock::at(timer::uptime_ms())?;
        let (_, offset) = self.zone.at(time);
        Some(time.saturating_add_signed(offset))
    }
}

impl Site for Board {
    /// State of the board. Anybody on the network can see it.
    fn page(&self) -> String {
        let uptime = timer::uptime_ms();
        let seconds = uptime / 1000;
        let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
        let time = match clock::at(uptime) {
            Some(time) => format!("{}", Moment(time, self.zone)),
            None => String::from("unknown"),
        };
        let state = |subject| match trial::is_on_trial() && trial::subject() == subject {
            true => "on trial",
            false => "usual",
        };
        web::page(&[
            ("Version", env!("CARGO_PKG_VERSION").into()),
            ("Kernel", state("kernel").into()),
            ("Settings", state("settings").into()),
            (
                "Running for",
                format!("{hours} h {minutes} min {} s", seconds % 60),
            ),
            ("Time", time),
            ("Free memory", format!("{} MB", heap::free_bytes() >> 20)),
        ])
    }

    fn update_status(&self) -> String {
        trial::status()
    }

    fn install(&mut self, kernel: Vec<u8>) -> Result<bool, String> {
        trial::install(kernel).map_err(|error| format!("{error}"))
    }

    fn confirm(&mut self) -> Result<(), String> {
        trial::confirm(self.local_time()).map_err(|error| format!("{error}"))
    }

    fn try_settings(&mut self, file: &[u8]) -> Result<Option<String>, String> {
        let current = trial::settings().map_err(|error| format!("{}: {error}", settings::FILE))?;
        if file == current {
            return Ok(None);
        }
        let new = Settings::parse(file).map_err(|error| format!("{error}"))?;
        let unknown = settings::unknown_lines(file);
        if !unknown.is_empty() {
            return Err(format!("these lines are not settings: {unknown:?}"));
        }
        // Whoever sends it would not be able to confirm it, nor to update the board any more.
        let key = Settings::parse(&current)
            .ok()
            .and_then(|old| old.update_key);
        if new.update_key != key {
            return Err("\"update.key\" can only be changed on the card".into());
        }
        trial::install_settings(file).map_err(|error| format!("{error}"))?;
        Ok(Some(settings::changes(&current, file)))
    }

    fn write_program(&mut self, name: &str, content: &[u8]) -> Result<bool, String> {
        if !trial::is_idle() {
            return Err(format!("{}", trial::Error::Busy));
        }
        let path = format!("{PROGRAMS}/{name}");
        let result = fat::write(&path, content, self.local_time());
        match &result {
            Ok(true) => println!("update: {path} written, {} KB", content.len() >> 10),
            Ok(false) => {}
            Err(error) => println!("update: {path}: {error}"),
        }
        result.map_err(|error| format!("{path}: {error}"))
    }

    fn restart(&mut self) -> Result<(), String> {
        trial::restart().map_err(|error| format!("{error}"))
    }

    fn logs(&self) -> Result<Vec<(u32, usize)>, String> {
        log::save()
            .and_then(|()| log::list())
            .map_err(|error| format!("{error}"))
    }

    fn log(&self, number: u32) -> Result<Option<String>, String> {
        log::read(number).map_err(|error| format!("{error}"))
    }
}

/// Sets the clock and shows the time.
fn show_time(boot_time: u64, zone: Zone) {
    let correction = clock::set(boot_time);
    let now = Moment((boot_time + timer::uptime_ms()) / 1000, zone);
    match correction {
        None => println!("time: {now}"),
        Some(correction) => println!("time: {now} (adjusted by {correction:+} ms)"),
    }
}

/// Random number, or the time if the chip does not give any.
fn random_number() -> u64 {
    random::bytes().map_or(timer::uptime_ms(), u64::from_le_bytes)
}

/// Starts at once the programs chosen in the settings or, if they do not say anything,
/// all of them.
fn start_programs() -> Result<(), fat::Error> {
    let file = trial::settings().unwrap_or_default();
    let names = match settings::startup(&file) {
        Some(names) => names.map(String::from).collect(),
        None => list_programs()?,
    };
    for name in names {
        if !sched::spawn("program", move || keep_running(&name)) {
            return Err(fat::Error::NoMemory);
        }
    }
    Ok(())
}

/// Runs a program and, each time it fails, starts it again. The more it fails in a row, the
/// longer it waits.
fn keep_running(name: &str) {
    const MIN_WAIT_MS: u64 = 1_000;
    const MAX_WAIT_MS: u64 = 300_000;
    /// A failure after running for this long has nothing to do with the previous ones.
    const STABLE_MS: u64 = 60_000;
    let path = format!("{PROGRAMS}/{name}.elf");
    let mut wait = MIN_WAIT_MS;
    loop {
        let start = timer::uptime_ms();
        let (end, must_repeat) = match Process::load(&path, String::new()).map(Process::run) {
            Ok(exit) => (format!("{exit}"), exit.is_failure()),
            Err(error) => (format!("{error}"), error.is_temporary()),
        };
        if !must_repeat {
            return println!("program {name}: {end}");
        }
        if timer::uptime_ms() - start >= STABLE_MS {
            wait = MIN_WAIT_MS;
        }
        println!(
            "program {name}: {end}; starting it again in {} s",
            wait / 1000
        );
        sched::sleep_ms(wait);
        wait = (wait * 2).min(MAX_WAIT_MS);
    }
}

/// Names of the programs on the microSD card, without the extension.
fn list_programs() -> Result<Vec<String>, fat::Error> {
    let entries = match fat::list(PROGRAMS) {
        Err(fat::Error::NotFound) => {
            println!("programs: there is no {PROGRAMS} directory");
            return Ok(Vec::new());
        }
        result => result?,
    };
    let files = entries.iter().filter(|entry| !entry.is_directory);
    let names = files.filter_map(|entry| {
        let (name, extension) = entry.name.rsplit_once('.')?;
        // Those starting with a dot are hidden: macOS creates them.
        let is_program = extension.eq_ignore_ascii_case("elf") && !name.starts_with('.');
        is_program.then(|| name.into())
    });
    Ok(names.collect())
}

fn current_el() -> u64 {
    let el: u64;
    // SAFETY: it only reads a system register.
    unsafe { asm!("mrs {}, CurrentEL", out(reg) el, options(nomem, nostack)) };
    el >> 2
}

/// All exceptions except IRQs end up here (see `vectors` in `boot.s`). `lr` is the return
/// address of the last call, or close to it.
#[unsafe(no_mangle)]
extern "C" fn exception_handler(vector: u64, esr: u64, elr: u64, far: u64, lr: u64) -> ! {
    begin_fatal();
    let (core, task) = (smp::core_id(), task_name());
    if hang::is_alarm(vector) {
        println!("*** core {core}, {task}: hung, without attending to interrupts");
        println!("ELR={elr:#x} LR={lr:#x}");
    } else {
        let class = esr >> 26 & 0x3F;
        println!("*** EXCEPTION (core {core}, {task}, vector {vector}, class {class:#04x})");
        println!("ESR={esr:#010x} ELR={elr:#x} FAR={far:#x} LR={lr:#x}");
        // Class 0x25: memory access not allowed, from the kernel itself.
        if class == 0x25 && mmu::is_stack_guard(far as usize) {
            println!("stack overflow");
        }
    }
    fatal::save_and_restart();
    halt()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    begin_fatal();
    println!("*** core {}, {}: {info}", smp::core_id(), task_name());
    fatal::save_and_restart();
    halt()
}

/// Stops the other cores before reporting an error. If another core is already reporting
/// one, this one stops.
fn begin_fatal() {
    irq::disable_all();
    // The time of the watchdog is for saving the error.
    restart::feed_watchdog();
    if !smp::stop_others() {
        halt();
    }
    pins::stop_all();
    println!();
}

/// What this core was running, for error messages.
fn task_name() -> &'static str {
    sched::current_name().unwrap_or("no task")
}

/// Stops the board, until it is unplugged.
fn stop() -> ! {
    begin_fatal();
    restart::stop_watchdog();
    halt()
}

/// Stops the current core forever.
fn halt() -> ! {
    irq::disable_all();
    loop {
        // SAFETY: it only puts the core to sleep.
        unsafe { asm!("wfe", options(nomem, nostack)) };
    }
}
