//! Requests to the GPU firmware (property channel of the mailbox).

use crate::{lock::Mutex, mmio, mmu, timer};
use core::arch::asm;

const READ: usize = mmio::MAILBOX;
const READ_STATUS: usize = mmio::MAILBOX + 0x18;
const WRITE: usize = mmio::MAILBOX + 0x20;
const WRITE_STATUS: usize = mmio::MAILBOX + 0x38;

const EMPTY: u32 = 1 << 30;
const FULL: u32 = 1 << 31;

const PROPERTY_CHANNEL: u32 = 8;
const SUCCESS: u32 = 0x8000_0000;
/// The GPU sees the RAM, bypassing its cache, from here on.
const GPU_UNCACHED: u32 = 0xC000_0000;
const TIMEOUT_MS: u64 = 1000;

/// Longest command line that is read.
pub const MAX_COMMAND_LINE: usize = 1024;

/// Request and response: the GPU answers in the same buffer. The 4 low bits of the address
/// hold the channel number, and the buffer takes up whole cache lines.
#[repr(C, align(64))]
pub struct Message<const N: usize>(pub [u32; N]);

/// Sends the request and waits for the response. Returns `false` if the firmware rejects it
/// or does not answer.
///
/// After `mmu::init`, the message must be in a `static`: the GPU needs its physical address,
/// and the stacks of the tasks have a different one.
pub fn call<const N: usize>(message: &mut Message<N>) -> bool {
    let pointer = message.0.as_mut_ptr();
    let request = pointer as u32 | GPU_UNCACHED | PROPERTY_CHANNEL;
    let deadline = timer::uptime_ms() + TIMEOUT_MS;

    sync(message);
    while mmio::read(WRITE_STATUS) & FULL != 0 {
        if timer::uptime_ms() > deadline {
            return false;
        }
    }
    mmio::write(WRITE, request);

    loop {
        while mmio::read(READ_STATUS) & EMPTY != 0 {
            if timer::uptime_ms() > deadline {
                return false;
            }
        }
        // There could be a response left from a request made by the firmware itself.
        if mmio::read(READ) == request {
            break;
        }
    }
    sync(message);
    message.0[1] == SUCCESS
}

/// Address where the RAM that the firmware leaves to the ARM ends; the rest is for the GPU.
/// It can only be called before `mmu::init`.
pub fn arm_memory_end() -> Option<usize> {
    #[rustfmt::skip]
    let mut message = Message([
        8 * 4, 0,
        0x10005, 8, 0, 0, 0, // response: address at 5 and size at 6
        0,
    ]);
    call(&mut message).then(|| message.0[5] as usize + message.0[6] as usize)
}

/// Powers up the microSD card and returns the maximum frequency, in Hz, of the main clock
/// of the GPU, from which the card clock is derived. The firmware may lower it at any
/// time, but never exceed it. It can only be called before `mmu::init`.
pub fn sd_clock() -> Option<u32> {
    const GET_MAX_RATE: u32 = 0x30004;
    const CORE: u32 = 4;
    // Normally it is already on: it does not matter if the firmware does not know the
    // request.
    #[rustfmt::skip]
    call(&mut Message([
        8 * 4, 0,
        0x28001, 8, 0, 0, 0b11, // power of the card: turn on and wait
        0,
    ]));
    clock_rate(GET_MAX_RATE, CORE)
}

/// Starts the clock of the Wi-Fi controller and returns its frequency, in Hz. It can only
/// be called before `mmu::init`.
pub fn wifi_clock() -> Option<u32> {
    const GET_RATE: u32 = 0x30002;
    const EMMC: u32 = 1;
    #[rustfmt::skip]
    call(&mut Message([
        8 * 4, 0,
        0x38001, 8, 0, EMMC, 1,
        0,
    ]));
    clock_rate(GET_RATE, EMMC)
}

fn clock_rate(request: u32, clock: u32) -> Option<u32> {
    #[rustfmt::skip]
    let mut message = Message([
        8 * 4, 0,
        request, 8, 0, clock, 0, // response at 6
        0,
    ]);
    (call(&mut message) && message.0[6] != 0).then_some(message.0[6])
}

