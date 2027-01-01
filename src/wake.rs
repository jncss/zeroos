//! Turning on the computers of the local network. Those of `computers.txt`, on the microSD card, can be
//! called by their name. Each line has the MAC address, the IP address or `-`, and the name:
//!
//! ```text
//! a8:a1:59:00:00:01  192.168.1.20  Office
//! ```

use crate::{abi::Error, fat, programs, sched, socket};
use alloc::{format, string::String};

const FILE: &str = "computers.txt";

/// Finds the MAC address of a computer.
pub fn find(name: &str) -> Result<[u8; 6], String> {
    let file = match fat::read(FILE) {
        Ok(file) => String::from_utf8_lossy(&file).into_owned(),
        Err(fat::Error::NotFound) => String::new(),
        Err(error) => return Err(format!("{FILE}: {error}")),
    };
    let lines = file.trim_start_matches('\u{feff}').lines();
    let mut computers = lines.filter_map(|line| {
        let (mac, rest) = line.trim().split_once(char::is_whitespace)?;
        let (_, name) = rest.trim_start().split_once(char::is_whitespace)?;
        Some((parse_mac(mac)?, name.trim_start()))
    });
    let found = computers.find(|(_, other)| programs::is_same(other, name));
    let (mac, _) = found.ok_or_else(|| format!("it is not in {FILE}"))?;
    Ok(mac)
}

/// The address of a single device, such as `a8:a1:59:00:00:01`, with any of the usual separators.
pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let mut digits = text
        .chars()
        .filter(|letter| !matches!(letter, ':' | '-' | '.'));
    let mut mac = [0; 6];
    for byte in &mut mac {
        let mut digit = || digits.next()?.to_digit(16);
        *byte = (digit()? << 4 | digit()?) as u8;
    }
    (digits.next().is_none() && mac != [0; 6] && mac[0] & 1 == 0).then_some(mac)
}

/// Turns on a computer. There is no answer, and so it cannot be known whether it has heard it.
pub fn turn_on(mac: [u8; 6]) -> Result<(), Error> {
    /// In case one gets lost.
    const COPIES: usize = 3;
    const PAUSE_MS: u64 = 100;
    for copy in 0..COPIES {
        if copy > 0 {
            sched::sleep_ms(PAUSE_MS);
        }
        socket::with_host(|host| host.wake(mac)).ok_or(Error::Unreachable)??;
    }
    Ok(())
}
