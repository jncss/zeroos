//! Xarxes Wi-Fi trobades: lectura dels avisos que en dona el firmware.
//!
//! El contingut ve de fora, i qualsevol el pot fer malbé a posta: no es dona per bona cap
//! mida.

use crate::wpa;
use alloc::{string::String, vec::Vec};
use core::fmt;

#[derive(Debug, PartialEq)]
pub struct Network {
    /// Buit si la xarxa amaga el nom.
    pub name: String,
    /// Adreça del punt d'accés.
    pub address: [u8; 6],
    pub channel: u8,
    /// Intensitat, en dBm: com més a prop de zero, més forta.
    pub signal: i16,
    pub security: Security,
    /// Element amb els xifratges que accepta, si fa servir WPA2 o WPA3.
    pub rsn: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Security {
    Open,
    Wep,
    Wpa,
    /// WPA2 o WPA3.
    Rsn,
}

impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.pad(match self {
            Security::Open => "oberta",
            Security::Wep => "WEP",
            Security::Wpa => "WPA",
            Security::Rsn => "WPA2/3",
        })
    }
}

/// Avís del firmware.
pub struct Event {
    pub kind: u32,
    pub flags: u16,
    pub status: u32,
    pub reason: u32,
    pub data: Vec<u8>,
}

impl Event {
    /// Interpreta un paquet del canal d'avisos: una capçalera de mida variable, una trama
    /// Ethernet de tipus propi de Broadcom, i l'avís.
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

/// Trama Ethernet d'un paquet d'avisos o de dades, després d'una capçalera de mida
/// variable.
pub fn frame(packet: &[u8]) -> Option<&[u8]> {
    let start = 4 + *packet.get(3)? as usize * 4;
    packet.get(start..)
}

/// Afegeix a `networks` les xarxes d'un avís de resultats.
pub fn add_results(networks: &mut Vec<Network>, data: &[u8]) {
    const COUNT: usize = 10;
    const RECORDS: usize = 12;
    const RECORD_SIZE: usize = 4;
    /// Si n'hi ha més, no cabrien enlloc.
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
        // Un mateix punt d'accés pot sortir més d'un cop: queda el senyal més fort.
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
    // Les xarxes 802.11n en diuen el canal a part.
    let channel = match *record.get(CONTROL_CHANNEL)? {
        0 => *record.get(RADIO_CHANNEL)?,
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
        signal: i16::from_le_bytes(bytes(record, SIGNAL)?),
        security,
        rsn,
    })
}

/// El nom pot ser qualsevol cosa: se'n treu el que no es pot escriure a la pantalla.
fn readable(name: &[u8]) -> String {
    if name.iter().all(|&byte| byte == 0) {
        return String::new();
    }
    String::from_utf8_lossy(name)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// `elements` és la llista d'elements que anuncia la xarxa. Retorna també l'element RSN.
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
