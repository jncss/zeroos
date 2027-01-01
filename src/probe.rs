//! Tools to look at the network, for whoever manages the board: pings to others, which also find the
//! way to them, and who there is on the local network.
//!
//! They do not send or receive anything: `net` does it.

use alloc::{collections::VecDeque, vec::Vec};
use core::net::Ipv4Addr;

const ECHO_REPLY: u8 = 0;
const UNREACHABLE: u8 = 3;
const ECHO: u8 = 8;
/// It has gone through as many routers as it could.
const EXPIRED: u8 = 11;
const ICMP_HEADER: usize = 8;
const PROTOCOL_ICMP: u8 = 1;

/// The largest content that fits in a frame.
pub const MAX_SIZE: usize = 1_472;
const MAX_PINGS: usize = 32;
/// While a ping has been waiting for less than this, the time is measured well (see
/// `Pings::is_measuring`).
const MEASURED_MS: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// It has arrived.
    Reply,
    /// A router on the way has received it with no hops left.
    Expired,
    /// Somebody on the way says that it cannot arrive, and why.
    Unreachable(&'static str),
}

/// What has come back from a ping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Echo {
    pub outcome: Outcome,
    pub source: Ipv4Addr,
    /// In milliseconds.
    pub time: u64,
    /// Those left for the answer when it arrived (TTL).
    pub hops: u8,
}

struct Ping {
    id: u64,
    destination: Ipv4Addr,
    /// It goes in the message and comes back.
    number: [u8; 4],
    hops: u8,
    size: usize,
    sent_at: Option<u64>,
    echo: Option<Echo>,
}

/// Those that somebody is waiting for.
pub struct Pings(Vec<Ping>);

impl Pings {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// It will be called `id`, and it is there until `remove` is called. `hops` is how many routers it
    /// can reach. `number` must be random. Returns `false` if there are too many.
    pub fn add(
        &mut self,
        id: u64,
        destination: Ipv4Addr,
        hops: u8,
        size: usize,
        number: u32,
    ) -> bool {
        if self.0.len() == MAX_PINGS {
            return false;
        }
        self.0.push(Ping {
            id,
            destination,
            number: number.to_be_bytes(),
            hops,
            size: size.min(MAX_SIZE),
            sent_at: None,
            echo: None,
        });
        true
    }

    pub fn remove(&mut self, id: u64) {
        self.0.retain(|ping| ping.id != id);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn echo(&self, id: u64) -> Option<Echo> {
        self.0.iter().find(|ping| ping.id == id)?.echo
    }

    /// Next one to send: where, with how many hops, and the message, without its checksum.
    pub fn poll(&mut self, now: u64) -> Option<(Ipv4Addr, u8, Vec<u8>)> {
        let ping = self.0.iter_mut().find(|ping| ping.sent_at.is_none())?;
        ping.sent_at = Some(now);
        let mut message = Vec::with_capacity(ICMP_HEADER + ping.size);
        message.extend([ECHO, 0, 0, 0]);
        message.extend(ping.number);
        message.extend((0..ping.size).map(|n| n as u8));
        Some((ping.destination, ping.hops, message))
    }

    /// Whether an answer may arrive at any moment, so that somebody has to be waiting for it.
    pub fn is_measuring(&self, now: u64) -> bool {
        let mut waiting = self.0.iter().filter(|ping| ping.echo.is_none());
        waiting.any(|ping| ping.sent_at.is_none_or(|time| now < time + MEASURED_MS))
    }

    /// Handles a message whose checksum is right. `hops` are those that it had left.
    pub fn receive(&mut self, source: Ipv4Addr, hops: u8, message: &[u8], now: u64) {
        let Some((header, content)) = message.split_first_chunk::<ICMP_HEADER>() else {
            return;
        };
        let &[kind, code, _, _, number @ ..] = header;
        let (outcome, destination, number) = match kind {
            ECHO_REPLY => (Outcome::Reply, source, number),
            EXPIRED | UNREACHABLE => {
                let Some((destination, number)) = quoted(content) else {
                    return;
                };
                let outcome = match kind {
                    EXPIRED => Outcome::Expired,
                    _ => Outcome::Unreachable(reason(code)),
                };
                (outcome, destination, number)
            }
            _ => return,
        };
        let ping = self.0.iter_mut().find(|ping| {
            ping.number == number && ping.destination == destination && ping.echo.is_none()
        });
        if let Some(ping) = ping
            && let Some(sent_at) = ping.sent_at
        {
            ping.echo = Some(Echo {
                outcome,
                source,
                time: now - sent_at,
                hops,
            });
        }
    }
}

/// Destination and number of a ping, from the start of its packet, which is what comes back when it
/// does not arrive.
fn quoted(packet: &[u8]) -> Option<(Ipv4Addr, [u8; 4])> {
    let header = packet.first_chunk::<20>()?;
    let message = packet.get(usize::from(header[0] & 0xF) * 4..)?;
    let message = message.first_chunk::<ICMP_HEADER>()?;
    let is_ping = header[0] >> 4 == 4 && header[9] == PROTOCOL_ICMP && message[0] == ECHO;
    let destination = [header[16], header[17], header[18], header[19]];
    let number = [message[4], message[5], message[6], message[7]];
    is_ping.then_some((destination.into(), number))
}

fn reason(code: u8) -> &'static str {
    match code {
        0 | 6 | 11 => "there is no way to that network",
        1 | 7 | 12 => "the device does not answer to its router",
        4 => "it is too large for a part of the way",
        9 | 10 | 13 => "a firewall does not let it through",
        _ => "it cannot be reached",
    }
}

