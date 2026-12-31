//! Wi-Fi network settings, which are written in a file on the microSD card.

use crate::{
    dns,
    net::{self, Config},
    ntp,
    zone::Zone,
};
use alloc::string::String;
use core::{fmt, net::Ipv4Addr};

pub const FILE: &str = "wifi.txt";

// Without `Debug`, so that the password does not end up on the screen by mistake.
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
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NotText => "it is not a UTF-8 text file",
            Error::Country => "\"country\" is missing: a two-letter code",
            Error::Ssid => "\"ssid\" is missing: from 1 to 32 bytes",
            Error::Password => "\"password\" is missing: from 8 to 63 characters",
            Error::Address => "\"address\" is not valid: it must be like 192.168.1.50/24",
            Error::Gateway => "\"gateway\" must be another address in the network of \"address\"",
            Error::NameServer => "\"dns\" must be an address like 192.168.1.1",
            Error::TimeServer => "\"ntp\" is not valid: it must be like pool.ntp.org",
            Error::Zone => "\"timezone\" is unknown: it must be like Europe/Madrid",
        })
    }
}

impl Settings {
    /// Parses the file: one setting per line, in the form `name=value`.
    pub fn parse(file: &[u8]) -> Result<Self, Error> {
        let text = str::from_utf8(file).map_err(|_| Error::NotText)?;
        // Some Windows editors put a mark at the beginning.
        let text = text.trim_start_matches('\u{FEFF}');
        // The password may contain "=" and "#": only the first "=" and the lines starting
        // with "#" count.
        let value = |key: &str| {
            text.lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .filter_map(|line| line.split_once('='))
                .find(|(name, _)| name.trim() == key)
                .map(|(_, value)| value.trim())
        };

        let country = value("country").ok_or(Error::Country)?;
        let country = <[u8; 2]>::try_from(country.as_bytes()).map_err(|_| Error::Country)?;
        if !country.iter().all(u8::is_ascii_alphabetic) {
            return Err(Error::Country);
        }
        let ssid = value("ssid").unwrap_or_default();
        if !(1..=32).contains(&ssid.len()) {
            return Err(Error::Ssid);
        }
        let password = value("password").unwrap_or_default();
        if !(8..=63).contains(&password.len()) {
            return Err(Error::Password);
        }
        // If they are left blank, it is as if they were not there.
        let optional = |key| value(key).filter(|value| !value.is_empty());
        let (gateway, name_server) = (optional("gateway"), optional("dns"));
        let address = match optional("address") {
            Some(ip) => Some(parse_address(ip, gateway, name_server)?),
            None if gateway.is_some() || name_server.is_some() => return Err(Error::Address),
            None => None,
        };
        let time_server = optional("ntp").unwrap_or(ntp::DEFAULT_SERVER);
        let is_valid = match time_server.parse() {
            Ok(address) => net::is_host(address),
            Err(_) => dns::is_name(time_server),
        };
        if !is_valid {
            return Err(Error::TimeServer);
        }
        let country = country.map(|letter| letter.to_ascii_uppercase());
        let zone = match optional("timezone") {
            Some(name) => Zone::find(name).ok_or(Error::Zone)?,
            None => Zone::of_country(country),
        };
        Ok(Self {
            country,
            ssid: ssid.into(),
            password: password.into(),
            address,
            time_server: time_server.into(),
            zone,
        })
    }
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
