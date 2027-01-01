#![no_std]
#![no_main]

extern crate alloc;

#[path = "../programs/src/abi.rs"]
mod abi;
// Its macros are for all the others.
#[macro_use]
mod console;
mod admin;
#[path = "../programs/src/base64.rs"]
mod base64;
mod cable;
#[path = "../programs/src/calendar.rs"]
mod calendar;
mod chip;
mod clock;
mod cron;
mod crypto;
mod data;
#[path = "../programs/src/db/mod.rs"]
mod db;
mod dhcp;
mod dns;
mod elf;
mod emmc;
mod fat;
mod fatal;
mod file;
mod gpio;
mod hang;
mod heap;
mod i2c;
mod irq;
mod link;
mod lock;
mod log;
mod mailbox;
mod mdns;
mod mmio;
mod mmu;
mod net;
mod ntp;
mod origins;
mod pins;
mod probe;
mod process;
mod programs;
mod pwm;
mod random;
mod restart;
mod scan;
mod sched;
mod screen;
mod sd;
mod sdhost;
mod sdio;
mod services;
mod settings;
mod smp;
mod socket;
mod space;
mod spi;
mod tcp;
mod time;
mod timer;
mod trial;
mod uart;
mod update;
mod wake;
mod wifi;
mod wpa;
#[path = "../programs/src/tls/x25519.rs"]
mod x25519;
mod zone;

use abi::Error;
use alloc::{format, string::String, vec::Vec};
use cable::Cable;
use clock::Moment;
use console::Level;
use core::{
    arch::{asm, global_asm},
    iter,
    panic::PanicInfo,
    ptr,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use link::Adapter;
use net::Notice;
use settings::Settings;
use wifi::Wifi;
use zone::Zone;

global_asm!(include_str!("boot.s"));

/// `boot.s` jumps here with the stack and .bss ready, on core 0 and in EL1.
#[unsafe(no_mangle)]
extern "C" fn kernel_main() -> ! {
    // First of all: if this kernel is on trial and does not work, the watchdog must already
    // be running.
    let command_line = mailbox::command_line();
    let command_line = command_line.split(|&byte| byte == 0).next().unwrap_or(&[]);
    let command_line = str::from_utf8(command_line).unwrap_or_default().trim();
    let is_trial = trial::is_mark(command_line);
    let has_cable = cable::is_plugged_in(command_line);
    restart::init(command_line);
    match is_trial {
        true => restart::start_watchdog(),
        false => restart::stop_watchdog(),
    }

    uart::init();
    gpio::turn_on_led();
    let framebuffer = screen::init();
    // Never beyond what the MMU maps, even if the firmware offers more.
    let ram_end = mailbox::arm_memory_end().map_or(mmu::RAM_END, |end| end.min(mmu::RAM_END));

    let sd_clock = mailbox::sd_clock();
    i2c::init(sd_clock);
    spi::init(sd_clock);
    let wifi_clock = mailbox::wifi_clock();

    screen::write(
        concat!("\n  ZeroOS ", env!("CARGO_PKG_VERSION"), "\n\n"),
        screen::Color::White,
    );
    detail!("start", "ZeroOS {}", env!("CARGO_PKG_VERSION"));
    let cause = match (is_trial, restart::was_restarted()) {
        (true, _) => "restarted to try out this kernel",
        (false, true) => "restarted by itself",
        (false, false) => "plugged in",
    };
    note!("start", "{cause}");
    if framebuffer.is_none() {
        detail!("screen", "not available");
    }

    smp::capture();
    // After the UART and the screen, so that an error here can be seen.
    mmu::init(framebuffer);
    heap::init(ram_end);
    let memory = mebibytes(heap::free_bytes());

    irq::init();
    irq::init_core();
    timer::init();
    hang::init_core();
    irq::enable();
    let (running, cores) = (smp::start(), smp::CORES);
    note!(
        "start",
        "{memory} MiB of memory free, {running} of {cores} cores"
    );
    if running < cores {
        warning!("start", "some cores do not start");
    }

    if is_trial {
        trial::begin();
        assert!(sched::spawn("trial", trial::watch));
    }
    assert!(sched::spawn("beat", hang::beat));
    assert!(sched::spawn("init", move || {
        let card = sd::Card::new(sd_clock).map_err(fat::Error::from);
        let card = card.and_then(fat::mount);
        if card.is_ok() {
            // First of all: the log needs to know whether there is something on trial.
            trial::take_settings();
            let settings = trial::settings().unwrap_or_default();
            match settings::serial_colors(&settings) {
                Ok(has_colors) => console::set_serial_colors(has_colors),
                Err(error) => warning!("start", "{}: {error}", settings::FILE),
            }
            assert!(sched::spawn("log", move || log::run(sd_clock)));
            admin::start();
            assert!(sched::spawn("cron", cron::run));
        }
        // In a separate task: programs must not wait for it.
        let network = move || match has_cable {
            true => start_cable(),
            false => start_wifi(wifi_clock),
        };
        assert!(sched::spawn("wifi", network));
        assert!(sched::spawn("ready", wait_for_network));
        let start = || {
            data::prepare();
            programs::start_all()
        };
        if let Err(error) = card.and_then(|()| start()) {
            error!("card", "{error}");
        }
    }));
    sched::run()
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
            detail!("wifi", "{}", wifi::Pins);
            return error!("wifi", "{error}");
        }
        warning!("wifi", "{error}; restarting the chip");
    }
}

