//! Network connections of the programs.
//!
//! The task that serves the network shares its `Host` here. The programs use it from their
//! own tasks, and sleep while they wait for something to happen.

use crate::{
    abi::Error,
    dns,
    lock::Mutex,
    net::{Host, Refusal},
    sched,
    tcp::{self, Connection},
    timer, web,
};
use alloc::{string::String, vec::Vec};
use core::{
    net::Ipv4Addr,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// How long the other end can take to accept a connection.
const OPEN_WAIT_MS: u64 = 15_000;

static NETWORK: Mutex<Network> = Mutex::new(Network {
    host: None,
    ports: Vec::new(),
});

struct Network {
    /// It is only there while the board is connected to the Wi-Fi network.
    host: Option<Host>,
    /// Identifier of each `Listener`, and its port. They are still there without a network, so
    /// that programs do not have to do anything when it comes back.
    ports: Vec<(u64, u16)>,
}

/// Makes the network available to the programs.
pub fn start(mut host: Host) {
    NETWORK.with(|network| {
        for &(id, port) in &network.ports {
            host.listen(id, port);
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
    let id = new_id();
    with_host(|host| host.search(id, name)).ok_or(Error::Unreachable)??;
    // The search has its own time limit.
    let result = wait(u64::MAX / 2, || {
        let result = with_host(|host| host.found(id));
        result.unwrap_or(Some(Err(dns::Error::Silent))).map(Ok)
    })?;
    result.map_err(|error| match error {
        dns::Error::NotFound => Error::NotFound,
        dns::Error::Refused(_) => Error::Refused,
        dns::Error::Silent => Error::Timeout,
    })
}

/// Port where a program accepts TCP connections, until it is dropped.
pub struct Listener {
    id: u64,
}

impl Drop for Listener {
    fn drop(&mut self) {
        NETWORK.with(|network| {
            network.ports.retain(|&(id, _)| id != self.id);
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
        NETWORK.with(|network| {
            if port == web::PORT || network.ports.iter().any(|&(_, used)| used == port) {
                return Err(Error::InUse);
            }
            let id = new_id();
            network.ports.push((id, port));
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
            is_taken.then_some(Ok(Socket { id }))
        })
    }
}

/// TCP connection of a program. When it is dropped, it ends once everything has been sent.
pub struct Socket {
    id: u64,
}

impl Drop for Socket {
    fn drop(&mut self) {
        with_host(|host| host.release(self.id));
    }
}

impl Socket {
    /// Waits until the other end accepts it.
    pub fn open(address: Ipv4Addr, port: u16) -> Result<Self, Error> {
        let socket = Self { id: new_id() };
        let now = timer::uptime_ms();
        with_host(|host| host.open(socket.id, (address, port), now))
            .ok_or(Error::Unreachable)??;
        wait(OPEN_WAIT_MS, || {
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

    /// Segments that have to be sent again because another one was lost.
    pub fn discarded(&self) -> u32 {
        let discarded =
            with_host(|host| host.owned(self.id).map(|connection| connection.discarded()));
        discarded.flatten().unwrap_or(0)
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
                let available = connection.received().len();
                if available > 0 || connection.is_finished() {
                    return Some(Ok(connection.read(available.min(size))));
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
