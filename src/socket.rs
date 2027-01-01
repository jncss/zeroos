//! Network connections of the programs and of whoever manages the board.
//!
//! The task that serves the network shares its `Host` here. The others use it from their
//! own tasks, and sleep while they wait for something to happen.

use crate::{
    abi::Error,
    dns::{self, Answer, Question},
    lock::Mutex,
    mdns,
    net::{Host, Refusal},
    probe::Echo,
    sched,
    tcp::{self, Connection},
    timer,
};
use alloc::{string::String, vec::Vec};
use core::{
    net::Ipv4Addr,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// How long the other end can take to accept a connection.
const OPEN_WAIT_MS: u64 = 15_000;
/// Names of the board that the programs can have asked for, all together.
const MAX_NAMES: usize = 64;

static NETWORK: Mutex<Network> = Mutex::new(Network {
    host: None,
    ports: Vec::new(),
    sockets: Vec::new(),
    names: Vec::new(),
});

struct Network {
    /// It is only there while the board is connected to the Wi-Fi network.
    host: Option<Host>,
    /// Each `Listener`, and its port. They are still there without a network, so that programs do
    /// not have to do anything when it comes back.
    ports: Vec<(Owner, u16)>,
    /// Each `Socket`.
    sockets: Vec<Owner>,
    /// The same for each `Name`.
    names: Vec<(u64, String)>,
}

/// Who has a `Listener` or a `Socket`.
#[derive(Clone, Copy)]
struct Owner {
    id: u64,
    /// `sched::TaskInfo::program`, which is that of a program that is still running.
    program: usize,
    /// Since when, in milliseconds since the board started.
    since: u64,
}

impl Owner {
    /// The current task.
    fn new(id: u64) -> Self {
        Self {
            id,
            program: sched::current_program(),
            since: timer::uptime_ms(),
        }
    }
}

/// What is known about a port where connections are accepted, for whoever manages the board.
pub struct PortInfo {
    pub port: u16,
    /// `sched::TaskInfo::program` of the program that attends to it.
    pub program: usize,
}

/// The same, for a connection.
pub struct SocketInfo {
    pub connection: tcp::Info,
    /// The same as in `PortInfo`. `None` if the program has already left it and it cannot be known.
    pub program: Option<usize>,
    /// When the program took it, in milliseconds since the board started, if it still has it.
    pub since: Option<u64>,
}

/// The ports where connections are accepted, and all the connections.
pub fn list() -> (Vec<PortInfo>, Vec<SocketInfo>) {
    NETWORK.with(|network| {
        let ports = network.ports.iter().map(|&(owner, port)| PortInfo {
            port,
            program: owner.program,
        });
        let info = |connection: tcp::Info| {
            let mut sockets = network.sockets.iter();
            let owner = sockets.find(|owner| owner.id == connection.id);
            let mut ports = network.ports.iter();
            let port = ports.find(|(_, port)| *port == connection.port);
            SocketInfo {
                program: owner
                    .or(port.map(|(owner, _)| owner))
                    .map(|owner| owner.program),
                since: owner.map(|owner| owner.since),
                connection,
            }
        };
        let connections = network.host.iter().flat_map(Host::connections).map(info);
        (ports.collect(), connections.collect())
    })
}

/// Makes the network available to the programs.
pub fn start(mut host: Host) {
    NETWORK.with(|network| {
        for &(owner, port) in &network.ports {
            host.listen(owner.id, port);
        }
        for (id, name) in &network.names {
            host.add_name(*id, name.clone());
        }
        network.host = Some(host);
    });
}

/// The network is lost, with all the connections.
pub fn stop() {
    NETWORK.with(|network| network.host = None);
}

/// Runs `f`, which must be short, unless there is no network.
pub fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    NETWORK.with(|network| network.host.as_mut().map(f))
}

/// Number that has never been used for a search, a connection or a listener.
fn new_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Relaxed)
}

/// Sleeps until `check` returns something, for `limit_ms` at most, or until the program has to
/// stop.
pub fn wait<R>(
    limit_ms: u64,
    mut check: impl FnMut() -> Option<Result<R, Error>>,
) -> Result<R, Error> {
    let deadline = timer::uptime_ms() + limit_ms;
    loop {
        if let Some(result) = check() {
            return result;
        }
        if timer::uptime_ms() >= deadline || sched::must_leave() {
            return Err(Error::Timeout);
        }
        sched::sleep_ms(1); // until the next tick
    }
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Unreachable => Error::Unreachable,
            Refusal::TooMany => Error::TooMany,
        }
    }
}

/// Address of the board, waiting for it for `limit_ms` at most.
pub fn address(limit_ms: u64) -> Result<Ipv4Addr, Error> {
    wait(limit_ms, || with_host(|host| host.address())?.map(Ok))
}

