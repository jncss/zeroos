//! Xarxa: demana una adreça IP i respon als pings.
//!
//! No envia ni rep res: qui la fa servir li passa l'hora i les trames Ethernet, i envia les
//! que retorna.

use crate::dhcp::{self, Lease};
use alloc::{collections::VecDeque, vec::Vec};
use core::{fmt, net::Ipv4Addr};

/// Capçalera Ethernet: destí, origen i tipus.
pub const ETHERNET_HEADER: usize = 14;
const EVERYONE: [u8; 6] = [0xFF; 6];
const KIND_IPV4: [u8; 2] = [0x08, 0x00];
const KIND_ARP: [u8; 2] = [0x08, 0x06];

/// Principi dels missatges ARP: adreces Ethernet de 6 bytes i IPv4 de 4.
const ARP_HEADER: [u8; 6] = [0, 1, 0x08, 0x00, 6, 4];
const ARP_REQUEST: [u8; 2] = [0, 1];
const ARP_REPLY: [u8; 2] = [0, 2];

const IPV4_HEADER: usize = 20;
const PROTOCOL_ICMP: u8 = 1;
const PROTOCOL_UDP: u8 = 17;
const UDP_HEADER: usize = 8;
const ICMP_ECHO: [u8; 2] = [8, 0];
const ICMP_ECHO_REPLY: [u8; 2] = [0, 0];

/// Missatges per demanar una adreça abans d'avisar que no n'hi ha cap. Normalment n'hi ha
/// prou amb dos.
const QUIET_ATTEMPTS: u32 = 4;

/// Cosa que ha passat, per mostrar-la.
#[derive(Debug, PartialEq)]
pub enum Notice {
    Address(Lease),
    AddressLost,
    /// Ningú no dona cap adreça. Porta les trames que han arribat.
    NoAddress(u64),
    /// Primer ping des que té l'adreça.
    Ping(Ipv4Addr),
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Notice::Address(lease) => {
                write!(f, "adreca IP {}/{}", lease.address, lease.prefix)?;
                match lease.gateway {
                    Some(gateway) => write!(f, ", router {gateway}"),
                    None => Ok(()),
                }
            }
            Notice::AddressLost => write!(f, "l'adreca IP ha caducat; en demano una altra"),
            Notice::NoAddress(frames) => write!(
                f,
                "ningu no em dona cap adreca IP ({frames} trames rebudes); ho continuo provant"
            ),
            Notice::Ping(source) => write!(f, "primer ping, de {source}"),
        }
    }
}

pub struct Host {
    mac: [u8; 6],
    dhcp: dhcp::Client,
    /// Per on ha arribat l'últim missatge DHCP: el servidor, o el router que hi porta.
    server_mac: [u8; 6],
    received: u64,
    has_warned: bool,
    has_been_pinged: bool,
    outgoing: VecDeque<Vec<u8>>,
    notices: VecDeque<Notice>,
}

impl Host {
    /// `seed` ha de ser un número a l'atzar.
    pub fn new(mac: [u8; 6], seed: u32) -> Self {
        Self {
            mac,
            dhcp: dhcp::Client::new(mac, seed),
            server_mac: EVERYONE,
            received: 0,
            has_warned: false,
            has_been_pinged: false,
            outgoing: VecDeque::new(),
            notices: VecDeque::new(),
        }
    }

    /// Fins quan es pot esperar una trama abans de tornar a cridar `poll`.
    pub fn deadline(&self) -> u64 {
        self.dhcp.deadline()
    }

    /// Fa el que toca a l'hora `now`.
    pub fn poll(&mut self, now: u64) {
        self.update(|host| {
            let Some(message) = host.dhcp.poll(now) else {
                return;
            };
            let datagram = udp(
                (message.source, dhcp::CLIENT_PORT),
                (
                    message.server.unwrap_or(Ipv4Addr::BROADCAST),
                    dhcp::SERVER_PORT,
                ),
                &message.content,
            );
            let destination = match message.server {
                Some(_) => host.server_mac,
                None => EVERYONE,
            };
            host.send(destination, KIND_IPV4, &datagram);
        });
        if self.dhcp.attempts() >= QUIET_ATTEMPTS && !self.has_warned {
            self.has_warned = true;
            self.notices.push_back(Notice::NoAddress(self.received));
        }
    }

    /// Atén una trama. Les que no són vàlides o no interessen es descarten.
    pub fn receive(&mut self, frame: &[u8], now: u64) {
        let Some((header, content)) = frame.split_first_chunk::<ETHERNET_HEADER>() else {
            return;
        };
        let &[d0, d1, d2, d3, d4, d5, s0, s1, s2, s3, s4, s5, k0, k1] = header;
        let destination = [d0, d1, d2, d3, d4, d5];
        let source = [s0, s1, s2, s3, s4, s5];
        self.received += 1;
        let is_own = destination == self.mac;
        if !is_own && destination != EVERYONE {
            return;
        }
        match [k0, k1] {
            KIND_ARP => self.receive_arp(content),
            KIND_IPV4 => self.receive_ipv4(source, is_own, content, now),
            _ => {}
        }
    }

