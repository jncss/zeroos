//! A network cable for the emulator, which does not have the Wi-Fi chip: whole Ethernet frames go
//! through the second serial port (mini UART). It is only used if the command line says so, and
//! that of the boards does not. At the other end there is `tests/emulator/router.rs`.

use crate::{
    link::Adapter,
    mmio,
    scan::{Network, Security},
    sched, timer, wifi,
};
use alloc::vec::Vec;

/// Word of the command line.
const MARK: &str = "zeroos.cable";

const ENABLES: usize = mmio::AUX + 0x04;
const DATA: usize = mmio::AUX + 0x40;
const INTERRUPTS: usize = mmio::AUX + 0x44;
const LINE: usize = mmio::AUX + 0x4C;
const STATUS: usize = mmio::AUX + 0x54;
const CONTROL: usize = mmio::AUX + 0x60;

const ENABLE_UART: u32 = 1 << 0;
const LINE_8_BITS: u32 = 0b11;
const CONTROL_BOTH_WAYS: u32 = 0b11;
const STATUS_HAS_DATA: u32 = 1 << 0;
const STATUS_HAS_ROOM: u32 = 1 << 5;

/// Before each frame, its size: big-endian, as QEMU does with its own networks.
const HEADER: usize = 4;
const MAX_FRAME: usize = 2048;

const MAC_ADDRESS: [u8; 6] = [0x02, 0, 0, 0, 0, 0x02];

pub struct Cable {
    /// Part of a frame, with its header.
    arrived: Vec<u8>,
}

pub fn is_plugged_in(command_line: &str) -> bool {
    command_line.split_whitespace().any(|word| word == MARK)
}

impl Cable {
    pub fn new() -> Self {
        mmio::write(ENABLES, mmio::read(ENABLES) | ENABLE_UART);
        mmio::write(INTERRUPTS, 0);
        mmio::write(LINE, LINE_8_BITS);
        mmio::write(CONTROL, CONTROL_BOTH_WAYS);
        Self {
            arrived: Vec::new(),
        }
    }

    /// What is shown instead of the Wi-Fi network.
    pub fn network() -> Network {
        Network {
            name: "cable".into(),
            address: [0; 6],
            channel: 0,
            radio_channel: None,
            signal: 0,
            security: Security::Open,
            rsn: None,
        }
    }

    /// Returns a frame if what has arrived completes it.
    fn add(&mut self, byte: u8) -> Option<Vec<u8>> {
        self.arrived.push(byte);
        let size = u32::from_be_bytes(*self.arrived.first_chunk()?) as usize;
        if size > MAX_FRAME {
            self.arrived.clear();
            return None;
        }
        if self.arrived.len() < HEADER + size {
            return None;
        }
        let frame = self.arrived.split_off(HEADER);
        self.arrived.clear();
        Some(frame)
    }
}

impl Adapter for Cable {
    fn mac_address(&self) -> [u8; 6] {
        MAC_ADDRESS
    }

    fn send_frame(&mut self, frame: &[u8]) -> Result<(), wifi::Error> {
        let header = (frame.len() as u32).to_be_bytes();
        for &byte in header.iter().chain(frame) {
            while mmio::read(STATUS) & STATUS_HAS_ROOM == 0 {
                core::hint::spin_loop();
            }
            mmio::write(DATA, byte.into());
        }
        Ok(())
    }

    fn receive_frame(&mut self, deadline: u64) -> Result<Option<Vec<u8>>, wifi::Error> {
        loop {
            while mmio::read(STATUS) & STATUS_HAS_DATA != 0 {
                if let Some(frame) = self.add(mmio::read(DATA) as u8) {
                    return Ok(Some(frame));
                }
            }
            if timer::uptime_ms() >= deadline {
                return Ok(None);
            }
            // The rest of a frame comes at once.
            if self.arrived.is_empty() {
                sched::sleep_ms(1);
            }
        }
    }

    fn leave(&mut self) {}

    fn attend(&mut self, is_scan_wanted: bool, _is_signal_wanted: bool) {
        if is_scan_wanted {
            crate::link::scanned(Ok(Vec::new()));
        }
    }
}
