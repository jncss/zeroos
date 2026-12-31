//! DHCP client: asks the router for an IP address and renews it (RFC 2131).
//!
//! It does not send or receive anything: the caller provides the time and the messages.

use crate::net::{self, Config};
use alloc::{string::String, vec::Vec};
use core::net::Ipv4Addr;

pub const SERVER_PORT: u16 = 67;
pub const CLIENT_PORT: u16 = 68;

const COOKIE: [u8; 4] = [99, 130, 83, 99];
/// Where the options start, after the header and the magic cookie.
const OPTIONS: usize = 240;
/// Some servers discard shorter messages.
const MIN_SIZE: usize = 300;

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACCEPTED: u8 = 5;
const REJECTED: u8 = 6;

const OPTION_MASK: u8 = 1;
const OPTION_GATEWAY: u8 = 3;
const OPTION_NAME_SERVER: u8 = 6;
const OPTION_HOST_NAME: u8 = 12;
const OPTION_ADDRESS: u8 = 50;
const OPTION_LEASE_TIME: u8 = 51;
const OPTION_KIND: u8 = 53;
const OPTION_SERVER: u8 = 54;
const OPTION_WANTED: u8 = 55;
const OPTION_RENEW_TIME: u8 = 58;
const OPTION_REBIND_TIME: u8 = 59;

/// Requests for an offered address before starting over.
const MAX_REQUESTS: u32 = 4;
const MIN_LEASE_S: u32 = 60;
const MIN_RENEW_WAIT_MS: u64 = 60_000;
const REJECTED_WAIT_MS: u64 = 5_000;

/// Address leased by the router. Times are in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Lease {
    pub config: Config,
    server: Ipv4Addr,
    renew_at: u64,
    rebind_at: u64,
    expires_at: u64,
}

enum State {
    Searching,
    Requesting { address: Ipv4Addr, server: Ipv4Addr },
    Bound(Lease),
}

/// Message to send.
pub struct Message {
    pub source: Ipv4Addr,
    /// `None` if it is for everyone.
    pub server: Option<Ipv4Addr>,
    pub content: Vec<u8>,
}

pub struct Client {
    mac: [u8; 6],
    name: String,
    state: State,
    transaction: u32,
    /// Messages sent in this state, and when the next one is due.
    sent: u32,
    next: u64,
    /// Messages sent since it has had no address.
    attempts: u32,
}

impl Client {
    /// `name` is usually shown in the router's list of devices: at most 255 bytes. `transaction`
    /// must be a random number.
    pub fn new(mac: [u8; 6], name: String, transaction: u32) -> Self {
        Self {
            mac,
            name,
            state: State::Searching,
            transaction,
            sent: 0,
            next: 0,
            attempts: 0,
        }
    }

    pub fn lease(&self) -> Option<&Lease> {
        match &self.state {
            State::Bound(lease) => Some(lease),
            _ => None,
        }
    }

    /// How many messages it has sent without getting an address.
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    /// When `poll` must be called again.
    pub fn deadline(&self) -> u64 {
        self.next
    }

    /// Message due at time `now`, if there is any.
    pub fn poll(&mut self, now: u64) -> Option<Message> {
        if now < self.next {
            return None;
        }
        match &self.state {
            State::Requesting { .. } if self.sent == MAX_REQUESTS => self.search(now),
            State::Bound(lease) if now >= lease.expires_at => self.search(now),
            _ => {}
        }
        let (kind, wait) = match &self.state {
            State::Searching => (DISCOVER, retry_ms(self.sent)),
            State::Requesting { .. } => (REQUEST, retry_ms(self.sent)),
            State::Bound(lease) => {
                let limit = lease.renewal_limit(now);
                let wait = ((limit - now) / 2).max(MIN_RENEW_WAIT_MS);
                (REQUEST, wait.min(limit - now))
            }
        };
        self.sent = self.sent.saturating_add(1);
        if self.lease().is_none() {
            self.attempts = self.attempts.saturating_add(1);
        }
        self.next = now + wait;
        Some(self.message(kind, now))
    }

    /// Handles a message received at the client port.
    pub fn receive(&mut self, content: &[u8], now: u64) {
        let Some(reply) = Reply::parse(content, self.transaction, &self.mac) else {
            return;
        };
        match (&self.state, reply.kind) {
            (State::Searching, OFFER) if self.sent > 0 => {
                if let Some(lease) = reply.lease(now) {
                    self.state = State::Requesting {
                        address: lease.config.address,
                        server: lease.server,
                    };
                    (self.sent, self.next) = (0, now);
                }
            }
            (State::Requesting { server, .. }, ACCEPTED) if reply.server == Some(*server) => {
                self.accept(&reply, now);
            }
            (State::Requesting { server, .. }, REJECTED) if reply.server == Some(*server) => {
                self.search(now + REJECTED_WAIT_MS);
            }
            // Only if it has asked to renew it.
            (State::Bound(_), ACCEPTED) if self.sent > 0 => self.accept(&reply, now),
            (State::Bound(_), REJECTED) if self.sent > 0 => self.search(now),
            _ => {}
        }
    }

    fn accept(&mut self, reply: &Reply, now: u64) {
        if let Some(lease) = reply.lease(now) {
            self.next = lease.renew_at;
            self.state = State::Bound(lease);
            self.sent = 0;
            self.attempts = 0;
            self.transaction = self.transaction.wrapping_add(1);
        }
    }

