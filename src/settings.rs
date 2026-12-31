//! Settings of the board, which are written in a file on the microSD card.

use crate::{
    dns,
    net::{self, Config},
    ntp,
    zone::Zone,
};
use alloc::{string::String, vec::Vec};
use core::{fmt, net::Ipv4Addr};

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
    "update.test",
];

/// What the kernel on trial must do in a test.
#[derive(Clone, Copy, PartialEq)]
pub enum TrialTest {
    /// Work normally until its time is over.
    Wait,
    /// Stop, so that the watchdog has to act.
    Hang,
    /// Be a copy of the usual one, written by the board itself, and take its place.
    Copy,
}

/// Settings of the network and the time.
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

/// Programs that must be started, separated by commas. Returns `None` if they are not
/// chosen: then it must be all of them.
pub fn startup(file: &[u8]) -> Option<impl Iterator<Item = &str>> {
    let names = find(str::from_utf8(file).ok()?, "programs.startup")?.split(',');
    Some(names.map(str::trim).filter(|name| !name.is_empty()))
}

/// Test of the kernel on trial, if there is one: `Err` if it is not a known one.
pub fn trial_test(file: &[u8]) -> Result<Option<TrialTest>, ()> {
    let text = str::from_utf8(file).unwrap_or_default();
    match find(text, "update.test") {
        None | Some("") => Ok(None),
        Some("wait") => Ok(Some(TrialTest::Wait)),
        Some("hang") => Ok(Some(TrialTest::Hang)),
        Some("copy") => Ok(Some(TrialTest::Copy)),
        Some(_) => Err(()),
    }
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

fn lines(text: &str) -> impl Iterator<Item = &str> {
    // Some Windows editors put a mark at the beginning.
    text.trim_start_matches('\u{FEFF}').lines()
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// Value of a setting.
fn find<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    // The password may contain "=" and "#": only the first "=" and the lines starting with
    // "#" count.
    lines(text)
        .filter(|line| !is_comment(line))
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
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
