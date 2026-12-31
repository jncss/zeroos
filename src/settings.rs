//! Settings of the board, which are written in a file on the microSD card.

mod lines;

use crate::{
    dns,
    net::{self, Config},
    ntp,
    zone::Zone,
};
use alloc::{format, string::String, vec::Vec};
use core::{fmt, net::Ipv4Addr};
use lines::{find, is_comment, lines};

pub const FILE: &str = "settings.txt";
/// Name it had before.
pub const OLD_FILE: &str = "wifi.txt";
/// Where it is easily left by mistake, because the example is there.
pub const MISPLACED_FILE: &str = "system/settings.txt";

/// Names of all the settings.
const NAMES: [&str; 10] = [
    "wifi.country",
    "wifi.ssid",
    "wifi.password",
    "net.address",
    "net.gateway",
    "net.dns",
    "time.ntp",
    "time.zone",
    "programs.startup",
    "update.key",
];

/// Settings of the network, the time and the updates.
// Without `Debug`, so that the password and the key do not end up on the screen by mistake.
pub struct Settings {
    /// Two-letter code, such as ES. It determines the channels and power allowed.
    pub country: [u8; 2],
    pub ssid: String,
    pub password: String,
    /// Fixed address. If there is none, the router is asked for one.
    pub address: Option<Config>,
    /// Name or address of the server that is asked for the time.
    pub time_server: String,
    /// That of the country, if no other one is chosen.
    pub zone: Zone,
    /// Shared with the computer that updates the board. Without it, it cannot be updated.
    pub update_key: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    NotText,
    Country,
    Ssid,
    Password,
    Address,
    Gateway,
    NameServer,
    TimeServer,
    Zone,
    UpdateKey,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NotText => "it is not a UTF-8 text file",
            Error::Country => "\"wifi.country\" is missing: a two-letter code",
            Error::Ssid => "\"wifi.ssid\" is missing: from 1 to 32 bytes",
            Error::Password => "\"wifi.password\" is missing: from 8 to 63 characters",
            Error::Address => "\"net.address\" is not valid: it must be like 192.168.1.50/24",
            Error::Gateway => {
                "\"net.gateway\" must be another address in the network of \"net.address\""
            }
            Error::NameServer => "\"net.dns\" must be an address like 192.168.1.1",
            Error::TimeServer => "\"time.ntp\" is not valid: it must be like pool.ntp.org",
            Error::Zone => "\"time.zone\" is unknown: it must be like Europe/Madrid",
            Error::UpdateKey => "\"update.key\" must be from 16 to 64 characters",
        })
    }
}

impl Settings {
    /// Parses the file: one setting per line, in the form `name=value`.
    pub fn parse(file: &[u8]) -> Result<Self, Error> {
        let text = str::from_utf8(file).map_err(|_| Error::NotText)?;
        let value = |key| find(text, key);

        let country = value("wifi.country").ok_or(Error::Country)?;
        let country = <[u8; 2]>::try_from(country.as_bytes()).map_err(|_| Error::Country)?;
        if !country.iter().all(u8::is_ascii_alphabetic) {
            return Err(Error::Country);
        }
        let ssid = value("wifi.ssid").unwrap_or_default();
        if !(1..=32).contains(&ssid.len()) {
            return Err(Error::Ssid);
        }
        let password = value("wifi.password").unwrap_or_default();
        if !(8..=63).contains(&password.len()) {
            return Err(Error::Password);
        }
        // If they are left blank, it is as if they were not there.
        let optional = |key| value(key).filter(|value| !value.is_empty());
        let (gateway, name_server) = (optional("net.gateway"), optional("net.dns"));
        let address = match optional("net.address") {
            Some(ip) => Some(parse_address(ip, gateway, name_server)?),
            None if gateway.is_some() || name_server.is_some() => return Err(Error::Address),
            None => None,
        };
        let time_server = optional("time.ntp").unwrap_or(ntp::DEFAULT_SERVER);
        let is_valid = match time_server.parse() {
            Ok(address) => net::is_host(address),
            Err(_) => dns::is_name(time_server),
        };
        if !is_valid {
            return Err(Error::TimeServer);
        }
        let country = country.map(|letter| letter.to_ascii_uppercase());
        let zone = match optional("time.zone") {
            Some(name) => Zone::find(name).ok_or(Error::Zone)?,
            None => Zone::of_country(country),
        };
        let update_key = optional("update.key");
        if update_key.is_some_and(|key| !(16..=64).contains(&key.len())) {
            return Err(Error::UpdateKey);
        }
        Ok(Self {
            country,
            ssid: ssid.into(),
            password: password.into(),
            address,
            time_server: time_server.into(),
            zone,
            update_key: update_key.map(String::from),
        })
    }
}

