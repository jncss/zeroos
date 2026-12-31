//! Wi-Fi networks found: parsing of the firmware events that report them.
//!
//! The content comes from outside, and anyone can corrupt it on purpose: no size is taken
//! for granted.

use crate::wpa;
use alloc::{string::String, vec::Vec};
use core::fmt;

#[derive(Debug, PartialEq)]
pub struct Network {
    /// Empty if the network hides its name.
    pub name: String,
    /// Address of the access point.
    pub address: [u8; 6],
    pub channel: u8,
    /// The same channel, with the band and the width, in the format of the firmware.
    pub radio_channel: Option<u16>,
    /// Strength, in dBm: the closer to zero, the stronger.
    pub signal: i16,
    pub security: Security,
    /// Element with the ciphers it accepts, if it uses WPA2 or WPA3.
    pub rsn: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Security {
    Open,
    Wep,
    Wpa,
    /// WPA2 or WPA3.
    Rsn,
}

impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.pad(match self {
            Security::Open => "open",
            Security::Wep => "WEP",
            Security::Wpa => "WPA",
            Security::Rsn => "WPA2/3",
        })
    }
}

/// Firmware event.
pub struct Event {
    pub kind: u32,
    pub flags: u16,
    pub status: u32,
    pub reason: u32,
    pub data: Vec<u8>,
}

impl Event {
    /// Parses a packet from the event channel: a header of variable size, an Ethernet
    /// frame of a type specific to Broadcom, and the event.
    pub fn parse(packet: &[u8]) -> Option<Self> {
        const ETHERNET_KIND: usize = 12;
        const BROADCOM: [u8; 2] = [0x88, 0x6C];
        const FLAGS: usize = 26;
        const KIND: usize = 28;
        const STATUS: usize = 32;
        const REASON: usize = 36;
        const SIZE: usize = 44;
        const DATA: usize = 72;
        let frame = frame(packet)?;
        if bytes(frame, ETHERNET_KIND)? != BROADCOM {
            return None;
        }
        let size = u32::from_be_bytes(bytes(frame, SIZE)?) as usize;
        let data = frame.get(DATA..)?.get(..size)?;
        Some(Self {
            kind: u32::from_be_bytes(bytes(frame, KIND)?),
            flags: u16::from_be_bytes(bytes(frame, FLAGS)?),
            status: u32::from_be_bytes(bytes(frame, STATUS)?),
            reason: u32::from_be_bytes(bytes(frame, REASON)?),
            data: data.to_vec(),
        })
    }
}

/// Ethernet frame of an event or data packet, after a header of variable size.
pub fn frame(packet: &[u8]) -> Option<&[u8]> {
    let start = 4 + *packet.get(3)? as usize * 4;
    packet.get(start..)
}

/// Adds to `networks` those in an event with results.
pub fn add_results(networks: &mut Vec<Network>, data: &[u8]) {
    const COUNT: usize = 10;
    const RECORDS: usize = 12;
    const RECORD_SIZE: usize = 4;
    /// If there are more, they would not fit anywhere.
    const MAX_NETWORKS: usize = 200;

    let count = bytes(data, COUNT).map_or(0, u16::from_le_bytes);
    let mut rest = data.get(RECORDS..).unwrap_or_default();
    for _ in 0..count {
        let size = bytes(rest, RECORD_SIZE).map_or(0, u32::from_le_bytes) as usize;
        let Some((record, next)) = rest.split_at_checked(size) else {
            return;
        };
        let Some(network) = parse_network(record) else {
            return;
        };
        rest = next;
        // The same access point may show up more than once: the strongest signal is kept.
        let known = networks
            .iter()
            .position(|known| known.address == network.address);
        match known {
            Some(index) if networks[index].signal < network.signal => networks[index] = network,
            Some(_) => {}
            None if networks.len() < MAX_NETWORKS => networks.push(network),
            None => {}
        }
    }
}

fn parse_network(record: &[u8]) -> Option<Network> {
    const ADDRESS: usize = 8;
    const CAPABILITIES: usize = 16;
    const HAS_KEY: u16 = 1 << 4;
    const NAME_SIZE: usize = 18;
    const NAME: usize = 19;
    const MAX_NAME: usize = 32;
    const RADIO_CHANNEL: usize = 72;
    const SIGNAL: usize = 78;
    const CONTROL_CHANNEL: usize = 88;
    const ELEMENTS: usize = 116;
    const ELEMENTS_SIZE: usize = 120;

    let name_size = (*record.get(NAME_SIZE)? as usize).min(MAX_NAME);
    let name = record.get(NAME..)?.get(..name_size)?;
    let radio_channel = u16::from_le_bytes(bytes(record, RADIO_CHANNEL)?);
    // 802.11n networks tell the channel separately.
    let channel = match *record.get(CONTROL_CHANNEL)? {
        0 => radio_channel as u8,
        channel => channel,
    };
    let has_key = u16::from_le_bytes(bytes(record, CAPABILITIES)?) & HAS_KEY != 0;
    let start = u16::from_le_bytes(bytes(record, ELEMENTS)?) as usize;
    let size = u32::from_le_bytes(bytes(record, ELEMENTS_SIZE)?) as usize;
    let elements = record.get(start..).unwrap_or_default();
    let elements = elements.get(..size).unwrap_or(elements);
    let (security, rsn) = security(elements, has_key);
    Some(Network {
        name: readable(name),
        address: bytes(record, ADDRESS)?,
        channel,
        radio_channel: narrow_channel(radio_channel, channel),
        signal: i16::from_le_bytes(bytes(record, SIGNAL)?),
        security,
        rsn,
    })
}

/// Channel in the 2.4 GHz band, 20 MHz wide: enough for joining a wider network. Firmwares use
/// one of two formats, and `example` tells which.
fn narrow_channel(example: u16, channel: u8) -> Option<u16> {
    const OLD_BAND: u16 = 0xF000;
    const OLD_BAND_2_4: u16 = 0x2000;
    const OLD_NARROW: u16 = 0x2B00;
    const NEW_BAND_AND_WIDTH: u16 = 0xF000;
    const NEW_NARROW: u16 = 0x1000; // also with 40 MHz
    let format = if example & OLD_BAND == OLD_BAND_2_4 {
        OLD_NARROW
    } else if example & NEW_BAND_AND_WIDTH == NEW_NARROW {
        NEW_NARROW
    } else {
        return None;
    };
    (1..=14)
        .contains(&channel)
        .then_some(format | channel as u16)
}

/// The name can be anything: whatever cannot be shown on the screen is removed.
fn readable(name: &[u8]) -> String {
    if name.iter().all(|&byte| byte == 0) {
        return String::new();
    }
    String::from_utf8_lossy(name)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// `elements` is the list of elements announced by the network. Also returns the RSN
/// element.
fn security(elements: &[u8], has_key: bool) -> (Security, Option<Vec<u8>>) {
    const RSN: u8 = 48;
    const WPA: [u8; 4] = [0x00, 0x50, 0xF2, 1];
    let find = |matches: fn(&&[u8]) -> bool| wpa::elements(elements).find(matches);
    if let Some(rsn) = find(|element| element[0] == RSN) {
        (Security::Rsn, Some(rsn.to_vec()))
    } else if find(|element| element[0] == 221 && element[2..].starts_with(&WPA)).is_some() {
        (Security::Wpa, None)
    } else if has_key {
        (Security::Wep, None)
    } else {
        (Security::Open, None)
    }
}

fn bytes<const N: usize>(data: &[u8], start: usize) -> Option<[u8; N]> {
    data.get(start..)?.first_chunk().copied()
}
