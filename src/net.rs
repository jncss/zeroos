//! Network: gets an IP address, answers pings and whoever looks for the name of the board, asks
//! for the time, looks up names, sends pings, looks for other devices, and opens and accepts TCP
//! connections.
//!
//! It does not send or receive anything: the caller provides the time and the Ethernet
//! frames, and sends the ones it returns.

use crate::{
    dhcp,
    dns::{self, Answer, Lookup, Question},
    mdns, ntp,
    probe::{Device, Echo, Pings, Sweep},
    services::Browser,
    tcp,
};
use alloc::{collections::VecDeque, string::String, vec::Vec};
use core::{fmt, mem, net::Ipv4Addr};

/// Ethernet header: destination, source and type.
pub const ETHERNET_HEADER: usize = 14;
const EVERYONE: [u8; 6] = [0xFF; 6];
/// Nobody has to listen to it: what wakes a computer up is the content.
const WAKE_PORT: u16 = 9;
const KIND_IPV4: [u8; 2] = [0x08, 0x00];
const KIND_ARP: [u8; 2] = [0x08, 0x06];

/// Start of ARP messages: 6-byte Ethernet addresses and 4-byte IPv4 ones.
const ARP_HEADER: [u8; 6] = [0, 1, 0x08, 0x00, 6, 4];
const ARP_REQUEST: [u8; 2] = [0, 1];
const ARP_REPLY: [u8; 2] = [0, 2];

const IPV4_HEADER: usize = 20;
const PROTOCOL_ICMP: u8 = 1;
const PROTOCOL_TCP: u8 = 6;
const PROTOCOL_UDP: u8 = 17;
const UDP_HEADER: usize = 8;
const ICMP_ECHO: [u8; 2] = [8, 0];
const ICMP_ECHO_REPLY: [u8; 2] = [0, 0];
/// Routers that a packet can go through. The messages about names must have this one.
const MAX_HOPS: u8 = 255;

/// How long the Ethernet address of a device is used without asking again.
pub const NEIGHBOR_MS: u64 = 60_000;

/// Messages asking for an address before warning that there is none. Normally two are
/// enough.
const QUIET_ATTEMPTS: u32 = 4;

/// Probes to find out whether somebody already has the fixed address, before using it
/// (RFC 5227).
const PROBES: u32 = 3;
const PROBE_WAIT_MS: u64 = 1_000;
/// Wait before checking again, if somebody has it.
const TAKEN_WAIT_MS: u64 = 60_000;

/// Address of a device and of its network.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub address: Ipv4Addr,
    /// Bits of the address that belong to the network.
    pub prefix: u32,
    pub gateway: Option<Ipv4Addr>,
    /// Name server. If there is none, the gateway is tried, since it is usually one.
    pub name_server: Option<Ipv4Addr>,
}

impl Config {
    /// Whether it is an address of the same network.
    pub fn is_near(&self, address: Ipv4Addr) -> bool {
        let differences = self.address.to_bits() ^ address.to_bits();
        differences.leading_zeros() >= self.prefix
    }

    /// Who a packet must be sent to so that it reaches `destination`.
    fn next_hop(&self, destination: Ipv4Addr) -> Option<Ipv4Addr> {
        if self.is_near(destination) {
            Some(destination)
        } else {
            self.gateway
        }
    }
}

/// UDP datagram to send.
pub struct Request {
    pub source_port: u16,
    pub destination: (Ipv4Addr, u16),
    pub content: Vec<u8>,
}

/// UDP datagram received.
pub struct Reply<'a> {
    pub source: (Ipv4Addr, u16),
    pub destination_port: u16,
    pub content: &'a [u8],
}

/// Name that a program, or whoever manages the board, is looking up.
struct Search {
    id: u64,
    lookup: Lookup,
    result: Option<Result<Answer, dns::Error>>,
}

/// Why something cannot even be tried.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// There is no address yet, or no way to get there.
    Unreachable,
    TooMany,
}

