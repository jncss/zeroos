//! Network: internet names and TCP connections. Nothing is encrypted: anyone on the way can
//! read it. For encrypted connections, see `tls`; for web pages, `http`; and to attend to many at once,
//! `server`.

use crate::{Error, Handle, abi, call};
use alloc::vec::Vec;
pub use core::net::Ipv4Addr;

/// How long `Connection::receive` waits, unless something else is chosen.
const DEFAULT_TIMEOUT_MS: u32 = 30_000;

/// Waits until the board is connected to the network, for `timeout_ms` at most. After it is
/// plugged in, it takes a while. Returns its address.
pub fn wait(timeout_ms: u32) -> Result<Ipv4Addr, Error> {
    call(abi::ADDRESS, [timeout_ms as usize, 0, 0, 0]).map(to_address)
}

/// Looks up the address of an internet name.
pub fn resolve(name: &str) -> Result<Ipv4Addr, Error> {
    call(abi::RESOLVE, [name.as_ptr() as usize, name.len(), 0, 0]).map(to_address)
}

fn to_address(number: usize) -> Ipv4Addr {
    Ipv4Addr::from_bits(number as u32)
}

/// Something that `wait_any` waits for.
#[derive(Clone, Copy)]
pub struct Watch(u32);

impl Watch {
    /// Somebody that wants to connect: `accept_within(0)` will return it.
    pub fn accept(listener: &Listener) -> Self {
        Self(listener.handle.0 as u32 | abi::CAN_RECEIVE)
    }

    /// Something that has arrived, or the end of the connection: `receive` will not wait.
    pub fn receive(connection: &Connection) -> Self {
        Self(connection.handle.0 as u32 | abi::CAN_RECEIVE)
    }

    /// Room to send more, or the end of the connection: `send_some` will do something.
    pub fn send(connection: &Connection) -> Self {
        Self(connection.handle.0 as u32 | abi::CAN_SEND)
    }

    /// Either of the last two.
    pub fn both(connection: &Connection) -> Self {
        Self(connection.handle.0 as u32 | abi::CAN_RECEIVE | abi::CAN_SEND)
    }
}

/// What can be done without waiting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ready {
    /// Or somebody to accept, if it is a port.
    pub receive: bool,
    pub send: bool,
}

/// Waits until something can be done with any of several connections and ports, for `timeout_ms` at
/// most. Returns what can be done with each one, in the same order. They can be 64 at most.
pub fn wait_any(watches: &[Watch], timeout_ms: u32) -> Result<Vec<Ready>, Error> {
    let mut list: Vec<u32> = watches.iter().map(|watch| watch.0).collect();
    let (address, size) = (list.as_mut_ptr() as usize, list.len());
    call(abi::WAIT_ANY, [address, size, timeout_ms as usize, 0])?;
    let ready = list.iter().map(|item| Ready {
        receive: item & abi::CAN_RECEIVE != 0,
        send: item & abi::CAN_SEND != 0,
    });
    Ok(ready.collect())
}

/// Port where others can open connections to the board, until it is dropped. If the network is
/// lost, it goes on when it comes back.
pub struct Listener {
    handle: Handle,
}

impl Listener {
    /// `port` must be less than 49152. The one in `admin.port`, which is normally 88, is that of the
    /// kernel.
    pub fn open(port: u16) -> Result<Self, Error> {
        let number = call(abi::LISTEN, [port.into(), 0, 0, 0])?;
        Ok(Self {
            handle: Handle(number),
        })
    }

    /// Waits until somebody connects.
    pub fn accept(&self) -> Result<Connection, Error> {
        loop {
            if let Some(connection) = self.accept_within(u32::MAX)? {
                return Ok(connection);
            }
        }
    }

    /// Waits until somebody connects, for `timeout_ms` at most.
    pub fn accept_within(&self, timeout_ms: u32) -> Result<Option<Connection>, Error> {
        match call(abi::ACCEPT, [self.handle.0, timeout_ms as usize, 0, 0]) {
            Ok(number) => Ok(Some(Connection::new(number))),
            Err(Error::Timeout) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Another name for the board on the local network, such as `lamp.local`, until it is dropped. If another
/// device has it, the board waits for it to be free, and says so in its messages.
pub struct Name {
    _handle: Handle,
}

impl Name {
    /// The error is `Error::InUse` if another program has asked for it.
    pub fn open(name: &str) -> Result<Self, Error> {
        let number = call(abi::ADD_NAME, [name.as_ptr() as usize, name.len(), 0, 0])?;
        Ok(Self {
            _handle: Handle(number),
        })
    }
}

/// TCP connection. When it is dropped, it ends once everything has been sent.
pub struct Connection {
    handle: Handle,
    /// How long `receive` waits before failing with `Error::Timeout`. With 0 it does not wait.
    pub timeout_ms: u32,
}

impl Connection {
    /// Connects to a server, given its name or its address.
    pub fn open(server: &str, port: u16) -> Result<Self, Error> {
        let address = resolve(server)?.to_bits() as usize;
        call(abi::CONNECT, [address, port.into(), 0, 0]).map(Self::new)
    }

    /// The same, without waiting for the other end to accept it: `Watch::send` tells when it has answered.
    /// Then `send_some` fails with `Error::Refused` if it did not want the connection, or with `Error::Lost`
    /// if it did not say anything for a long time. Until then, it sends nothing.
    pub fn start(server: Ipv4Addr, port: u16) -> Result<Self, Error> {
        let address = server.to_bits() as usize;
        call(abi::CONNECT, [address, port.into(), 1, 0]).map(Self::new)
    }

    fn new(number: usize) -> Self {
        Self {
            handle: Handle(number),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }

    /// Address and port of the other end.
    pub fn remote(&self) -> Result<(Ipv4Addr, u16), Error> {
        let number = call(abi::REMOTE, [self.handle.0, 0, 0, 0])?;
        Ok((to_address(number), (number >> 32) as u16))
    }

    /// Sends all of `data`. It does not wait until it arrives, but it does if there is a lot and the
    /// other end is slow.
    pub fn send(&mut self, mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            let arguments = [self.handle.0, data.as_ptr() as usize, data.len(), 0];
            data = &data[call(abi::SEND, arguments)?..];
        }
        Ok(())
    }

    /// Sends as much of `data` as possible without waiting, and returns how many bytes: 0 if the other
    /// end still has to take what was sent before.
    pub fn send_some(&mut self, data: &[u8]) -> Result<usize, Error> {
        if data.is_empty() || !wait_any(&[Watch::send(self)], 0)?[0].send {
            return Ok(0);
        }
        let arguments = [self.handle.0, data.as_ptr() as usize, data.len(), 0];
        call(abi::SEND, arguments)
    }

    /// Waits until something arrives. Returns how many bytes, which may be fewer than those
    /// that fit in `buffer`: 0 means that the other end will not send anything else.
    pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let address = buffer.as_mut_ptr() as usize;
        let timeout = self.timeout_ms as usize;
        call(
            abi::RECEIVE,
            [self.handle.0, address, buffer.len(), timeout],
        )
    }

    /// Receives everything until the other end finishes.
    pub fn receive_to_end(&mut self) -> Result<Vec<u8>, Error> {
        const CHUNK: usize = 8 << 10;
        let mut data = Vec::new();
        loop {
            let done = data.len();
            data.try_reserve(CHUNK).map_err(|_| Error::NoMemory)?;
            data.resize(done + CHUNK, 0);
            let count = self.receive(&mut data[done..])?;
            data.truncate(done + count);
            if count == 0 {
                return Ok(data);
            }
        }
    }
}
