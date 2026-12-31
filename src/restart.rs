//! Restarting the board, and its watchdog: a timer of the chip that restarts it by itself
//! if the kernel stops attending to it.

use crate::{irq, mmio};
use core::{
    hint::spin_loop,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

const CONTROL: usize = mmio::POWER + 0x1C;
const STATUS: usize = mmio::POWER + 0x20;
const WATCHDOG: usize = mmio::POWER + 0x24;

/// The chip ignores the writes without it.
const PASSWORD: u32 = 0x5A << 24;

/// What to do when the time of the watchdog runs out.
const CONTROL_ACTION: u32 = 0b11 << 4;
const CONTROL_RESTART: u32 = 0b10 << 4;
/// Value of the register when the watchdog is off.
const CONTROL_OFF: u32 = 0x102;

/// The board has just been given power. After a restart there is nothing: the firmware
/// clears the bits that would tell its cause.
const STATUS_POWER_ON: u32 = 1 << 12;
/// Partition that the firmware must boot from, in alternate bits. 0: the usual one.
const STATUS_PARTITION: u32 = 0x555;

/// The watchdog counts down in units of 1/65536 s, and it has 20 bits.
const TICKS_PER_SECOND: u32 = 1 << 16;
const WATCHDOG_TICKS: u32 = 15 * TICKS_PER_SECOND;
const NOW_TICKS: u32 = 10;

static IS_COMING: AtomicBool = AtomicBool::new(false);

/// Word of the command line for QEMU: its watchdog restarts the board as soon as it is
/// started.
const NO_WATCHDOG_MARK: &str = "zeroos.nowatchdog";
static HAS_WATCHDOG: AtomicBool = AtomicBool::new(true);

/// Notes whether the watchdog can be used, from the command line given by the firmware.
pub fn init(command_line: &str) {
    let mut words = command_line.split_whitespace();
    HAS_WATCHDOG.store(!words.any(|word| word == NO_WATCHDOG_MARK), Relaxed);
}

/// Tells the other tasks that the board is about to restart.
pub fn announce() {
    IS_COMING.store(true, Relaxed);
}

pub fn is_coming() -> bool {
    IS_COMING.load(Relaxed)
}

/// From here on, if `feed_watchdog` is not called at least every 15 seconds, the board
/// restarts.
pub fn start_watchdog() {
    if HAS_WATCHDOG.load(Relaxed) {
        restart_in(WATCHDOG_TICKS);
    }
}

pub fn feed_watchdog() {
    mmio::write(WATCHDOG, PASSWORD | WATCHDOG_TICKS);
}

pub fn stop_watchdog() {
    mmio::write(CONTROL, PASSWORD | CONTROL_OFF);
}

/// Cause of the last start, as the chip gives it.
pub fn status() -> u32 {
    mmio::read(STATUS)
}

/// Tells whether the board has restarted by itself, instead of having been plugged in.
pub fn was_restarted() -> bool {
    status() & STATUS_POWER_ON == 0
}

/// Restarts the board right now.
pub fn restart() -> ! {
    leave(0)
}

/// Turns off the board right now, until it is unplugged and plugged in again: the firmware stops
/// when it is asked for the last partition.
pub fn power_off() -> ! {
    leave(STATUS_PARTITION)
}

fn leave(partition: u32) -> ! {
    irq::disable();
    mmio::write(STATUS, PASSWORD | status() & !STATUS_PARTITION | partition);
    restart_in(NOW_TICKS);
    loop {
        spin_loop();
    }
}

fn restart_in(ticks: u32) {
    mmio::write(WATCHDOG, PASSWORD | ticks);
    let control = mmio::read(CONTROL) & !CONTROL_ACTION;
    mmio::write(CONTROL, PASSWORD | control | CONTROL_RESTART);
}
