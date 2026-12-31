//! Xarxa: demana una adreça IP, respon als pings i pregunta l'hora.
//!
//! No envia ni rep res: qui la fa servir li passa l'hora i les trames Ethernet, i envia les
//! que retorna.

use crate::{dhcp, ntp};
use alloc::{collections::VecDeque, vec::Vec};
use core::{fmt, mem, net::Ipv4Addr};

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

/// Preguntes per saber si algú ja té l'adreça fixa, abans de fer-la servir (RFC 5227).
const PROBES: u32 = 3;
const PROBE_WAIT_MS: u64 = 1_000;
/// Espera abans de tornar-ho a mirar, si la té algú.
const TAKEN_WAIT_MS: u64 = 60_000;

/// Adreça d'un aparell i de la seva xarxa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub address: Ipv4Addr,
    /// Bits de l'adreça que són de la xarxa.
    pub prefix: u32,
    pub gateway: Option<Ipv4Addr>,
    /// Servidor de noms. Si no n'hi ha, es prova amb el router, que sol fer-ne.
    pub name_server: Option<Ipv4Addr>,
}

impl Config {
    /// A qui s'ha d'enviar un paquet perquè arribi a `destination`.
    fn next_hop(&self, destination: Ipv4Addr) -> Option<Ipv4Addr> {
        let differences = self.address.to_bits() ^ destination.to_bits();
        if differences.leading_zeros() >= self.prefix {
            Some(destination)
        } else {
            self.gateway
        }
    }
}

/// Cosa que ha passat, per mostrar-la.
#[derive(Debug, PartialEq)]
pub enum Notice {
    Address(Config),
    FixedAddress(Config),
    /// L'adreça fixa ja la té l'aparell amb aquesta adreça Ethernet.
    AddressTaken(Ipv4Addr, [u8; 6]),
    AddressLost,
    /// Ningú no dona cap adreça. Porta les trames que han arribat.
    NoAddress(u64),
    /// Primer ping des que té l'adreça.
    Ping(Ipv4Addr),
    /// Primer servidor d'hora trobat.
    TimeServer(Ipv4Addr),
    /// Mil·lisegons des del 1970 fins que s'ha engegat la placa.
    BootTime(u64),
    NoTime(ntp::Failure),
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Notice::Address(config) => write!(f, "adreca IP {config}"),
            Notice::FixedAddress(config) => write!(f, "adreca IP fixa {config}"),
            Notice::AddressTaken(address, [a, b, c, d, e, g]) => write!(
                f,
                "l'adreca {address} ja la te un altre aparell \
                 ({a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}); no la faig servir"
            ),
            Notice::AddressLost => write!(f, "l'adreca IP ha caducat; en demano una altra"),
            Notice::NoAddress(frames) => write!(
                f,
                "ningu no em dona cap adreca IP ({frames} trames rebudes); ho continuo provant"
            ),
            Notice::Ping(source) => write!(f, "primer ping, de {source}"),
            Notice::TimeServer(server) => write!(f, "{} es {server}", ntp::SERVER),
            Notice::BootTime(time) => write!(f, "engegada {time} ms despres del 1970"),
            Notice::NoTime(failure) => {
                write!(f, "no se l'hora: {failure}; ho continuo provant")
            }
        }
    }
}

impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix)?;
        match self.gateway {
            Some(gateway) => write!(f, ", gateway {gateway}"),
            None => Ok(()),
        }
    }
}

/// D'on surt l'adreça.
enum Addressing {
    Automatic(dhcp::Client),
    Fixed {
        config: Config,
        probes: u32,
        next: u64,
        is_ready: bool,
    },
}

/// Aparell de la mateixa xarxa.
struct Neighbor {
    address: Ipv4Addr,
    mac: [u8; 6],
    expires_at: u64,
}

pub struct Host {
    mac: [u8; 6],
    random: fn() -> u64,
    addressing: Addressing,
    neighbors: VecDeque<Neighbor>,
    /// Paquets que esperen saber l'adreça Ethernet d'un aparell. Si no respon, es perden:
    /// qui els envia ja els repeteix.
    waiting: VecDeque<(Ipv4Addr, Vec<u8>)>,
    /// Mentre té una adreça.
    clock: Option<ntp::Client>,
    has_time_server: bool,
    has_time_warning: bool,
    /// Per on ha arribat l'últim missatge DHCP: el servidor, o el router que hi porta.
    server_mac: [u8; 6],
    received: u64,
    has_warned: bool,
    has_been_pinged: bool,
    outgoing: VecDeque<Vec<u8>>,
    notices: VecDeque<Notice>,
}