/// Task, instead of `start_wifi`: uses the cable of the emulator.
fn start_cable() {
    let Some(settings) = read_settings() else {
        return;
    };
    let mut cable = Cable::new();
    note!("net", "connected to the cable of the emulator");
    link::connected(&Cable::network(), false, cable.mac_address());
    if let Err(error) = serve_network(&mut cable, &settings, false) {
        error!("net", "{error}");
    }
    link::disconnected();
}

/// Turns on the chip, identifies it, and starts its firmware. Without settings, it only shows
/// the networks it finds.
fn start_chip(
    clock: Option<u32>,
    off_ms: u64,
    settings: Option<&Settings>,
) -> Result<Wifi, wifi::Error> {
    let chip = wifi::identify(clock, off_ms)?;
    detail!(
        "wifi",
        "chip {}, revision {} (SDIO {:04x}:{:04x})",
        chip.id,
        chip.revision,
        chip.vendor,
        chip.model
    );
    let start = timer::uptime_ms();
    let mut wifi = Wifi::start(chip, settings.map(|settings| settings.country))?;
    let elapsed = timer::uptime_ms() - start;
    detail!(
        "wifi",
        "firmware running in {elapsed} ms, {}",
        wifi.version()?
    );
    let [a, b, c, d, e, f] = wifi.mac_address();
    detail!(
        "wifi",
        "MAC {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}"
    );
    if settings.is_none() {
        show_networks(&mut wifi)?;
    }
    Ok(wifi)
}

fn read_settings() -> Option<Settings> {
    let file = match trial::settings() {
        Ok(file) => file,
        Err(error) => {
            warning!("wifi", "{}: {error}; only scanning", settings::FILE);
            if fat::open(settings::MISPLACED_FILE).is_ok() {
                let file = settings::MISPLACED_FILE;
                warning!(
                    "wifi",
                    "found {file}: move it out of system, next to config.txt"
                );
            }
            return None;
        }
    };
    let unknown = settings::unknown_lines(&file);
    if !unknown.is_empty() {
        warning!(
            "start",
            "{}: ignoring unknown lines: {unknown:?}",
            settings::FILE
        );
    }
    Settings::parse(&file)
        .inspect_err(|error| error!("wifi", "{}: {error}", settings::FILE))
        .ok()
}

/// Shows the networks that can be found from here.
fn show_networks(wifi: &mut Wifi) -> Result<(), wifi::Error> {
    const MAX_SHOWN: usize = 20;
    let networks = wifi.scan()?;
    note!("wifi", "{} networks", networks.len());
    for network in networks.iter().take(MAX_SHOWN) {
        let name = match network.name.as_str() {
            "" => "(hidden name)",
            name => name,
        };
        note!(
            "wifi",
            "  {:>4} dBm  channel {:>2}  {:<6}  {name}",
            network.signal,
            network.channel,
            network.security
        );
    }
    Ok(())
}