/// Command line that the firmware gives to the kernel, filled up with zeros. It can only be
/// called before `mmu::init`.
pub fn command_line() -> [u8; MAX_COMMAND_LINE] {
    const WORDS: usize = MAX_COMMAND_LINE / 4;
    let mut message = Message([0; WORDS + 6]);
    message.0[0] = size_of_val(&message.0) as u32;
    message.0[2] = 0x50001;
    message.0[3] = MAX_COMMAND_LINE as u32;
    let mut line = [0; MAX_COMMAND_LINE];
    if call(&mut message) {
        for (bytes, word) in line.as_chunks_mut().0.iter_mut().zip(&message.0[5..]) {
            *bytes = word.to_le_bytes();
        }
    }
    line
}

/// Asks the firmware to use `tryboot.txt` instead of `config.txt`, only in the next start.
/// Returns `false` if it does not accept it.
pub fn request_trial() -> bool {
    const TRIAL: u32 = 1;
    MESSAGE.with(|message| {
        message.0 = [0; 16];
        #[rustfmt::skip]
        message.0[..10].copy_from_slice(&[
            10 * 4, 0,
            0x38064, 4, 0, TRIAL, // response at 4
            0x30048, 0, 0, // the board is about to restart
            0,
        ]);
        call(message) && message.0[4] & SUCCESS != 0
    })
}

/// The one used once the MMU is on, for one request at a time.
static MESSAGE: Mutex<Message<16>> = Mutex::new(Message([0; 16]));

/// Makes a request with up to two values, and returns those of the response. It can only be used
/// from tasks.
fn ask(request: u32, values: [u32; 2]) -> Option<[u32; 2]> {
    MESSAGE.with(|message| {
        message.0 = [0; 16];
        let [a, b] = values;
        message.0[..8].copy_from_slice(&[8 * 4, 0, request, 8, 0, a, b, 0]);
        let is_done = call(message) && message.0[4] & SUCCESS != 0;
        is_done.then(|| [message.0[5], message.0[6]])
    })
}

/// Temperature of the chip, in thousandths of a degree Celsius.
pub fn temperature() -> Option<u32> {
    ask(0x30006, [0, 0]).map(|[_, value]| value)
}

/// Frequency of the cores right now, in Hz.
pub fn core_clock() -> Option<u32> {
    const ARM: u32 = 3;
    let measured = ask(0x30047, [ARM, 0]).filter(|&[_, value]| value != 0);
    let [_, value] = measured.or_else(|| ask(0x30002, [ARM, 0]))?;
    Some(value)
}

/// Problems with the power supply or the temperature. The low bits are those of right now, and the
/// ones from 16 on, those since the start.
pub fn throttling() -> Option<u32> {
    ask(0x30046, [0, 0]).map(|[value, _]| value)
}

/// Code of the model of the board.
pub fn board_code() -> Option<u32> {
    ask(0x10002, [0, 0]).map(|[value, _]| value)
}

pub fn serial_number() -> Option<u64> {
    ask(0x10004, [0, 0]).map(|[low, high]| u64::from(high) << 32 | u64::from(low))
}

/// Date of the firmware of the GPU, in seconds since 1970.
pub fn firmware_date() -> Option<u32> {
    ask(0x1, [0, 0]).map(|[value, _]| value)
}

/// Completes the pending writes and removes the message from the caches, which the GPU does
/// not see.
fn sync<const N: usize>(message: &mut Message<N>) {
    let start = message.0.as_mut_ptr() as usize;
    // Before `mmu::init` the caches are off.
    if mmu::enabled() {
        for line in (start..start + size_of::<Message<N>>()).step_by(align_of::<Message<N>>()) {
            // SAFETY: `civac` does not change the content of memory.
            unsafe { asm!("dc civac, {}", in(reg) line, options(nostack)) };
        }
    }
    // SAFETY: it is only a barrier. It also tells the compiler that the content of the
    // message may change.
    unsafe { asm!("dsb sy", "/* {} */", in(reg) start, options(nostack)) };
}