impl Host {
    /// Sense adreça fixa, la demana al router. `random` ha de donar números a l'atzar.
    pub fn new(mac: [u8; 6], fixed: Option<Config>, random: fn() -> u64) -> Self {
        Self {
            mac,
            random,
            addressing: match fixed {
                Some(config) => Addressing::Fixed {
                    config,
                    probes: 0,
                    next: 0,
                    is_ready: false,
                },
                None => Addressing::Automatic(dhcp::Client::new(mac, random() as u32)),
            },
            neighbors: VecDeque::new(),
            waiting: VecDeque::new(),
            clock: None,
            has_time_server: false,
            has_time_warning: false,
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
        let address = match &self.addressing {
            Addressing::Automatic(client) => client.deadline(),
            Addressing::Fixed { next, .. } => *next,
        };
        let clock = self.clock.as_ref().map(ntp::Client::deadline);
        address.min(clock.unwrap_or(u64::MAX))
    }

    /// Fa el que toca a l'hora `now`.
    pub fn poll(&mut self, now: u64) {
        self.update(|host| match &mut host.addressing {
            Addressing::Automatic(client) => {
                if let Some(message) = client.poll(now) {
                    host.send_dhcp(&message);
                }
            }
            Addressing::Fixed {
                config,
                probes,
                next,
                is_ready,
            } => {
                if now < *next {
                    return;
                }
                if *probes == PROBES {
                    *is_ready = true;
                    *next = u64::MAX;
                    return;
                }
                *probes += 1;
                *next = now + PROBE_WAIT_MS;
                let address = config.address;
                host.send_arp(EVERYONE, ARP_REQUEST, [0; 6], address);
            }
        });
        if let Addressing::Automatic(client) = &self.addressing
            && client.attempts() >= QUIET_ATTEMPTS
            && !self.has_warned
        {
            self.has_warned = true;
            self.notices.push_back(Notice::NoAddress(self.received));
        }
        match self.clock.as_mut().and_then(|clock| clock.poll(now)) {
            Some(Ok(request)) => self.send_request(&request, now),
            Some(Err(failure)) => self.receive_time(ntp::Outcome::Failed(failure)),
            None => {}
        }
    }

    fn receive_time(&mut self, outcome: ntp::Outcome) {
        match outcome {
            ntp::Outcome::Server(server) if !self.has_time_server => {
                self.has_time_server = true;
                self.notices.push_back(Notice::TimeServer(server));
            }
            ntp::Outcome::Server(_) => {}
            ntp::Outcome::BootTime(time) => {
                self.has_time_warning = false;
                self.notices.push_back(Notice::BootTime(time));
            }
            ntp::Outcome::Failed(failure) if !self.has_time_warning => {
                self.has_time_warning = true;
                self.notices.push_back(Notice::NoTime(failure));
            }
            ntp::Outcome::Failed(_) => {}
        }
    }

    fn send_request(&mut self, request: &ntp::Request, now: u64) {
        let Some(config) = self.config() else {
            return;
        };
        let packet = udp(
            (config.address, request.source_port),
            request.destination,
            &request.content,
        );
        self.route(config, request.destination.0, packet, now);
    }

    /// Envia un paquet cap a `destination`, directament o a través del router.
    fn route(&mut self, config: Config, destination: Ipv4Addr, packet: Vec<u8>, now: u64) {
        const MAX_WAITING: usize = 4;
        let Some(hop) = config.next_hop(destination) else {
            return;
        };
        let known = self
            .neighbors
            .iter()
            .find(|neighbor| neighbor.address == hop && now < neighbor.expires_at);
        if let Some(neighbor) = known {
            return self.send(neighbor.mac, KIND_IPV4, &packet);
        }
        if self.waiting.len() == MAX_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back((hop, packet));
        self.send_arp(EVERYONE, ARP_REQUEST, [0; 6], hop);
    }

    /// Apunta l'adreça Ethernet d'un aparell, i li envia els paquets que l'esperaven.
    fn learn(&mut self, address: Ipv4Addr, mac: [u8; 6], now: u64) {
        const MAX_NEIGHBORS: usize = 16;
        const VALID_MS: u64 = 60_000;
        if !is_host(address) || !is_unicast(mac) {
            return;
        }
        self.neighbors
            .retain(|neighbor| neighbor.address != address);
        if self.neighbors.len() == MAX_NEIGHBORS {
            self.neighbors.pop_front();
        }
        self.neighbors.push_back(Neighbor {
            address,
            mac,
            expires_at: now + VALID_MS,
        });
        for (hop, packet) in mem::take(&mut self.waiting) {
            if hop == address {
                self.send(mac, KIND_IPV4, &packet);
            } else {
                self.waiting.push_back((hop, packet));
            }
        }
    }

    fn send_dhcp(&mut self, message: &dhcp::Message) {
        let datagram = udp(
            (message.source, dhcp::CLIENT_PORT),
            (
                message.server.unwrap_or(Ipv4Addr::BROADCAST),
                dhcp::SERVER_PORT,
            ),
            &message.content,
        );
        let destination = match message.server {
            Some(_) => self.server_mac,
            None => EVERYONE,
        };
        self.send(destination, KIND_IPV4, &datagram);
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
            KIND_ARP => self.receive_arp(content, now),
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
        self.config().map(|config| config.address)
    }

    /// Adreça que es fa servir ara.
    fn config(&self) -> Option<Config> {
        match &self.addressing {
            Addressing::Automatic(client) => client.lease().map(|lease| lease.config),
            Addressing::Fixed {
                config, is_ready, ..
            } => is_ready.then_some(*config),
        }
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
        self.neighbors.clear();
        self.waiting.clear();
        self.clock = None;
        let Some(config) = self.config() else {
            return self.notices.push_back(Notice::AddressLost);
        };
        // Que tothom sàpiga de qui és ara l'adreça.
        self.send_arp(EVERYONE, ARP_REQUEST, [0; 6], config.address);
        self.notices.push_back(match self.addressing {
            Addressing::Automatic(_) => Notice::Address(config),
            Addressing::Fixed { .. } => Notice::FixedAddress(config),
        });
        match config.name_server.or(config.gateway) {
            Some(server) => self.clock = Some(ntp::Client::new(server, self.random)),
            None => self.receive_time(ntp::Outcome::Failed(ntp::Failure::NoNameServer)),
        }
    }

    /// Respon a qui pregunta de qui és l'adreça pròpia, i mira si l'adreça fixa ja la té algú.
    fn receive_arp(&mut self, message: &[u8], now: u64) {
        let Some(&message) = message.first_chunk::<28>() else {
            return;
        };
        let sender_mac: [u8; 6] = core::array::from_fn(|i| message[8 + i]);
        let sender: [u8; 4] = core::array::from_fn(|i| message[14 + i]);
        let target: [u8; 4] = core::array::from_fn(|i| message[24 + i]);
        if message[..6] != ARP_HEADER {
            return;
        }
        if let Addressing::Fixed {
            config,
            probes: probes @ 1..,
            next,
            is_ready: false,
        } = &mut self.addressing
            && config.address == Ipv4Addr::from(sender)
            && sender_mac != self.mac
        {
            (*probes, *next) = (0, now + TAKEN_WAIT_MS);
            if !self.has_warned {
                self.has_warned = true;
                self.notices
                    .push_back(Notice::AddressTaken(config.address, sender_mac));
            }
        }
        let is_request = message[6..8] == ARP_REQUEST;
        if is_request && self.address() == Some(target.into()) && is_unicast(sender_mac) {
            self.send_arp(sender_mac, ARP_REPLY, sender_mac, sender.into());
        }
        if self.address() == Some(target.into()) && sender_mac != self.mac {
            self.learn(sender.into(), sender_mac, now);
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
                let Some((from, to, content)) = packet.datagram() else {
                    return;
                };
                if (from, to) != (dhcp::SERVER_PORT, dhcp::CLIENT_PORT) {
                    if is_own && self.address() == Some(packet.destination) {
                        let reply = ntp::Reply {
                            source: (packet.source, from),
                            destination_port: to,
                            content,
                        };
                        self.receive_reply(&reply, now);
                    }
                    return;
                }
                self.update(|host| {
                    let Addressing::Automatic(client) = &mut host.addressing else {
                        return;
                    };
                    let before = client.deadline();
                    client.receive(content, now);
                    // Si no ha canviat res, no era una resposta esperada.
                    if client.deadline() != before && is_unicast(source_mac) {
                        host.server_mac = source_mac;
                    }
                });
            }
            _ => {}
        }
    }