/// Connects to the network, and connects again if the connection is lost. If there is a second one,
/// it is used when the first one fails, which is always the first one to be tried.
fn stay_connected(mut wifi: Wifi, settings: &Settings) {
    const MIN_WAIT_MS: u64 = 5_000;
    const MAX_WAIT_MS: u64 = 60_000;
    /// With a weak signal, a correct password may also fail once in a while.
    const MAX_REJECTIONS: usize = 3;
    let mut wait = MIN_WAIT_MS;
    let mut logins: Vec<_> = settings.logins.iter().map(|login| (login, 0)).collect();
    let mut has_shown_networks = false;
    while !logins.is_empty() {
        let (mut was_connected, mut is_missing) = (false, false);
        for (login, rejections) in &mut logins {
            note!("wifi", "connecting to {}...", login.ssid);
            let error = match wifi.connect(login) {
                Ok(network) => {
                    note!(
                        "wifi",
                        "connected (channel {}, {} dBm)",
                        network.channel,
                        network.signal
                    );
                    (wait, *rejections, was_connected) = (MIN_WAIT_MS, 0, true);
                    let is_second = !ptr::eq(*login, &settings.logins[0]);
                    link::connected(&network, is_second, wifi.mac_address());
                    let result = serve_network(&mut wifi, settings, is_second);
                    link::disconnected();
                    match result {
                        Ok(()) => return,
                        Err(error) => error,
                    }
                }
                Err(error) => error,
            };
            warning!("wifi", "{error}");
            is_missing |= error.is_not_found();
            if error.is_settings() {
                *rejections += 1;
                if *rejections == MAX_REJECTIONS {
                    let file = settings::FILE;
                    error!("wifi", "not trying {} again; check {file}", login.ssid);
                }
            }
            if was_connected {
                break;
            }
        }
        logins.retain(|(_, rejections)| *rejections < MAX_REJECTIONS);
        // To find out whether the name is wrong, or the signal does not arrive.
        if is_missing && !was_connected && !has_shown_networks {
            has_shown_networks = true;
            if let Err(error) = show_networks(&mut wifi) {
                warning!("wifi", "{error}");
            }
        }
        if !logins.is_empty() {
            sched::sleep_ms(wait);
            wait = (wait * 2).min(MAX_WAIT_MS);
        }
    }
}

/// Makes the network available until the connection is lost or the board is about to restart.
fn serve_network(
    adapter: &mut dyn Adapter,
    settings: &Settings,
    is_second: bool,
) -> Result<(), wifi::Error> {
    socket::start(net::Host::new(
        adapter.mac_address(),
        settings.hostname.clone(),
        // It may not be good for the second network, and then nobody could reach the board.
        settings.address.filter(|_| !is_second),
        settings.time_server.clone(),
        random_number,
    ));
    let result = attend_network(adapter, settings.zone);
    socket::stop();
    if result.is_ok() {
        adapter.leave();
    }
    result
}

/// Takes an IP address, or asks for one, and a name, answers pings, sets the clock and handles the
/// connections of the programs and of whoever manages the board.
fn attend_network(adapter: &mut dyn Adapter, zone: Zone) -> Result<(), wifi::Error> {
    /// How often it checks whether the programs want something, or the board is about to
    /// restart.
    const CHECK_MS: u64 = 10;
    /// Frames that are handled before sending anything: one answer is enough for all of them.
    const MAX_FRAMES: usize = 8;
    /// How often it checks whether a frame has arrived, while the time of a ping is measured.
    const MEASURE_US: u64 = 100;
    while !restart::is_coming() {
        let now = timer::uptime_ms();
        // Programs cannot use the network meanwhile: nothing here waits for the chip.
        let work = socket::with_host(|host| {
            host.poll(now);
            let frames: Vec<_> = iter::from_fn(|| host.next_outgoing()).collect();
            let notices: Vec<_> = iter::from_fn(|| host.next_notice()).collect();
            (frames, notices, host.deadline(), host.is_measuring(now))
        });
        let Some((frames, notices, deadline, is_measuring)) = work else {
            return Ok(());
        };
        for frame in &frames {
            adapter.send_frame(frame)?;
        }
        for notice in notices {
            match notice {
                Notice::BootTime(boot_time) => show_time(boot_time, zone),
                Notice::Address(config) | Notice::FixedAddress(config) => {
                    note!("net", "{notice}");
                    if let Some(port) = admin::port() {
                        detail!("admin", "http://{}:{port}/", config.address);
                    }
                }
                Notice::Name(mdns::Event::Named(ref name)) => {
                    detail!("net", "{notice}");
                    let place = match admin::port() {
                        Some(port) => format!("http://{name}:{port}/"),
                        None => name.clone(),
                    };
                    if !show_ready(Some(&place)) {
                        note!("net", "the board is now at {place}");
                    }
                }
                Notice::TimeServer(..) | Notice::OtherName(mdns::Event::Named(_)) => {
                    detail!("net", "{notice}");
                }
                notice => warning!("net", "{notice}"),
            }
        }
        let (is_scan_wanted, is_signal_wanted) = link::take_requests();
        adapter.attend(is_scan_wanted, is_signal_wanted);
        let mut frames = Vec::new();
        let mut deadline = deadline.min(now + CHECK_MS);
        // Sleeping takes as long as many pings do: the time would be wrong.
        while is_measuring && frames.is_empty() && timer::uptime_ms() < deadline {
            timer::delay_us(MEASURE_US);
            frames.extend(adapter.receive_frame(0)?);
        }
        if !frames.is_empty() {
            deadline = 0;
        }
        while frames.len() < MAX_FRAMES
            && let Some(frame) = adapter.receive_frame(deadline)?
        {
            frames.push(frame);
            deadline = 0; // only those that are already here
        }
        if !frames.is_empty() {
            let now = timer::uptime_ms();
            socket::with_host(|host| frames.iter().for_each(|frame| host.receive(frame, now)));
        }
    }
    Ok(())
}