    /// Starts over at time `at`.
    fn search(&mut self, at: u64) {
        self.state = State::Searching;
        (self.sent, self.next) = (0, at);
        self.transaction = self.transaction.wrapping_add(1);
    }

    fn message(&self, kind: u8, now: u64) -> Message {
        let mut content = Vec::with_capacity(MIN_SIZE);
        // Request, Ethernet, 6-byte addresses, and no routers in between.
        content.extend([1, 1, 6, 0]);
        content.extend(self.transaction.to_be_bytes());
        content.extend([0; 4]);
        let own = self
            .lease()
            .map_or(Ipv4Addr::UNSPECIFIED, |l| l.config.address);
        content.extend(own.octets());
        content.resize(28, 0);
        content.extend(self.mac);
        content.resize(OPTIONS - COOKIE.len(), 0);
        content.extend(COOKIE);

        content.extend([OPTION_KIND, 1, kind]);
        if let State::Requesting { address, server } = &self.state {
            content.extend([OPTION_ADDRESS, 4]);
            content.extend(address.octets());
            content.extend([OPTION_SERVER, 4]);
            content.extend(server.octets());
        }
        content.extend([OPTION_HOST_NAME, self.name.len() as u8]);
        content.extend(self.name.as_bytes());
        content.extend([OPTION_WANTED, 3]);
        content.extend([OPTION_MASK, OPTION_GATEWAY, OPTION_NAME_SERVER]);
        content.push(255);
        content.resize(content.len().max(MIN_SIZE), 0);

        // To renew it, it first asks the same server and, if there is no answer, everyone.
        let server = self.lease().filter(|lease| now < lease.rebind_at);
        Message {
            source: own,
            server: server.map(|lease| lease.server),
            content,
        }
    }
}

impl Lease {
    /// Until when it must try to renew it in the way that applies at time `now`.
    fn renewal_limit(&self, now: u64) -> u64 {
        if now < self.rebind_at {
            self.rebind_at
        } else {
            self.expires_at
        }
    }
}

/// Wait before repeating a message already sent `sent` times: from 2 to 32 seconds.
fn retry_ms(sent: u32) -> u64 {
    2_000 << sent.min(4)
}

struct Reply<'a> {
    kind: u8,
    address: Ipv4Addr,
    server: Option<Ipv4Addr>,
    options: &'a [u8],
}

impl<'a> Reply<'a> {
    /// Returns `None` if it is not a reply to `transaction`, or if it is malformed.
    fn parse(content: &'a [u8], transaction: u32, mac: &[u8; 6]) -> Option<Self> {
        let (header, options) = content.split_at_checked(OPTIONS)?;
        let is_reply = header[..3] == [2, 1, 6]
            && header[4..8] == transaction.to_be_bytes()
            && header[28..34] == *mac
            && header[OPTIONS - COOKIE.len()..] == COOKIE;
        if !is_reply {
            return None;
        }
        let &[kind] = option(options, OPTION_KIND)? else {
            return None;
        };
        Some(Self {
            kind,
            address: Ipv4Addr::from([header[16], header[17], header[18], header[19]]),
            server: address_option(options, OPTION_SERVER),
            options,
        })
    }

    /// Offered address, if it is valid.
    fn lease(&self, now: u64) -> Option<Lease> {
        let address = self.address;
        if !net::is_host(address) {
            return None;
        }
        let mask = address_option(self.options, OPTION_MASK)
            .unwrap_or(Ipv4Addr::new(255, 255, 255, 0))
            .to_bits();
        if mask.leading_ones() + mask.trailing_zeros() != 32 {
            return None;
        }

        let seconds = |tag| {
            let value = option(self.options, tag)?;
            Some(u32::from_be_bytes(value.try_into().ok()?))
        };
        let at = |seconds: u32| match seconds {
            u32::MAX => u64::MAX, // forever
            seconds => now + u64::from(seconds) * 1000,
        };
        let duration = seconds(OPTION_LEASE_TIME)?.max(MIN_LEASE_S);
        let (renew, rebind) = seconds(OPTION_RENEW_TIME)
            .zip(seconds(OPTION_REBIND_TIME))
            .filter(|&(renew, rebind)| MIN_LEASE_S / 2 <= renew && renew < rebind)
            .filter(|&(_, rebind)| rebind < duration)
            .unwrap_or(match duration {
                u32::MAX => (duration, duration),
                duration => (duration / 2, duration - duration / 8),
            });
        Some(Lease {
            config: Config {
                address,
                prefix: mask.leading_ones(),
                gateway: address_option(self.options, OPTION_GATEWAY),
                name_server: address_option(self.options, OPTION_NAME_SERVER),
            },
            server: self.server?,
            renew_at: at(renew),
            rebind_at: at(rebind),
            expires_at: at(duration),
        })
    }
}

fn address_option(options: &[u8], tag: u8) -> Option<Ipv4Addr> {
    // There may be more than one address: the first one is preferred.
    let value: [u8; 4] = *option(options, tag)?.first_chunk()?;
    Some(value.into())
}

/// Value of option `tag`.
fn option(mut options: &[u8], tag: u8) -> Option<&[u8]> {
    const PADDING: u8 = 0;
    const END: u8 = 255;
    loop {
        match *options {
            [PADDING, ref rest @ ..] => options = rest,
            [END, ..] => return None,
            [found, size, ref rest @ ..] => {
                let (value, rest) = rest.split_at_checked(size as usize)?;
                if found == tag {
                    return Some(value);
                }
                options = rest;
            }
            _ => return None,
        }
    }
}
