//! Server for many clients at once: none of them holds up the others. It is for protocols in which
//! each one stays connected; for web pages, see `web`. It is not encrypted.

use crate::{
    Error,
    net::{Connection, Ipv4Addr, Listener, Ready, Watch, wait_any},
    uptime_ms,
};
use alloc::{collections::VecDeque, vec::Vec};

/// The program still has numbers left for other things: see `abi::MAX_HANDLES`. The others wait for
/// their turn.
const MAX_CLIENTS: usize = 50;
/// What can be waiting for a client that does not read.
const MAX_WAITING: usize = 256 << 10;
/// What is taken from each one at once.
const MAX_CHUNK: usize = 4 << 10;
/// How long a client that is leaving has to take each part of what was left for it.
const LEAVING_MS: u64 = 10_000;
/// After not having been able to accept somebody, for lack of memory or something else.
const REST_MS: u64 = 1_000;

pub struct Server {
    listener: Listener,
    peers: Vec<Peer>,
    events: VecDeque<Event>,
    /// For the next one.
    next_client: u32,
    accepts_at: u64,
}

/// Name of a client, which is not used again for another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Client(u32);

/// Something that has happened.
#[derive(Debug, PartialEq)]
pub enum Event {
    Connected(Client),
    /// A part of what it sends, which does not have to be the same as it sent at once: a message may come
    /// in several parts, and several messages in one.
    Received(Client, Vec<u8>),
    /// It has gone, or did not read what was sent to it. Not after `Server::disconnect`.
    Left(Client),
}

struct Peer {
    client: Client,
    connection: Connection,
    address: Ipv4Addr,
    /// What has not been sent yet.
    waiting: VecDeque<u8>,
    /// Nothing else is expected from it: when it has to have taken something of what was waiting.
    leaves_at: Option<u64>,
}

impl Server {
    /// `port` is as in `Listener::open`.
    pub fn open(port: u16) -> Result<Self, Error> {
        Ok(Self {
            listener: Listener::open(port)?,
            peers: Vec::new(),
            events: VecDeque::new(),
            next_client: 0,
            accepts_at: 0,
        })
    }

    /// Waits until something happens, for `timeout_ms` at most. It must be called over and over, since
    /// it is also what sends what is waiting.
    pub fn next(&mut self, timeout_ms: u32) -> Result<Option<Event>, Error> {
        let end = uptime_ms() + u64::from(timeout_ms);
        loop {
            if let Some(event) = self.events.pop_front() {
                return Ok(Some(event));
            }
            let now = uptime_ms();
            let mut watches: Vec<_> = self.peers.iter().map(Peer::watch).collect();
            let can_accept = self.peers.len() < MAX_CLIENTS && now >= self.accepts_at;
            if can_accept {
                watches.push(Watch::accept(&self.listener));
            }
            let leaving = self.peers.iter().filter_map(|peer| peer.leaves_at);
            let rest = Some(self.accepts_at).filter(|&time| time > now);
            let wake_at = leaving.chain(rest).min().unwrap_or(u64::MAX).min(end);
            let ready = wait_any(&watches, wake_at.saturating_sub(now) as u32)?;

            let mut all = ready.iter();
            let events = &mut self.events;
            self.peers.retain_mut(|peer| {
                let ready = all.next().is_some_and(|ready| peer.attend(ready, events));
                ready && peer.leaves_at.is_none_or(|time| uptime_ms() < time)
            });
            if can_accept && all.next().is_some_and(|ready| ready.receive) {
                self.accept();
            }
            if self.events.is_empty() && uptime_ms() >= end {
                return Ok(None);
            }
        }
    }

    fn accept(&mut self) {
        let mut connection = match self.listener.accept_within(0) {
            Ok(Some(connection)) => connection,
            Ok(None) => return,
            Err(_) => {
                self.accepts_at = uptime_ms() + REST_MS;
                return;
            }
        };
        connection.timeout_ms = 0;
        // It may have already gone.
        let Ok((address, _)) = connection.remote() else {
            return;
        };
        let client = Client(self.next_client);
        self.next_client += 1;
        self.peers.push(Peer {
            client,
            connection,
            address,
            waiting: VecDeque::new(),
            leaves_at: None,
        });
        self.events.push_back(Event::Connected(client));
    }