/// Programs that must be started, separated by commas. Returns `None` if they are not
/// chosen: then it must be all of them.
pub fn startup(file: &[u8]) -> Option<impl Iterator<Item = &str>> {
    let names = find(str::from_utf8(file).ok()?, "programs.startup")?.split(',');
    Some(names.map(str::trim).filter(|name| !name.is_empty()))
}

/// Tells which settings are different in another file, one per line, without their values.
pub fn changes(old: &[u8], new: &[u8]) -> String {
    let [old, new] = [old, new].map(|file| str::from_utf8(file).unwrap_or_default());
    let changes = NAMES.iter().filter_map(|name| {
        let change = match (find(old, name), find(new, name)) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (old, new) if old != new => "changed",
            _ => return None,
        };
        Some(format!("{name}: {change}\n"))
    });
    changes.collect()
}

/// Numbers of the lines that are not a setting nor a comment. The text is not returned,
/// because it may be a password.
pub fn unknown_lines(file: &[u8]) -> Vec<usize> {
    let numbered = lines(str::from_utf8(file).unwrap_or_default()).zip(1..);
    let unknown = numbered.filter(|(line, _)| {
        let name = line.split_once('=').map(|(name, _)| name.trim());
        !is_comment(line)
            && !line.trim().is_empty()
            && !name.is_some_and(|name| NAMES.contains(&name))
    });
    unknown.map(|(_, number)| number).collect()
}

/// Parses an address such as `192.168.1.50/24`, and those of the gateway and the name
/// server.
fn parse_address(
    ip: &str,
    gateway: Option<&str>,
    name_server: Option<&str>,
) -> Result<Config, Error> {
    /// That of almost every home network.
    const DEFAULT_PREFIX: u32 = 24;
    let (address, prefix) = match ip.split_once('/') {
        Some((address, prefix)) => (address, prefix.trim().parse().ok()),
        None => (ip, Some(DEFAULT_PREFIX)),
    };
    let address: Ipv4Addr = address.trim().parse().map_err(|_| Error::Address)?;
    let prefix = prefix
        .filter(|prefix| (1..=30).contains(prefix))
        .ok_or(Error::Address)?;

    // The first address is that of the network itself and the last one, that of everyone.
    let hosts = u32::MAX >> prefix;
    let is_usable = |address: Ipv4Addr| {
        let number = address.to_bits() & hosts;
        net::is_host(address) && number != 0 && number != hosts
    };
    if !is_usable(address) {
        return Err(Error::Address);
    }
    let gateway: Option<Ipv4Addr> = match gateway {
        Some(gateway) => Some(gateway.parse().map_err(|_| Error::Gateway)?),
        None => None,
    };
    if let Some(gateway) = gateway {
        let is_near = gateway.to_bits() & !hosts == address.to_bits() & !hosts;
        if !is_usable(gateway) || !is_near || gateway == address {
            return Err(Error::Gateway);
        }
    }
    let name_server = match name_server {
        Some(server) => {
            let server = server.parse().ok().filter(|&server| net::is_host(server));
            Some(server.ok_or(Error::NameServer)?)
        }
        None => None,
    };
    Ok(Config {
        address,
        prefix,
        gateway,
        name_server,
    })
}