/// Somebody on the local network.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Device {
    pub address: Ipv4Addr,
    pub mac: [u8; 6],
}

/// Asks for every address of the local network, to find out who there is. Everybody has to answer to
/// this (ARP), also those who do not answer to pings.
pub struct Sweep {
    pub first: Ipv4Addr,
    pub last: Ipv4Addr,
    /// Whether the network has more addresses than those.
    pub is_partial: bool,
    pub devices: Vec<Device>,
    pub ended_at: Option<u64>,
    /// Those that have not answered yet, in this round.
    pending: VecDeque<u32>,
    total: usize,
    round: usize,
    next: u64,
}

impl Sweep {
    /// Phones sleep, and what is sent to everybody gets lost easily.
    const ROUNDS: usize = 3;
    const PACE_MS: u64 = 5;
    const MAX_LATE_MS: u64 = 50;
    const ROUND_WAIT_MS: u64 = 1_000;
    /// In a larger network, only the closest addresses.
    const MAX_BITS: u32 = 10;

    /// `own`: the board itself, in a network whose part of the address is the first `prefix` bits.
    pub fn new(own: Device, prefix: u32, now: u64) -> Self {
        let bits = 32 - prefix.min(32);
        let address = own.address.to_bits();
        let ends = |bits: u32| {
            let rest = u32::MAX.checked_shr(32 - bits).unwrap_or(0);
            (address & !rest, address | rest)
        };
        let (mut first, mut last) = ends(bits.min(Self::MAX_BITS));
        // Neither the network nor everybody in it is a device.
        if bits >= 2 {
            let (network, everybody) = ends(bits);
            first = first.max(network + 1);
            last = last.min(everybody - 1);
        }
        let pending: VecDeque<u32> = (first..=last).filter(|&other| other != address).collect();
        Self {
            first: first.into(),
            last: last.into(),
            is_partial: bits > Self::MAX_BITS,
            devices: Vec::from([own]),
            ended_at: None,
            total: pending.len(),
            pending,
            round: 0,
            next: now,
        }
    }

    pub fn is_running(&self) -> bool {
        self.ended_at.is_none()
    }

    /// How much of it is done, from 0 to 100.
    pub fn progress(&self) -> usize {
        if !self.is_running() {
            return 100;
        }
        let asked = self.total - self.pending.len().min(self.total);
        (self.round * self.total + asked) * 100 / (Self::ROUNDS * self.total).max(1)
    }

    pub fn deadline(&self) -> u64 {
        match self.is_running() {
            true => self.next,
            false => u64::MAX,
        }
    }

    /// Next address to ask for. There may be more.
    pub fn poll(&mut self, now: u64) -> Option<Ipv4Addr> {
        if !self.is_running() || now < self.next {
            return None;
        }
        if let Some(address) = self.pending.pop_front() {
            self.next = match self.pending.is_empty() {
                true => now + Self::ROUND_WAIT_MS,
                // Those that are late go out together, but not if there are too many.
                false => (self.next + Self::PACE_MS).max(now.saturating_sub(Self::MAX_LATE_MS)),
            };
            return Some(address.into());
        }
        self.round += 1;
        if self.round < Self::ROUNDS {
            let all = u32::from(self.first)..=self.last.into();
            let is_missing = |&address: &u32| {
                let mut devices = self.devices.iter();
                devices.all(|one| one.address.to_bits() != address)
            };
            self.pending = all.filter(is_missing).collect();
        }
        if self.pending.is_empty() {
            self.ended_at = Some(now);
        }
        None
    }

    /// Somebody has said which address they have. Returns whether it was for this.
    pub fn add(&mut self, device: Device) -> bool {
        /// If two devices have the same address, both are there. Somebody could make up many.
        const MAX_DEVICES: usize = 2_048;
        if !self.is_running() || !(self.first..=self.last).contains(&device.address) {
            return false;
        }
        if self.devices.len() < MAX_DEVICES && !self.devices.contains(&device) {
            self.devices.push(device);
        }
        true
    }
}