    /// Pròxima trama per enviar.
    pub fn next_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    pub fn next_notice(&mut self) -> Option<Notice> {
        self.notices.pop_front()
    }

    fn address(&self) -> Option<Ipv4Addr> {
        self.dhcp.lease().map(|lease| lease.address)
    }

    /// Fa `action`, i avisa si ha canviat l'adreça.
    fn update(&mut self, action: impl FnOnce(&mut Self)) {
        let before = self.address();
        action(self);
        if self.address() == before {
            return;
        }
        self.has_warned = false;
        self.has_been_pinged = false;
        let Some(lease) = self.dhcp.lease().cloned() else {
            return self.notices.push_back(Notice::AddressLost);
        };
        // Que tothom sàpiga de qui és ara l'adreça.
        self.send_arp(EVERYONE, ARP_REQUEST, [0; 6], lease.address);
        self.notices.push_back(Notice::Address(lease));
    }

    /// Respon a qui pregunta de qui és l'adreça pròpia.
    fn receive_arp(&mut self, message: &[u8]) {
        let Some(&message) = message.first_chunk::<28>() else {
            return;
        };
        let sender_mac: [u8; 6] = core::array::from_fn(|i| message[8 + i]);
        let sender: [u8; 4] = core::array::from_fn(|i| message[14 + i]);
        let target: [u8; 4] = core::array::from_fn(|i| message[24 + i]);
        let is_request = message[..6] == ARP_HEADER && message[6..8] == ARP_REQUEST;
        if is_request && self.address() == Some(target.into()) && is_unicast(sender_mac) {
            self.send_arp(sender_mac, ARP_REPLY, sender_mac, sender.into());
        }
    }

    fn send_arp(
        &mut self,
        destination: [u8; 6],
        kind: [u8; 2],
        target_mac: [u8; 6],
        target: Ipv4Addr,
    ) {
        let own = self.address().unwrap_or(Ipv4Addr::UNSPECIFIED);
        let mut message = Vec::with_capacity(28);
        message.extend(ARP_HEADER);
        message.extend(kind);
        message.extend(self.mac);
        message.extend(own.octets());
        message.extend(target_mac);
        message.extend(target.octets());
        self.send(destination, KIND_ARP, &message);
    }

    fn receive_ipv4(&mut self, source_mac: [u8; 6], is_own: bool, packet: &[u8], now: u64) {
        let Some(packet) = Packet::parse(packet) else {
            return;
        };
        match packet.protocol {
            PROTOCOL_ICMP if is_own && self.address() == Some(packet.destination) => {
                self.receive_ping(source_mac, &packet);
            }
            PROTOCOL_UDP => {
                let ports = (dhcp::SERVER_PORT, dhcp::CLIENT_PORT);
                let Some(content) = packet.udp_content(ports) else {
                    return;
                };
                self.update(|host| {
                    let before = host.dhcp.deadline();
                    host.dhcp.receive(content, now);
                    // Si no ha canviat res, no era una resposta esperada.
                    if host.dhcp.deadline() != before && is_unicast(source_mac) {
                        host.server_mac = source_mac;
                    }
                });
            }
            _ => {}
        }
    }

    /// Retorna un ping a qui l'ha enviat, amb el mateix contingut.
    fn receive_ping(&mut self, source_mac: [u8; 6], packet: &Packet) {
        let source = packet.source;
        let can_reply = is_unicast(source_mac)
            && !source.is_unspecified()
            && !source.is_multicast()
            && !source.is_broadcast();
        let is_ping = packet.content.len() >= 8
            && packet.content[..2] == ICMP_ECHO
            && checksum(&[packet.content]) == 0;
        if !can_reply || !is_ping {
            return;
        }
        let mut reply = packet.content.to_vec();
        reply[..2].copy_from_slice(&ICMP_ECHO_REPLY);
        reply[2..4].fill(0);
        let sum = checksum(&[&reply]);
        reply[2..4].copy_from_slice(&sum.to_be_bytes());
        let reply = ipv4(PROTOCOL_ICMP, packet.destination, source, &reply);
        // Pel mateix camí per on ha vingut.
        self.send(source_mac, KIND_IPV4, &reply);
        if !self.has_been_pinged {
            self.has_been_pinged = true;
            self.notices.push_back(Notice::Ping(source));
        }
    }

    fn send(&mut self, destination: [u8; 6], kind: [u8; 2], content: &[u8]) {
        let frame = ethernet(destination, self.mac, kind, content);
        self.outgoing.push_back(frame);
    }
}

/// Paquet IPv4 sencer.
struct Packet<'a> {
    protocol: u8,
    source: Ipv4Addr,
    destination: Ipv4Addr,
    content: &'a [u8],
}