/// Looks up the address of a name, which can also be an address already.
pub fn resolve(name: String) -> Result<Ipv4Addr, Error> {
    if let Ok(address) = name.parse() {
        return Ok(address);
    }
    if !dns::is_name(&name) {
        return Err(Error::Invalid);
    }
    if with_host(|host| host.is_own_name(&name)) == Some(true) {
        return Ok(Ipv4Addr::LOCALHOST);
    }
    let server = with_host(|host| host.name_server()).flatten();
    let question = Question {
        name,
        kind: dns::KIND_ADDRESS,
        server: (server.ok_or(Error::Unreachable)?, dns::PORT),
    };
    let result = ask(question)?.and_then(|answer| answer.address());
    result.map_err(|error| match error {
        dns::Error::NotFound => Error::NotFound,
        dns::Error::Refused(_) => Error::Refused,
        dns::Error::Silent => Error::Timeout,
    })
}

/// Asks somebody about a name.
pub fn ask(question: Question) -> Result<Result<Answer, dns::Error>, Error> {
    let id = new_id();
    with_host(|host| host.ask(id, question)).ok_or(Error::Unreachable)??;
    // The search has its own time limit.
    wait(u64::MAX / 2, || {
        let result = with_host(|host| host.answer(id));
        result.unwrap_or(Some(Err(dns::Error::Silent))).map(Ok)
    })
}

/// Sends a ping that can reach up to `hops` routers, and waits for what comes back, for `limit_ms`
/// at most.
pub fn ping(address: Ipv4Addr, hops: u8, size: usize, limit_ms: u64) -> Result<Echo, Error> {
    let id = new_id();
    with_host(|host| host.ping(id, address, hops, size)).ok_or(Error::Unreachable)??;
    let result = wait(limit_ms, || with_host(|host| host.echo(id))?.map(Ok));
    with_host(|host| host.end_ping(id));
    result
}

/// Port where a program accepts TCP connections, until it is dropped.
pub struct Listener {
    id: u64,
}

impl Drop for Listener {
    fn drop(&mut self) {
        NETWORK.with(|network| {
            network.ports.retain(|(owner, _)| owner.id != self.id);
            if let Some(host) = &mut network.host {
                host.unlisten(self.id);
            }
        });
    }
}

impl Listener {
    /// The network is not needed yet.
    pub fn open(port: u16) -> Result<Self, Error> {
        if !(1..tcp::FIRST_FREE_PORT).contains(&port) {
            return Err(Error::Invalid);
        }
        let id = new_id();
        let owner = Owner::new(id);
        NETWORK.with(|network| {
            if network.ports.iter().any(|&(_, used)| used == port) {
                return Err(Error::InUse);
            }
            network.ports.push((owner, port));
            if let Some(host) = &mut network.host {
                host.listen(id, port);
            }
            Ok(Self { id })
        })
    }

    /// Waits until somebody connects, for `limit_ms` at most.
    pub fn accept(&self, limit_ms: u64) -> Result<Socket, Error> {
        let id = new_id();
        wait(limit_ms, || {
            let is_taken = with_host(|host| host.take(self.id, id)).unwrap_or(false);
            is_taken.then(|| Ok(Socket::new(id)))
        })
    }
}

/// Another name of the board on the local network, which a program wants until it is dropped.
pub struct Name {
    id: u64,
}

impl Drop for Name {
    fn drop(&mut self) {
        NETWORK.with(|network| {
            network.names.retain(|&(id, _)| id != self.id);
            if let Some(host) = &mut network.host {
                host.remove_name(self.id);
            }
        });
    }
}

impl Name {
    /// It can end in `mdns::DOMAIN` or not. The network is not needed yet.
    pub fn open(name: &str) -> Result<Self, Error> {
        let name = name.to_ascii_lowercase();
        let name = name.strip_suffix(mdns::DOMAIN).unwrap_or(&name);
        if !mdns::is_name(name) {
            return Err(Error::Invalid);
        }
        NETWORK.with(|network| {
            if network.names.iter().any(|(_, used)| used == name) {
                return Err(Error::InUse);
            }
            if network.names.len() == MAX_NAMES {
                return Err(Error::TooMany);
            }
            let id = new_id();
            network.names.push((id, name.into()));
            if let Some(host) = &mut network.host {
                host.add_name(id, name.into());
            }
            Ok(Self { id })
        })
    }
}

/// Something that `wait_any` watches, and what is wanted from it or can already be done.
pub struct Watch<'a> {
    pub source: Source<'a>,
    pub receive: bool,
    pub send: bool,
}

