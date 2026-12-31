//! Requests to the GPU firmware (property channel of the mailbox).

use crate::{mmio, timer};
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

/// Request and response: the GPU answers in the same buffer. The alignment is mandatory:
/// the 4 low bits of the address hold the channel number.
#[repr(C, align(16))]
pub struct Message<const N: usize>(pub [u32; N]);

/// Sends the request and waits for the response. Returns `false` if the firmware rejects it
/// or does not answer.
///
/// It can only be called before `mmu::init`: the GPU does not see the ARM caches, and they
/// are not cleaned here.
pub fn call<const N: usize>(message: &mut Message<N>) -> bool {
    let pointer = message.0.as_mut_ptr();
    let request = pointer as u32 | GPU_UNCACHED | PROPERTY_CHANNEL;
    let deadline = timer::uptime_ms() + TIMEOUT_MS;

    memory_barrier(pointer);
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
    memory_barrier(pointer);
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

/// Completes pending writes and lets the compiler know that the content of the buffer may
/// change.
fn memory_barrier(buffer: *mut u32) {
    // SAFETY: it does nothing but the barrier.
    unsafe { asm!("dsb sy", "/* {} */", in(reg) buffer, options(nostack)) };
}
