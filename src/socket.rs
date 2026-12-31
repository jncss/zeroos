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
    tcp::Connection,
    timer,
};
use alloc::{string::String, vec::Vec};
use core::{
    net::Ipv4Addr,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// How long the other end can take to accept a connection.
const OPEN_WAIT_MS: u64 = 15_000;

/// It is only there while the board is connected to the Wi-Fi network.
static HOST: Mutex<Option<Host>> = Mutex::new(None);

/// Makes the network available to the programs.
pub fn start(host: Host) {
    HOST.with(|shared| *shared = Some(host));
}

/// The network is lost, with all the connections.
pub fn stop() {
    HOST.with(|shared| *shared = None);
}

/// Runs `f`, which must be short, unless there is no network.
pub fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|shared| shared.as_mut().map(f))
}

/// Number that has never been used for a search or a connection.
fn new_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Relaxed)
}

/// Sleeps until `check` returns something, for `limit_ms` at most.
fn wait<R>(limit_ms: u64, mut check: impl FnMut() -> Option<Result<R, Error>>) -> Result<R, Error> {
    let deadline = timer::uptime_ms() + limit_ms;
    loop {
        if let Some(result) = check() {
            return result;
        }
        if timer::uptime_ms() >= deadline {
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

    /// Waits until at least a part of `data` can be queued. Returns how much.
    pub fn send(&self, data: &[u8]) -> Result<usize, Error> {
        // If the other end stops answering, the connection ends by itself.
        wait(u64::MAX / 2, || {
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
        let result = with_host(|host| host.requested(self.id).map(f)).flatten();
        result.unwrap_or(Some(Err(Error::Lost)))
    }
}
