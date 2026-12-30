//! Peticions al firmware de la GPU (canal de propietats de la mailbox).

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
/// La GPU veu la RAM, sense passar per la seva cache, a partir d'aquí.
const GPU_UNCACHED: u32 = 0xC000_0000;
const TIMEOUT_MS: u64 = 1000;

/// Petició i resposta: la GPU contesta al mateix buffer. L'alineació és
/// obligatòria: els 4 bits baixos de l'adreça porten el número de canal.
#[repr(C, align(16))]
pub struct Message<const N: usize>(pub [u32; N]);

/// Envia la petició i n'espera la resposta. Retorna `false` si el firmware la
/// rebutja o no contesta.
///
/// Només es pot cridar abans de `mmu::init`: la GPU no veu les caches de l'ARM,
/// i aquí no es netegen.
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
        // Podria quedar-hi una resposta d'una petició del firmware mateix.
        if mmio::read(READ) == request {
            break;
        }
    }
    memory_barrier(pointer);
    message.0[1] == SUCCESS
}

/// Adreça on s'acaba la RAM que el firmware deixa a l'ARM; la resta és de la GPU.
/// Només es pot cridar abans de `mmu::init`.
pub fn arm_memory_end() -> Option<usize> {
    #[rustfmt::skip]
    let mut message = Message([
        8 * 4, 0,
        0x10005, 8, 0, 0, 0, // resposta: adreça a 5 i mida a 6
        0,
    ]);
    call(&mut message).then(|| message.0[5] as usize + message.0[6] as usize)
}

/// Engega la microSD i retorna la freqüència màxima, en Hz, del rellotge principal de la
/// GPU, del qual surt el de la targeta. El firmware el pot abaixar en qualsevol moment,
/// però mai passar-ne. Només es pot cridar abans de `mmu::init`.
pub fn sd_clock() -> Option<u32> {
    const GET_MAX_RATE: u32 = 0x30004;
    const CORE: u32 = 4;
    // Normalment ja està engegada: tant és si el firmware no coneix la petició.
    #[rustfmt::skip]
    call(&mut Message([
        8 * 4, 0,
        0x28001, 8, 0, 0, 0b11, // alimentació de la targeta: engega i espera
        0,
    ]));
    clock_rate(GET_MAX_RATE, CORE)
}

/// Engega el rellotge del controlador del Wi-Fi i en retorna la freqüència, en Hz.
/// Només es pot cridar abans de `mmu::init`.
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
        request, 8, 0, clock, 0, // resposta a 6
        0,
    ]);
    (call(&mut message) && message.0[6] != 0).then_some(message.0[6])
}

/// Acaba les escriptures pendents i fa saber al compilador que el contingut del
/// buffer pot canviar.
fn memory_barrier(buffer: *mut u32) {
    // SAFETY: no executa res més que la barrera.
    unsafe { asm!("dsb sy", "/* {} */", in(reg) buffer, options(nostack)) };
}