/// Tells once that the board has started, with how many problems and where its page is, if there
/// is a network. Returns `false` if it had been told already.
fn show_ready(place: Option<&str>) -> bool {
    static IS_SHOWN: AtomicBool = AtomicBool::new(false);
    if IS_SHOWN.swap(true, Relaxed) {
        return false;
    }
    let count = |count: u32, what: &str| match count {
        0 => None,
        1 => Some(format!("1 {what}")),
        _ => Some(format!("{count} {what}s")),
    };
    let has_network = place.is_some();
    let (errors, warnings) = console::problems();
    let problems = match (count(errors, "error"), count(warnings, "warning")) {
        (None, None) => String::new(),
        (Some(some), None) | (None, Some(some)) => format!(", with {some}"),
        (Some(errors), Some(warnings)) => format!(", with {errors} and {warnings}"),
    };
    let time = timer::uptime_ms();
    let (seconds, tenths) = (time / 1000, time % 1000 / 100);
    let place = match place {
        Some(place) => format!(": {place}"),
        None => ", without network".into(),
    };
    let level = match problems.is_empty() && has_network {
        true => Level::Ready,
        false => Level::Flawed,
    };
    let message = format_args!("ready in {seconds}.{tenths} s{problems}{place}");
    console::print(level, "start", message);
    true
}

/// Task: if there is no network, tells that the board has started anyway.
fn wait_for_network() {
    const MAX_WAIT_MS: u64 = 30_000;
    sched::sleep_ms(MAX_WAIT_MS);
    show_ready(None);
}

/// Sets the clock and shows the time.
fn show_time(boot_time: u64, zone: Zone) {
    let correction = clock::set(boot_time, zone);
    let now = Moment((boot_time + timer::uptime_ms()) / 1000, zone);
    match correction {
        None => note!("time", "{now}"),
        Some(correction) => detail!("time", "{now} (adjusted by {correction:+} ms)"),
    }
}

/// Random number, or the time if the chip does not give any.
fn random_number() -> u64 {
    random::bytes().map_or(timer::uptime_ms(), u64::from_le_bytes)
}

/// All exceptions except IRQs end up here (see `vectors` in `boot.s`). `lr` is the return
/// address of the last call, or close to it.
#[unsafe(no_mangle)]
extern "C" fn exception_handler(vector: u64, esr: u64, elr: u64, far: u64, lr: u64) -> ! {
    begin_fatal();
    let (core, task) = (smp::core_id(), task_name());
    if hang::is_alarm(vector) {
        fatal!("core {core}, {task}: hung, without attending to interrupts");
        fatal!("ELR={elr:#x} LR={lr:#x}");
    } else {
        let class = esr >> 26 & 0x3F;
        fatal!("EXCEPTION (core {core}, {task}, vector {vector}, class {class:#04x})");
        fatal!("ESR={esr:#010x} ELR={elr:#x} FAR={far:#x} LR={lr:#x}");
        // Class 0x25: memory access not allowed, from the kernel itself.
        if class == 0x25 && mmu::is_stack_guard(far as usize) {
            fatal!("stack overflow");
        }
    }
    fatal::save_and_restart();
    halt()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    begin_fatal();
    fatal!("core {}, {}: {info}", smp::core_id(), task_name());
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

/// Rounded, as on the administration page.
fn kibibytes(bytes: usize) -> usize {
    (bytes + (1 << 9)) >> 10
}

fn mebibytes(bytes: usize) -> usize {
    (bytes + (1 << 19)) >> 20
}

/// Stops the current core forever.
fn halt() -> ! {
    irq::disable_all();
    loop {
        // SAFETY: it only puts the core to sleep.
        unsafe { asm!("wfe", options(nomem, nostack)) };
    }
}