    /// Sends something to a client, without waiting. If it has already gone, nothing happens. One that
    /// does not read, or not as fast as it is sent to, is disconnected when there are already 256 KiB
    /// waiting for it: see `waiting`.
    pub fn send(&mut self, client: Client, data: impl AsRef<[u8]>) {
        let Some(index) = self.find(client) else {
            return;
        };
        if !self.peers[index].send(data.as_ref()) {
            self.peers.remove(index);
            self.events.push_back(Event::Left(client));
        }
    }

    /// Ends the connection of a client, once it has taken what was sent to it. What it has sent and
    /// has not been returned by `next` is lost.
    pub fn disconnect(&mut self, client: Client) {
        if let Some(index) = self.find(client) {
            self.events.retain(|event| event.client() != client);
            match self.peers[index].waiting.is_empty() {
                true => drop(self.peers.remove(index)),
                false => self.peers[index].leave(),
            }
        }
    }

    /// How many bytes a client still has to take. If they are a lot, what is not important can be left out,
    /// or sent later.
    pub fn waiting(&self, client: Client) -> usize {
        self.find(client)
            .map_or(0, |index| self.peers[index].waiting.len())
    }

    /// Those that are connected, in the order in which they have arrived.
    pub fn clients(&self) -> Vec<Client> {
        let peers = self.peers.iter().filter(|peer| peer.leaves_at.is_none());
        peers.map(|peer| peer.client).collect()
    }

    /// Where a client is connected from, unless it has already gone.
    pub fn address(&self, client: Client) -> Option<Ipv4Addr> {
        self.find(client).map(|index| self.peers[index].address)
    }

    fn find(&self, client: Client) -> Option<usize> {
        let mut peers = self.peers.iter();
        peers.position(|peer| peer.client == client && peer.leaves_at.is_none())
    }
}

impl Event {
    fn client(&self) -> Client {
        match *self {
            Event::Connected(client) | Event::Received(client, _) | Event::Left(client) => client,
        }
    }
}

impl Peer {
    fn watch(&self) -> Watch {
        match (self.leaves_at, self.waiting.is_empty()) {
            (Some(_), _) => Watch::send(&self.connection),
            (None, true) => Watch::receive(&self.connection),
            (None, false) => Watch::both(&self.connection),
        }
    }

    /// Does what can be done without waiting. Returns `false` if the connection is over.
    fn attend(&mut self, ready: &Ready, events: &mut VecDeque<Event>) -> bool {
        if ready.send && !self.flush() {
            if self.leaves_at.is_none() {
                events.push_back(Event::Left(self.client));
            }
            return false;
        }
        if self.leaves_at.is_some() {
            return !self.waiting.is_empty();
        }
        if !ready.receive {
            return true;
        }
        let mut buffer = [0; MAX_CHUNK];
        match self.connection.receive(&mut buffer) {
            Ok(count) if count > 0 => {
                events.push_back(Event::Received(self.client, buffer[..count].into()));
                true
            }
            Err(Error::Timeout) => true,
            result => {
                events.push_back(Event::Left(self.client));
                // It may have only finished sending, and still be reading.
                self.leave();
                result.is_ok() && !self.waiting.is_empty()
            }
        }
    }

    fn leave(&mut self) {
        self.leaves_at = Some(uptime_ms() + LEAVING_MS);
    }

    /// Returns `false` if the connection has been lost, or there was already too much waiting.
    fn send(&mut self, data: &[u8]) -> bool {
        if self.waiting.len() > MAX_WAITING {
            return false;
        }
        self.waiting.extend(data);
        self.flush()
    }

    /// Sends what it can take now of what is waiting. Returns `false` if the connection has been lost.
    fn flush(&mut self) -> bool {
        let Ok(count) = self.connection.send_some(self.waiting.as_slices().0) else {
            return false;
        };
        self.waiting.drain(..count);
        if count > 0 && self.leaves_at.is_some() {
            self.leave();
        }
        true
    }
}