impl<'a> Packet<'a> {
    /// Retorna `None` si està malmès, o si només és un tros d'un paquet: no s'ajunten.
    fn parse(packet: &'a [u8]) -> Option<Self> {
        const FRAGMENT: u16 = 0x3FFF; // en venen més, o no és el primer
        let header = packet.first_chunk::<IPV4_HEADER>()?;
        let header_size = usize::from(header[0] & 0xF) * 4;
        let size = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let fragment = u16::from_be_bytes([header[6], header[7]]) & FRAGMENT;
        let is_valid = header[0] >> 4 == 4
            && header_size >= IPV4_HEADER
            && fragment == 0
            && checksum(&[packet.get(..header_size)?]) == 0;
        if !is_valid {
            return None;
        }
        Some(Self {
            protocol: header[9],
            source: [header[12], header[13], header[14], header[15]].into(),
            destination: [header[16], header[17], header[18], header[19]].into(),
            // Les trames curtes porten farciment al final.
            content: packet.get(header_size..size)?,
        })
    }

    /// Contingut d'un datagrama UDP, si va d'un port a l'altre i és vàlid.
    fn udp_content(&self, (from, to): (u16, u16)) -> Option<&'a [u8]> {
        let header = self.content.first_chunk::<UDP_HEADER>()?;
        let size = usize::from(u16::from_be_bytes([header[4], header[5]]));
        let datagram = self.content.get(..size)?;
        let has_checksum = header[6..8] != [0, 0];
        let is_valid = header[..2] == from.to_be_bytes()
            && header[2..4] == to.to_be_bytes()
            && (!has_checksum || udp_checksum(self.source, self.destination, datagram) == 0);
        is_valid.then(|| datagram.get(UDP_HEADER..))?
    }
}

/// Munta una trama Ethernet.
pub fn ethernet(destination: [u8; 6], source: [u8; 6], kind: [u8; 2], content: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(ETHERNET_HEADER + content.len());
    frame.extend(destination);
    frame.extend(source);
    frame.extend(kind);
    frame.extend(content);
    frame
}

fn ipv4(protocol: u8, source: Ipv4Addr, destination: Ipv4Addr, content: &[u8]) -> Vec<u8> {
    const VERSION_AND_SIZE: u8 = 0x45;
    const DO_NOT_FRAGMENT: u8 = 0x40;
    const MAX_HOPS: u8 = 64;
    let size = (IPV4_HEADER + content.len()) as u16;
    let mut packet = Vec::with_capacity(size.into());
    packet.extend([VERSION_AND_SIZE, 0]);
    packet.extend(size.to_be_bytes());
    packet.extend([0, 0, DO_NOT_FRAGMENT, 0, MAX_HOPS, protocol, 0, 0]);
    packet.extend(source.octets());
    packet.extend(destination.octets());
    let sum = checksum(&[&packet]);
    packet[10..12].copy_from_slice(&sum.to_be_bytes());
    packet.extend(content);
    packet
}

/// Paquet IPv4 amb un datagrama UDP. Els extrems són l'adreça i el port.
fn udp(source: (Ipv4Addr, u16), destination: (Ipv4Addr, u16), content: &[u8]) -> Vec<u8> {
    let size = (UDP_HEADER + content.len()) as u16;
    let mut datagram = Vec::with_capacity(size.into());
    datagram.extend(source.1.to_be_bytes());
    datagram.extend(destination.1.to_be_bytes());
    datagram.extend(size.to_be_bytes());
    datagram.extend([0; 2]);
    datagram.extend(content);
    // El 0 vol dir que no n'hi ha.
    let sum = match udp_checksum(source.0, destination.0, &datagram) {
        0 => 0xFFFF,
        sum => sum,
    };
    datagram[6..8].copy_from_slice(&sum.to_be_bytes());
    ipv4(PROTOCOL_UDP, source.0, destination.0, &datagram)
}

/// La suma d'UDP també cobreix les adreces.
fn udp_checksum(source: Ipv4Addr, destination: Ipv4Addr, datagram: &[u8]) -> u16 {
    let [a, b] = (datagram.len() as u16).to_be_bytes();
    checksum(&[
        &source.octets(),
        &destination.octets(),
        &[0, PROTOCOL_UDP, a, b],
        datagram,
    ])
}

/// Suma de comprovació d'internet. Sobre dades que ja la porten, dona 0 si són correctes.
/// Tots els trossos menys l'últim han de tenir una mida parella.
fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum: u32 = 0;
    for part in parts {
        for pair in part.chunks(2) {
            let low = pair.get(1).copied().unwrap_or(0);
            sum += u32::from(u16::from_be_bytes([pair[0], low]));
        }
    }
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Si l'adreça és d'un sol aparell, i no d'un grup.
fn is_unicast(mac: [u8; 6]) -> bool {
    mac[0] & 1 == 0
}
