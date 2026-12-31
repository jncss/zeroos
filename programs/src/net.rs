//! Network: internet names and TCP connections. Nothing is encrypted: anyone on the way can
//! read it.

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

/// TCP connection. When it is dropped, it ends once everything has been sent.
pub struct Connection {
    handle: Handle,
    /// How long `receive` waits before failing with `Error::Timeout`.
    pub timeout_ms: u32,
}

impl Connection {
    /// Connects to a server, given its name or its address.
    pub fn open(server: &str, port: u16) -> Result<Self, Error> {
        let address = resolve(server)?.to_bits() as usize;
        let number = call(abi::CONNECT, [address, port.into(), 0, 0])?;
        Ok(Self {
            handle: Handle(number),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        })
    }

    /// Sends all of `data`. It does not wait until it arrives.
    pub fn send(&mut self, mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            let arguments = [self.handle.0, data.as_ptr() as usize, data.len(), 0];
            data = &data[call(abi::SEND, arguments)?..];
        }
        Ok(())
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