    fn receive_reply(&mut self, reply: &ntp::Reply, now: u64) {
        let clock = self.clock.as_mut();
        if let Some(outcome) = clock.and_then(|clock| clock.receive(reply, now)) {
            self.receive_time(outcome);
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

    /// Ports d'origen i de destí i contingut d'un datagrama UDP, si és vàlid.
    fn datagram(&self) -> Option<(u16, u16, &'a [u8])> {
        let header = self.content.first_chunk::<UDP_HEADER>()?;
        let size = usize::from(u16::from_be_bytes([header[4], header[5]]));
        let datagram = self.content.get(..size)?;
        let has_checksum = header[6..8] != [0, 0];
        if has_checksum && udp_checksum(self.source, self.destination, datagram) != 0 {
            return None;
        }
        let from = u16::from_be_bytes([header[0], header[1]]);
        let to = u16::from_be_bytes([header[2], header[3]]);
        Some((from, to, datagram.get(UDP_HEADER..)?))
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

/// Port d'origen per a una pregunta, a partir d'un número a l'atzar.
pub fn random_port(number: u64) -> u16 {
    const FIRST: u16 = 0xC000; // d'aquí en amunt són lliures
    FIRST | number as u16
}

/// Si pot ser l'adreça d'un aparell de la xarxa.
pub fn is_host(address: Ipv4Addr) -> bool {
    !address.is_unspecified()
        && !address.is_loopback()
        && !address.is_multicast()
        && !address.is_broadcast()
}

/// Si l'adreça és d'un sol aparell, i no d'un grup.
fn is_unicast(mac: [u8; 6]) -> bool {
    mac[0] & 1 == 0
}