/// Something that has happened, to be shown.
#[derive(Debug, PartialEq)]
pub enum Notice {
    Address(Config),
    FixedAddress(Config),
    Name(mdns::Event),
    /// The same, for a name that a program has asked for.
    OtherName(mdns::Event),
    /// The device with this Ethernet address already has the fixed address.
    AddressTaken(Ipv4Addr, [u8; 6]),
    AddressLost,
    /// Nobody gives an address. Holds the number of frames received.
    NoAddress(u64),
    /// First time server found.
    TimeServer(String, Ipv4Addr),
    /// Milliseconds from 1970 until the board was started.
    BootTime(u64),
    NoTime(ntp::Failure),
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Notice::Address(config) => write!(f, "IP address {config}"),
            Notice::FixedAddress(config) => write!(f, "fixed IP address {config}"),
            Notice::AddressTaken(address, [a, b, c, d, e, g]) => write!(
                f,
                "another device already has the address {address} \
                 ({a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}); not using it"
            ),
            Notice::Name(mdns::Event::Named(name)) => write!(f, "name {name}"),
            Notice::Name(mdns::Event::Taken(name, address, next)) => write!(
                f,
                "another device already has the name {name} ({address}); trying {next}"
            ),
            Notice::OtherName(mdns::Event::Named(name)) => {
                write!(f, "name {name}, for a program")
            }
            Notice::OtherName(mdns::Event::Taken(name, address, _)) => write!(
                f,
                "another device already has the name {name} ({address}), which a program wants; \
                 still trying"
            ),
            Notice::AddressLost => write!(f, "the IP address has expired; asking for another one"),
            Notice::NoAddress(frames) => write!(
                f,
                "nobody gives me an IP address ({frames} frames received); still trying"
            ),
            Notice::TimeServer(name, server) => write!(f, "{name} is {server}"),
            Notice::BootTime(time) => write!(f, "started {time} ms after 1970"),
            Notice::NoTime(failure) => {
                write!(f, "the time is unknown: {failure}; still trying")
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

/// Where the address comes from.
enum Addressing {
    Automatic(dhcp::Client),
    Fixed {
        config: Config,
        probes: u32,
        next: u64,
        is_ready: bool,
    },
}

/// Device on the same network.
pub struct Neighbor {
    pub address: Ipv4Addr,
    pub mac: [u8; 6],
    /// `NEIGHBOR_MS` after the last time it was heard.
    pub expires_at: u64,
}

/// Another name for the board, while a program wants it.
struct OtherName {
    id: u64,
    /// Without `mdns::DOMAIN`.
    name: String,
    /// While it has an address.
    responder: Option<mdns::Responder>,
}

pub struct Host {
    mac: [u8; 6],
    random: fn() -> u64,
    /// Name for the board, without `mdns::DOMAIN`.
    name: String,
    /// Name or address of the time server.
    time_server: String,
    addressing: Addressing,
    neighbors: VecDeque<Neighbor>,
    /// Packets waiting for the Ethernet address of a device. If it does not answer, they
    /// are lost: whoever sends them already repeats them.
    waiting: VecDeque<(Ipv4Addr, Vec<u8>)>,
    /// While it has an address.
    clock: Option<ntp::Client>,
    responder: Option<mdns::Responder>,
    other_names: Vec<OtherName>,
    has_time_server: bool,
    has_time_warning: bool,
    searches: Vec<Search>,
    pings: Pings,
    /// The last search for the devices of the network.
    sweep: Option<Sweep>,
    /// The same, for what they offer.
    browser: Option<Browser>,
    connections: tcp::Connections,
    /// Where the last DHCP message came from: the server, or the router leading to it.
    server_mac: [u8; 6],
    received: u64,
    has_warned: bool,
    outgoing: VecDeque<Vec<u8>>,
    notices: VecDeque<Notice>,
}

impl Host {
    /// `name` is the one for the board, for which `mdns::is_name` must be true. Without a fixed
    /// address, it asks the router for one. `time_server` can be a name or an address. `random` must give random numbers.
    pub fn new(
        mac: [u8; 6],
        name: String,
        fixed: Option<Config>,
        time_server: String,
        random: fn() -> u64,
    ) -> Self {
        Self {
            mac,
            random,
            time_server,
            addressing: match fixed {
                Some(config) => Addressing::Fixed {
                    config,
                    probes: 0,
                    next: 0,
                    is_ready: false,
                },
                None => {
                    Addressing::Automatic(dhcp::Client::new(mac, name.clone(), random() as u32))
                }
            },
            name,
            neighbors: VecDeque::new(),
            waiting: VecDeque::new(),
            clock: None,
            responder: None,
            other_names: Vec::new(),
            has_time_server: false,
            has_time_warning: false,
            searches: Vec::new(),
            pings: Pings::new(),
            sweep: None,
            browser: None,
            connections: tcp::Connections::new(random),
            server_mac: EVERYONE,
            received: 0,
            has_warned: false,
            outgoing: VecDeque::new(),
            notices: VecDeque::new(),
        }
    }

    /// Until when a frame can be waited for before calling `poll` again.
    pub fn deadline(&self) -> u64 {
        let address = match &self.addressing {
            Addressing::Automatic(client) => client.deadline(),
            Addressing::Fixed { next, .. } => *next,
        };
        let clock = self.clock.as_ref().map(ntp::Client::deadline);
        let names = self.responders().map(mdns::Responder::deadline).min();
        address
            .min(clock.unwrap_or(u64::MAX))
            .min(names.unwrap_or(u64::MAX))
            .min(self.connections.deadline())
            .min(self.search_deadline())
            .min(self.sweep.as_ref().map_or(u64::MAX, Sweep::deadline))
            .min(self.browser.as_ref().map_or(u64::MAX, Browser::deadline))
    }

    fn responders(&self) -> impl Iterator<Item = &mdns::Responder> {
        let others = self.other_names.iter();
        let others = others.filter_map(|other| other.responder.as_ref());
        self.responder.iter().chain(others)
    }

    fn responders_mut(&mut self) -> impl Iterator<Item = &mut mdns::Responder> {
        let others = self.other_names.iter_mut();
        let others = others.filter_map(|other| other.responder.as_mut());
        self.responder.iter_mut().chain(others)
    }

    /// Answers to another name too, for which `mdns::is_name` must be true, until `remove_name` is
    /// called, even if the address changes. It will be called `id`: it must not be in use.
    pub fn add_name(&mut self, id: u64, name: String) {
        // That of the board is already answered.
        if name.eq_ignore_ascii_case(&self.name) {
            return;
        }
        let address = self.address();
        self.other_names.push(OtherName {
            id,
            responder: address.map(|address| mdns::Responder::new(name.clone(), address, false)),
            name,
        });
    }

    pub fn remove_name(&mut self, id: u64) {
        let mut names = self.other_names.iter();
        let Some(index) = names.position(|other| other.id == id) else {
            return;
        };
        let other = self.other_names.remove(index);
        if let Some(message) = other.responder.and_then(|responder| responder.farewell()) {
            // It is for everybody: the time is only for those whose Ethernet address has to be known.
            self.send_request(&message, 0);
        }
    }

    fn search_deadline(&self) -> u64 {
        let pending = self.searches.iter();
        let pending = pending.filter(|search| search.result.is_none());
        let deadlines = pending.map(|search| search.lookup.deadline());
        deadlines.min().unwrap_or(u64::MAX)
    }

    /// TCP connection of a program. Returns `None` if it has been lost with the address.
    pub fn owned(&mut self, id: u64) -> Option<&mut tcp::Connection> {
        self.connections.owned(id)
    }

    /// All the TCP connections, from the oldest one.
    pub fn connections(&self) -> impl Iterator<Item = tcp::Info> {
        self.connections.list()
    }

    /// Accepts TCP connections to a port, which must be free, until `unlisten` is called, even
    /// if the address changes. The listener will be called `id`: it must not be in use.
    pub fn listen(&mut self, id: u64, port: u16) {
        self.connections.listen(id, port);
    }

    pub fn unlisten(&mut self, id: u64) {
        self.connections.unlisten(id);
    }

    /// Takes a connection opened to the port of a listener, which will be called `id`: it must
    /// not be in use. Returns `false` if there is none.
    pub fn take(&mut self, listener: u64, id: u64) -> bool {
        self.connections.take(listener, id)
    }

    /// Whether `take` would find something.
    pub fn has_pending(&self, listener: u64) -> bool {
        self.connections.has_pending(listener)
    }

    /// Opens a TCP connection, which will be called `id`: it must not be in use. It can also be to a
    /// port of the board itself.
    pub fn open(&mut self, id: u64, remote: (Ipv4Addr, u16)) -> Result<(), Refusal> {
        let config = self.config().ok_or(Refusal::Unreachable)?;
        let (mut address, port) = remote;
        if address.is_loopback() {
            address = config.address;
        }
        if !is_host(address) || config.next_hop(address).is_none() {
            return Err(Refusal::Unreachable);
        }
        let is_opening = self.connections.open(id, (address, port));
        is_opening.then_some(()).ok_or(Refusal::TooMany)
    }

    /// Ends a connection of a program, once everything has been sent.
    pub fn release(&mut self, id: u64) {
        self.connections.release(id);
    }

    /// Starts looking up a name. The search will be called `id`: it must not be in use.
    pub fn ask(&mut self, id: u64, question: Question) -> Result<(), Refusal> {
        self.config().ok_or(Refusal::Unreachable)?;
        self.searches.push(Search {
            id,
            lookup: Lookup::ask(question, (self.random)()),
            result: None,
        });
        Ok(())
    }

    /// Whether a search is over. If it is, it is forgotten. It is an error if it has been
    /// lost with the address.
    pub fn answer(&mut self, id: u64) -> Option<Result<Answer, dns::Error>> {
        let mut searches = self.searches.iter();
        let Some(index) = searches.position(|search| search.id == id) else {
            return Some(Err(dns::Error::Silent));
        };
        self.searches[index].result.as_ref()?;
        self.searches.swap_remove(index).result
    }

    /// Who names are asked to.
    pub fn name_server(&self) -> Option<Ipv4Addr> {
        let config = self.config()?;
        config.name_server.or(config.gateway)
    }

    /// Sends a ping, which will be called `id`: it must not be in use. It is there until `end_ping`
    /// is called. `hops` is how many routers it can reach.
    pub fn ping(
        &mut self,
        id: u64,
        mut destination: Ipv4Addr,
        hops: u8,
        size: usize,
    ) -> Result<(), Refusal> {
        let config = self.config().ok_or(Refusal::Unreachable)?;
        if destination.is_loopback() {
            destination = config.address;
        }
        if !is_host(destination) || config.next_hop(destination).is_none() {
            return Err(Refusal::Unreachable);
        }
        let number = (self.random)() as u32;
        let is_added = self.pings.add(id, destination, hops, size, number);
        is_added.then_some(()).ok_or(Refusal::TooMany)
    }

    /// What has come back from a ping, if something has.
    pub fn echo(&self, id: u64) -> Option<Echo> {
        self.pings.echo(id)
    }

    pub fn end_ping(&mut self, id: u64) {
        self.pings.remove(id);
    }

    /// Asks a computer that is off to turn itself on: its network card waits for this while it sleeps.
    pub fn wake(&mut self, mac: [u8; 6]) -> Result<(), Refusal> {
        let config = self.config().ok_or(Refusal::Unreachable)?;
        let content = [&EVERYONE[..], &mac.repeat(16)].concat();
        let [source, destination] =
            [config.address, Ipv4Addr::BROADCAST].map(|end| (end, WAKE_PORT));
        // It does not have an address now, and so it goes to everyone.
        self.send(EVERYONE, KIND_IPV4, &udp(source, destination, &content));
        Ok(())
    }

    /// Whether the time that the next frame takes to arrive is being measured.
    pub fn is_measuring(&self, now: u64) -> bool {
        self.pings.is_measuring(now)
    }

    /// Starts looking for the devices of the network, unless it is already doing it.
    pub fn start_sweep(&mut self, now: u64) -> Result<(), Refusal> {
        let config = self.config().ok_or(Refusal::Unreachable)?;
        if !self.sweep.as_ref().is_some_and(Sweep::is_running) {
            let own = Device {
                address: config.address,
                mac: self.mac,
            };
            self.sweep = Some(Sweep::new(own, config.prefix, now));
        }
        Ok(())
    }

    pub fn sweep(&self) -> Option<&Sweep> {
        self.sweep.as_ref()
    }

    /// Starts looking for what the devices of the network offer, unless it is already doing it.
    pub fn start_browsing(&mut self, now: u64) -> Result<(), Refusal> {
        self.config().ok_or(Refusal::Unreachable)?;
        if !self.browser.as_ref().is_some_and(Browser::is_running) {
            self.browser = Some(Browser::new(now));
        }
        Ok(())
    }

    pub fn browser(&self) -> Option<&Browser> {
        self.browser.as_ref()
    }

    /// The devices whose Ethernet address is known, from the one heard the longest ago.
    pub fn neighbors(&self) -> impl Iterator<Item = &Neighbor> {
        self.neighbors.iter()
    }

    /// Does what is due at time `now`.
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
        let requests = self.responders_mut().filter_map(|name| name.poll(now));
        for request in requests.collect::<Vec<_>>() {
            self.send_request(&request, now);
        }
        self.take_name_events();
        let mut requests = Vec::new();
        for search in &mut self.searches {
            if search.result.is_none() {
                match search.lookup.poll(now) {
                    Some(Ok(request)) => requests.push(request),
                    Some(Err(error)) => search.result = Some(Err(error)),
                    None => {}
                }
            }
        }
        for request in &requests {
            self.send_request(request, now);
        }
        while let Some((destination, hops, message)) = self.pings.poll(now) {
            self.send_ping(destination, hops, message, now);
        }
        while let Some(address) = self.sweep.as_mut().and_then(|sweep| sweep.poll(now)) {
            self.send_arp(EVERYONE, ARP_REQUEST, [0; 6], address);
        }
        let browser = self.browser.as_mut();
        for request in browser.map_or(Vec::new(), |browser| browser.poll(now)) {
            self.send_request(&request, now);
        }
        while let Some((destination, segment)) = self.connections.poll(now) {
            self.send_segment(destination, segment, now);
        }
    }

    fn take_name_events(&mut self) {
        let event = self
            .responder
            .as_mut()
            .and_then(mdns::Responder::take_event);
        self.notices.extend(event.map(Notice::Name));
        let others = self.other_names.iter_mut();
        let events = others.filter_map(|other| other.responder.as_mut()?.take_event());
        self.notices.extend(events.map(Notice::OtherName));
    }

    fn send_ping(&mut self, destination: Ipv4Addr, hops: u8, mut message: Vec<u8>, now: u64) {
        let Some(config) = self.config() else {
            return;
        };
        if destination == config.address {
            // It does not have to go out.
            message[..2].copy_from_slice(&ICMP_ECHO_REPLY);
            return self.pings.receive(destination, hops, &message, now);
        }
        let sum = checksum(&[&message]);
        message[2..4].copy_from_slice(&sum.to_be_bytes());
        let packet = ipv4_within(hops, PROTOCOL_ICMP, config.address, destination, &message);
        self.route(config, destination, packet, now);
    }

    fn send_segment(&mut self, destination: Ipv4Addr, mut segment: Vec<u8>, now: u64) {
        let Some(config) = self.config() else {
            return;
        };
        if destination == config.address {
            // The other end is here too: nothing has to go out. What is answered is the end of a
            // connection that does not exist, which has no answer.
            if let Some(answer) = self.connections.receive(destination, &segment, now) {
                self.send_segment(destination, answer, now);
            }
            return;
        }
        let sum = transport_checksum(PROTOCOL_TCP, config.address, destination, &segment);
        segment[tcp::CHECKSUM].copy_from_slice(&sum.to_be_bytes());
        let packet = ipv4(PROTOCOL_TCP, config.address, destination, &segment);
        self.route(config, destination, packet, now);
    }

    fn receive_time(&mut self, outcome: ntp::Outcome) {
        match outcome {
            ntp::Outcome::Server(name, server) if !self.has_time_server => {
                self.has_time_server = true;
                self.notices.push_back(Notice::TimeServer(name, server));
            }
            ntp::Outcome::Server(..) => {}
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

    fn send_request(&mut self, request: &Request, now: u64) {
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

    /// Sends a packet towards `destination`, directly or through the gateway.
    fn route(&mut self, config: Config, destination: Ipv4Addr, packet: Vec<u8>, now: u64) {
        const MAX_WAITING: usize = 8;
        if destination.is_multicast() {
            return self.send(group_mac(destination), KIND_IPV4, &packet);
        }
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

    /// Whether something has been sent to a device of the network, or is waiting for it.
    fn needs(&self, address: Ipv4Addr) -> bool {
        self.waiting.iter().any(|&(hop, _)| hop == address)
            || self.neighbors.iter().any(|known| known.address == address)
    }

    /// Records the Ethernet address of a device, and sends it the packets waiting for it.
    fn learn(&mut self, address: Ipv4Addr, mac: [u8; 6], now: u64) {
        const MAX_NEIGHBORS: usize = 16;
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
            expires_at: now + NEIGHBOR_MS,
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

    /// Handles a frame. Invalid or irrelevant ones are discarded.
    pub fn receive(&mut self, frame: &[u8], now: u64) {
        let Some((header, content)) = frame.split_first_chunk::<ETHERNET_HEADER>() else {
            return;
        };
        let &[d0, d1, d2, d3, d4, d5, s0, s1, s2, s3, s4, s5, k0, k1] = header;
        let destination = [d0, d1, d2, d3, d4, d5];
        let source = [s0, s1, s2, s3, s4, s5];
        self.received += 1;
        let is_own = destination == self.mac;
        if !is_own && destination != EVERYONE && destination != group_mac(mdns::GROUP) {
            return;
        }
        match [k0, k1] {
            KIND_ARP => self.receive_arp(content, now),
            KIND_IPV4 => self.receive_ipv4(source, is_own, content, now),
            _ => {}
        }
    }

    /// Next frame to send.
    pub fn next_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    pub fn next_notice(&mut self) -> Option<Notice> {
        self.notices.pop_front()
    }

    /// Own address, if there is one yet.
    pub fn address(&self) -> Option<Ipv4Addr> {
        self.config().map(|config| config.address)
    }

    /// Name by which the board can be reached, once it is known that nobody else has it.
    pub fn name(&self) -> Option<String> {
        self.responder.as_ref()?.name()
    }

    /// Whether a name is that of the board itself.
    pub fn is_own_name(&self, name: &str) -> bool {
        let is_same = |own: String| own.eq_ignore_ascii_case(name);
        name.eq_ignore_ascii_case("localhost")
            || self.responders().filter_map(|own| own.name()).any(is_same)
    }

    /// The address in use, with those of the network.
    pub fn config(&self) -> Option<Config> {
        match &self.addressing {
            Addressing::Automatic(client) => client.lease().map(|lease| lease.config),
            Addressing::Fixed {
                config, is_ready, ..
            } => is_ready.then_some(*config),
        }
    }

    /// Runs `action`, and gives notice if the address has changed.
    fn update(&mut self, action: impl FnOnce(&mut Self)) {
        let before = self.address();
        action(self);
        if self.address() == before {
            return;
        }
        self.has_warned = false;
        self.neighbors.clear();
        self.waiting.clear();
        self.clock = None;
        self.responder = None;
        for other in &mut self.other_names {
            other.responder = None;
        }
        self.searches.clear();
        self.pings.clear();
        self.sweep = None;
        self.browser = None;
        self.connections.clear();
        let Some(config) = self.config() else {
            return self.notices.push_back(Notice::AddressLost);
        };
        // Let everyone know who has the address now.
        self.send_arp(EVERYONE, ARP_REQUEST, [0; 6], config.address);
        self.notices.push_back(match self.addressing {
            Addressing::Automatic(_) => Notice::Address(config),
            Addressing::Fixed { .. } => Notice::FixedAddress(config),
        });
        let name_server = self.name_server();
        self.clock = Some(ntp::Client::new(
            self.time_server.clone(),
            name_server,
            self.random,
        ));
        let new = |name: &String, can_change| {
            Some(mdns::Responder::new(
                name.clone(),
                config.address,
                can_change,
            ))
        };
        self.responder = new(&self.name, true);
        for other in &mut self.other_names {
            other.responder = new(&other.name, false);
        }
    }

    /// Answers whoever asks who has our address, and checks whether somebody already has
    /// the fixed address.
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
        let is_request = message[6..8] == ARP_REQUEST;
        // Somebody who is also finding out whether the address is free, such as another board that
        // has started at the same time. Only one of the two goes on.
        let is_probe = is_request && sender == [0; 4] && sender_mac < self.mac;
        let claimed = Ipv4Addr::from(if is_probe { target } else { sender });
        if let Addressing::Fixed {
            config,
            probes: probes @ 1..,
            next,
            is_ready: false,
        } = &mut self.addressing
            && config.address == claimed
            && sender_mac != self.mac
        {
            (*probes, *next) = (0, now + TAKEN_WAIT_MS);
            if !self.has_warned {
                self.has_warned = true;
                self.notices
                    .push_back(Notice::AddressTaken(config.address, sender_mac));
            }
        }
        if is_request && self.address() == Some(target.into()) && is_unicast(sender_mac) {
            self.send_arp(sender_mac, ARP_REPLY, sender_mac, sender.into());
        }
        if self.address() == Some(target.into()) && sender_mac != self.mac {
            let (address, mac) = (Ipv4Addr::from(sender), sender_mac);
            let sweep = self.sweep.as_mut().filter(|_| is_unicast(mac));
            let is_found = sweep.is_some_and(|sweep| sweep.add(Device { address, mac }));
            // A whole network would take the place of those that are in use.
            if !is_found || is_request || self.needs(address) {
                self.learn(address, mac, now);
            }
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
                if packet.content.starts_with(&ICMP_ECHO) {
                    self.receive_ping(source_mac, &packet);
                } else if checksum(&[packet.content]) == 0 {
                    let Packet { source, hops, .. } = packet;
                    self.pings.receive(source, hops, packet.content, now);
                }
            }
            PROTOCOL_TCP if is_own && self.address() == Some(packet.destination) => {
                let (source, segment) = (packet.source, packet.content);
                let sum = transport_checksum(PROTOCOL_TCP, source, packet.destination, segment);
                if sum != 0 || !is_host(source) || source == packet.destination {
                    return;
                }
                if let Some(answer) = self.connections.receive(source, segment, now) {
                    self.send_segment(source, answer, now);
                }
            }
            PROTOCOL_UDP => {
                let Some((from, to, content)) = packet.datagram() else {
                    return;
                };
                if to == mdns::PORT {
                    let message = Reply {
                        source: (packet.source, from),
                        destination_port: to,
                        content,
                    };
                    self.receive_name(packet.destination, &message, now);
                    return;
                }
                if (from, to) != (dhcp::SERVER_PORT, dhcp::CLIENT_PORT) {
                    if is_own && self.address() == Some(packet.destination) {
                        let reply = Reply {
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
                    // If nothing has changed, it was not an expected reply.
                    if client.deadline() != before && is_unicast(source_mac) {
                        host.server_mac = source_mac;
                    }
                });
            }
            _ => {}
        }
    }

    /// Handles a message about the names of the network.
    fn receive_name(&mut self, destination: Ipv4Addr, message: &Reply, now: u64) {
        let Some(config) = self.config() else {
            return;
        };
        let source = message.source.0;
        let is_for_us = destination == mdns::GROUP || destination == config.address;
        let is_near = is_host(source) && config.next_hop(source) == Some(source);
        if !is_for_us || !is_near || source == config.address {
            return;
        }
        if message.source.1 == mdns::PORT
            && let Some(browser) = &mut self.browser
        {
            browser.receive(message.content);
        }
        let answers = self.responders_mut();
        let answers = answers.filter_map(|name| name.receive(message, now));
        for answer in answers.collect::<Vec<_>>() {
            self.send_request(&answer, now);
        }
        self.take_name_events();
    }

    fn receive_reply(&mut self, reply: &Reply, now: u64) {
        for search in &mut self.searches {
            if search.result.is_none() {
                search.result = search.lookup.answer(reply);
            }
        }
        let clock = self.clock.as_mut();
        if let Some(outcome) = clock.and_then(|clock| clock.receive(reply, now)) {
            self.receive_time(outcome);
        }
    }

    /// Returns a ping to its sender, with the same content.
    fn receive_ping(&mut self, source_mac: [u8; 6], packet: &Packet) {
        let source = packet.source;
        let can_reply = is_unicast(source_mac)
            && !source.is_unspecified()
            && !source.is_multicast()
            && !source.is_broadcast();
        let is_ping = packet.content.len() >= 8 && checksum(&[packet.content]) == 0;
        if !can_reply || !is_ping {
            return;
        }
        let mut reply = packet.content.to_vec();
        reply[..2].copy_from_slice(&ICMP_ECHO_REPLY);
        reply[2..4].fill(0);
        let sum = checksum(&[&reply]);
        reply[2..4].copy_from_slice(&sum.to_be_bytes());
        let reply = ipv4(PROTOCOL_ICMP, packet.destination, source, &reply);
        // The same way it came.
        self.send(source_mac, KIND_IPV4, &reply);
    }

    fn send(&mut self, destination: [u8; 6], kind: [u8; 2], content: &[u8]) {
        let frame = ethernet(destination, self.mac, kind, content);
        self.outgoing.push_back(frame);
    }
}

/// Whole IPv4 packet.
struct Packet<'a> {
    /// Routers that it could still have gone through.
    hops: u8,
    protocol: u8,
    source: Ipv4Addr,
    destination: Ipv4Addr,
    content: &'a [u8],
}

impl<'a> Packet<'a> {
    /// Returns `None` if it is malformed, or if it is only a fragment: they are not
    /// reassembled.
    fn parse(packet: &'a [u8]) -> Option<Self> {
        const FRAGMENT: u16 = 0x3FFF; // more to come, or not the first one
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
            hops: header[8],
            protocol: header[9],
            source: [header[12], header[13], header[14], header[15]].into(),
            destination: [header[16], header[17], header[18], header[19]].into(),
            // Short frames have padding at the end.
            content: packet.get(header_size..size)?,
        })
    }

    /// Source and destination ports and content of a UDP datagram, if it is valid.
    fn datagram(&self) -> Option<(u16, u16, &'a [u8])> {
        let header = self.content.first_chunk::<UDP_HEADER>()?;
        let size = usize::from(u16::from_be_bytes([header[4], header[5]]));
        let datagram = self.content.get(..size)?;
        let has_checksum = header[6..8] != [0, 0];
        let sum = transport_checksum(PROTOCOL_UDP, self.source, self.destination, datagram);
        if has_checksum && sum != 0 {
            return None;
        }
        let from = u16::from_be_bytes([header[0], header[1]]);
        let to = u16::from_be_bytes([header[2], header[3]]);
        Some((from, to, datagram.get(UDP_HEADER..)?))
    }
}

/// Builds an Ethernet frame.
pub fn ethernet(destination: [u8; 6], source: [u8; 6], kind: [u8; 2], content: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(ETHERNET_HEADER + content.len());
    frame.extend(destination);
    frame.extend(source);
    frame.extend(kind);
    frame.extend(content);
    frame
}

fn ipv4(protocol: u8, source: Ipv4Addr, destination: Ipv4Addr, content: &[u8]) -> Vec<u8> {
    ipv4_within(MAX_HOPS, protocol, source, destination, content)
}

/// The same, for a packet that can only go through some routers.
fn ipv4_within(
    hops: u8,
    protocol: u8,
    source: Ipv4Addr,
    destination: Ipv4Addr,
    content: &[u8],
) -> Vec<u8> {
    const VERSION_AND_SIZE: u8 = 0x45;
    const DO_NOT_FRAGMENT: u8 = 0x40;
    let size = (IPV4_HEADER + content.len()) as u16;
    let mut packet = Vec::with_capacity(size.into());
    packet.extend([VERSION_AND_SIZE, 0]);
    packet.extend(size.to_be_bytes());
    packet.extend([0, 0, DO_NOT_FRAGMENT, 0, hops, protocol, 0, 0]);
    packet.extend(source.octets());
    packet.extend(destination.octets());
    let sum = checksum(&[&packet]);
    packet[10..12].copy_from_slice(&sum.to_be_bytes());
    packet.extend(content);
    packet
}

/// IPv4 packet with a UDP datagram. Each end is an address and a port.
fn udp(source: (Ipv4Addr, u16), destination: (Ipv4Addr, u16), content: &[u8]) -> Vec<u8> {
    let size = (UDP_HEADER + content.len()) as u16;
    let mut datagram = Vec::with_capacity(size.into());
    datagram.extend(source.1.to_be_bytes());
    datagram.extend(destination.1.to_be_bytes());
    datagram.extend(size.to_be_bytes());
    datagram.extend([0; 2]);
    datagram.extend(content);
    // 0 means that there is none.
    let sum = match transport_checksum(PROTOCOL_UDP, source.0, destination.0, &datagram) {
        0 => 0xFFFF,
        sum => sum,
    };
    datagram[6..8].copy_from_slice(&sum.to_be_bytes());
    ipv4(PROTOCOL_UDP, source.0, destination.0, &datagram)
}

/// The checksum of TCP and UDP also covers the addresses.
fn transport_checksum(
    protocol: u8,
    source: Ipv4Addr,
    destination: Ipv4Addr,
    content: &[u8],
) -> u16 {
    let [a, b] = (content.len() as u16).to_be_bytes();
    checksum(&[
        &source.octets(),
        &destination.octets(),
        &[0, protocol, a, b],
        content,
    ])
}

/// Internet checksum. Over data that already includes it, it gives 0 if they are correct.
/// All the parts except the last one must have an even size.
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

/// Source port for a query, from a random number.
pub fn random_port(number: u64) -> u16 {
    const FIRST: u16 = 0xC000; // from here on they are free to use
    FIRST | number as u16
}

/// Whether it can be the address of a device on the network.
pub fn is_host(address: Ipv4Addr) -> bool {
    !address.is_unspecified()
        && !address.is_loopback()
        && !address.is_multicast()
        && !address.is_broadcast()
}

/// Ethernet address for a group of devices.
pub fn group_mac(group: Ipv4Addr) -> [u8; 6] {
    let [_, a, b, c] = group.octets();
    [0x01, 0x00, 0x5E, a & 0x7F, b, c]
}

/// Whether the address is that of a single device, and not of a group.
fn is_unicast(mac: [u8; 6]) -> bool {
    mac[0] & 1 == 0
}