pub enum Source<'a> {
    Port(&'a Listener),
    Connection(&'a Socket),
}

/// Waits until something that is wanted can be done, for `limit_ms` at most, and only leaves that
/// marked. Returns how many of them have something.
pub fn wait_any(watches: &mut [Watch], limit_ms: u64) -> usize {
    let result = wait(limit_ms, || {
        let ready: Vec<_> = NETWORK.with(|network| {
            let mut host = network.host.as_mut();
            watches
                .iter()
                .map(|watch| watch.check(host.as_deref_mut()))
                .collect()
        });
        let count = ready.iter().filter(|(receive, send)| *receive || *send);
        let count = count.count();
        if count == 0 {
            return None;
        }
        for (watch, ready) in watches.iter_mut().zip(ready) {
            (watch.receive, watch.send) = ready;
        }
        Some(Ok(count))
    });
    result.unwrap_or_else(|_| {
        for watch in watches {
            (watch.receive, watch.send) = (false, false);
        }
        0
    })
}

impl Watch<'_> {
    /// Whether what is wanted can be done now: receiving and sending.
    fn check(&self, host: Option<&mut Host>) -> (bool, bool) {
        match self.source {
            // Without a network, it waits for it to come back.
            Source::Port(listener) => {
                let has_somebody = host.is_some_and(|host| host.has_pending(listener.id));
                (self.receive && has_somebody, false)
            }
            Source::Connection(socket) => {
                let connection = host.and_then(|host| host.owned(socket.id));
                // If it has been lost, whatever is tried fails at once.
                let (receive, send) = connection.map_or((true, true), |connection| {
                    (connection.can_receive(), connection.can_send())
                });
                (self.receive && receive, self.send && send)
            }
        }
    }
}

/// TCP connection of a program. When it is dropped, it ends once everything has been sent.
pub struct Socket {
    id: u64,
}

impl Drop for Socket {
    fn drop(&mut self) {
        NETWORK.with(|network| {
            network.sockets.retain(|owner| owner.id != self.id);
            if let Some(host) = &mut network.host {
                host.release(self.id);
            }
        });
    }
}

impl Socket {
    fn new(id: u64) -> Self {
        let owner = Owner::new(id);
        NETWORK.with(|network| network.sockets.push(owner));
        Self { id }
    }

    /// Does not wait until the other end accepts it. Until then, nothing can be sent.
    pub fn start(address: Ipv4Addr, port: u16) -> Result<Self, Error> {
        let socket = Self::new(new_id());
        with_host(|host| host.open(socket.id, (address, port))).ok_or(Error::Unreachable)??;
        Ok(socket)
    }

    /// Waits until the other end accepts it.
    pub fn open(address: Ipv4Addr, port: u16) -> Result<Self, Error> {
        Self::open_within(address, port, OPEN_WAIT_MS)
    }

    /// The same, for `limit_ms` at most.
    pub fn open_within(address: Ipv4Addr, port: u16, limit_ms: u64) -> Result<Self, Error> {
        let socket = Self::start(address, port)?;
        wait(limit_ms, || {
            socket.check(|connection| match connection {
                connection if connection.was_refused() => Some(Err(Error::Refused)),
                connection if connection.is_requesting() => None,
                _ => Some(Ok(())),
            })
        })?;
        Ok(socket)
    }

    /// Address and port of the other end.
    pub fn remote(&self) -> Result<(Ipv4Addr, u16), Error> {
        let remote = with_host(|host| host.owned(self.id).map(|connection| connection.remote()));
        remote.flatten().ok_or(Error::Lost)
    }

    /// Waits until at least a part of `data` can be queued. Returns how much.
    pub fn send(&self, data: &[u8]) -> Result<usize, Error> {
        // If the other end stops answering, the connection ends by itself.
        self.send_within(data, u64::MAX / 2)
    }

    /// The same, for `limit_ms` at most.
    pub fn send_within(&self, data: &[u8], limit_ms: u64) -> Result<usize, Error> {
        wait(limit_ms, || {
            self.check(|connection| {
                if connection.is_requesting() {
                    return None;
                }
                if connection.was_refused() {
                    return Some(Err(Error::Refused));
                }
                if !connection.is_open() {
                    return Some(Err(Error::Lost));
                }
                let size = data.len().min(connection.room());
                connection.write(&data[..size]);
                (size > 0 || data.is_empty()).then_some(Ok(size))
            })
        })
    }

    /// Waits until something arrives, for `limit_ms` at most. Returns up to `size` bytes:
    /// none if the other end has finished.
    pub fn receive(&self, size: usize, limit_ms: u64) -> Result<Vec<u8>, Error> {
        wait(limit_ms, || {
            self.check(|connection| {
                if connection.received() > 0 || connection.is_finished() {
                    return Some(Ok(connection.read(size)));
                }
                connection.is_over().then_some(Err(Error::Lost))
            })
        })
    }

    fn check<R>(
        &self,
        f: impl FnOnce(&mut Connection) -> Option<Result<R, Error>>,
    ) -> Option<Result<R, Error>> {
        let result = with_host(|host| host.owned(self.id).map(f)).flatten();
        result.unwrap_or(Some(Err(Error::Lost)))
    }
}
