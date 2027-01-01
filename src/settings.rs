//! Settings of the board, which are written in a file on the microSD card.

mod lines;

use crate::{
    dns, mdns,
    net::{self, Config},
    ntp, tcp,
    update::DEFAULT_PORT,
    zone::Zone,
};
use alloc::{format, string::String, vec::Vec};
use core::{fmt, net::Ipv4Addr};
use lines::{find, is_comment, lines};

pub const FILE: &str = "settings.txt";
/// Name it had before: a card may still have one, with the password.
pub const OLD_FILE: &str = "wifi.txt";
/// Where it is easily left by mistake, because the example is there.
pub const MISPLACED_FILE: &str = "system/settings.txt";

/// Names of all the settings.
const NAMES: [&str; 23] = [
    "wifi.country",
    "wifi.ssid",
    "wifi.password",
    "wifi.ssid2",
    "wifi.password2",
    "net.hostname",
    "net.address",
    "net.gateway",
    "net.dns",
    "time.ntp",
    "time.zone",
    "programs.startup",
    "programs.network",
    "programs.time",
    "programs.delay",
    "programs.no-network",
    "programs.no-pins",
    "programs.no-files",
    "update.key",
    "admin.port",
    "admin.user",
    "admin.password",
    "serial.colors",
];

/// A Wi-Fi network that the board can use.
// Without `Debug`, so that the password does not end up on the screen by mistake.
pub struct Login {
    pub ssid: String,
    pub password: String,
}

/// Settings of the network and the time.
pub struct Settings {
    /// Two-letter code, such as ES. It determines the channels and power allowed.
    pub country: [u8; 2],
    /// The first network and, if there is one, the second, for when the first one fails.
    pub logins: Vec<Login>,
    /// Name of the board on the network, without `mdns::DOMAIN`.
    pub hostname: String,
    /// Fixed address in the first network. If there is none, the router is asked for one.
    pub address: Option<Config>,
    /// Name or address of the server that is asked for the time.
    pub time_server: String,
    /// That of the country, if no other one is chosen.
    pub zone: Zone,
}

/// Who can manage the board over the network.
// Without `Debug`, for the same reason.
pub struct Access {
    pub port: u16,
    /// For the administration page. Without it, there is no page.
    pub account: Option<Account>,
    /// Shared with the computer that updates the board. Without it, it cannot be updated from there.
    pub update_key: Option<String>,
}

pub struct Account {
    pub user: String,
    pub password: String,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    NotText,
    Country,
    Ssid,
    Password,
    SecondSsid,
    SecondPassword,
    HostName,
    Address,
    Gateway,
    NameServer,
    TimeServer,
    Zone,
    SerialColors,
    Delay,
    UpdateKey,
    AdminPort,
    AdminUser,
    AdminPassword,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NotText => "it is not a UTF-8 text file",
            Error::Country => "\"wifi.country\" is missing: a two-letter code",
            Error::Ssid => "\"wifi.ssid\" is missing: from 1 to 32 bytes",
            Error::Password => "\"wifi.password\" is missing: from 8 to 63 characters",
            Error::SecondSsid => "\"wifi.ssid2\" must be from 1 to 32 bytes",
            Error::SecondPassword => "\"wifi.password2\" must be from 8 to 63 characters",
            Error::HostName => {
                "\"net.hostname\" must be up to 63 letters without accents, numbers and hyphens"
            }
            Error::Address => "\"net.address\" is not valid: it must be like 192.168.1.50/24",
            Error::Gateway => {
                "\"net.gateway\" must be another address in the network of \"net.address\""
            }
            Error::NameServer => "\"net.dns\" must be an address like 192.168.1.1",
            Error::TimeServer => "\"time.ntp\" is not valid: it must be like pool.ntp.org",
            Error::Zone => "\"time.zone\" is unknown: it must be like Europe/Madrid",
            Error::SerialColors => "\"serial.colors\" must be yes or no",
            Error::Delay => {
                "\"programs.delay\" must be like web:5,client:30, with up to 3600 seconds"
            }
            Error::UpdateKey => "\"update.key\" must be from 16 to 64 characters",
            Error::AdminPort => "\"admin.port\" must be a number from 1 to 49151",
            Error::AdminUser => "\"admin.user\" must be from 1 to 32 characters",
            Error::AdminPassword => "\"admin.password\" must be from 8 to 64 characters",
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
        // If they are left blank, it is as if they were not there.
        let optional = |key| value(key).filter(|value| !value.is_empty());
        let login = |ssid, password, wrong_ssid, wrong_password| {
            let ssid = optional(ssid).filter(|ssid| ssid.len() <= 32);
            let password = optional(password).filter(|text| (8..=63).contains(&text.len()));
            Ok(Login {
                ssid: ssid.ok_or(wrong_ssid)?.into(),
                password: password.ok_or(wrong_password)?.into(),
            })
        };
        let mut logins = Vec::new();
        logins.push(login(
            "wifi.ssid",
            "wifi.password",
            Error::Ssid,
            Error::Password,
        )?);
        let (ssid, password) = ("wifi.ssid2", "wifi.password2");
        if optional(ssid).or(optional(password)).is_some() {
            let (wrong_ssid, wrong_password) = (Error::SecondSsid, Error::SecondPassword);
            logins.push(login(ssid, password, wrong_ssid, wrong_password)?);
        }
        // It can also be written as it is used.
        let hostname = optional("net.hostname").unwrap_or(mdns::DEFAULT_NAME);
        let hostname = hostname.strip_suffix(mdns::DOMAIN).unwrap_or(hostname);
        if !mdns::is_name(hostname) {
            return Err(Error::HostName);
        }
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
        access(file)?;
        Ok(Self {
            country,
            logins,
            hostname: hostname.into(),
            address,
            time_server: time_server.into(),
            zone,
        })
    }
}

/// Whether what goes out through the serial port has colours, for the terminals that can show them.
pub fn serial_colors(file: &[u8]) -> Result<bool, Error> {
    let text = str::from_utf8(file).map_err(|_| Error::NotText)?;
    match find(text, "serial.colors").unwrap_or_default() {
        value if value.eq_ignore_ascii_case("yes") => Ok(true),
        value if value.is_empty() || value.eq_ignore_ascii_case("no") => Ok(false),
        _ => Err(Error::SerialColors),
    }
}

/// Programs that must be started, in order, separated by commas. Returns `None` if they are not
/// chosen: then it must be all of them.
pub fn startup(file: &[u8]) -> Option<impl Iterator<Item = &str>> {
    names(file, "programs.startup")
}

/// What a program that starts with the board waits for.
#[derive(Clone, Copy)]
pub struct Needs {
    pub network: bool,
    pub time: bool,
    /// Seconds since the previous program has started.
    pub delay: u32,
}

pub fn needs(file: &[u8], program: &str) -> Needs {
    let has = |key| {
        let mut names = names(file, key).into_iter().flatten();
        names.any(|name| name.eq_ignore_ascii_case(program))
    };
    Needs {
        network: has("programs.network"),
        time: has("programs.time"),
        delay: delays(file)
            .flatten()
            .find(|(name, _)| name.eq_ignore_ascii_case(program))
            .map_or(0, |(_, seconds)| seconds),
    }
}

/// What a program can use, besides its own files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Permissions {
    pub network: bool,
    /// Also what is connected to them.
    pub pins: bool,
    /// The rest of the card, except what is private. Without it, it cannot start other programs of the
    /// card either.
    pub files: bool,
}

impl Permissions {
    pub const ALL: Self = Self {
        network: true,
        pins: true,
        files: true,
    };

    /// Only what both have.
    pub fn and(self, other: Self) -> Self {
        Self {
            network: self.network && other.network,
            pins: self.pins && other.pins,
            files: self.files && other.files,
        }
    }
}

/// Everything that the settings do not take away from a program.
pub fn permissions(file: &[u8], program: &str) -> Permissions {
    // A strange character in any other line must not give it everything.
    let text = String::from_utf8_lossy(file);
    let can = |key| {
        let mut names = names(text.as_bytes(), key).into_iter().flatten();
        !names.any(|name| name.eq_ignore_ascii_case(program))
    };
    let [network, pins, files] = LIMITS.map(can);
    Permissions {
        network,
        pins,
        files,
    }
}

const LIMITS: [&str; 3] = [
    "programs.no-network",
    "programs.no-pins",
    "programs.no-files",
];

/// Names of the programs that cannot use something. They may be repeated.
pub fn limited(file: &[u8]) -> impl Iterator<Item = &str> {
    LIMITS
        .into_iter()
        .filter_map(|key| names(file, key))
        .flatten()
}

/// Whether all the delays are well written. Those that are not do not count.
pub fn check_delays(file: &[u8]) -> Result<(), Error> {
    match delays(file).all(|delay| delay.is_some()) {
        true => Ok(()),
        false => Err(Error::Delay),
    }
}

/// Programs with a delay, and its seconds, written as `web:5`.
fn delays(file: &[u8]) -> impl Iterator<Item = Option<(&str, u32)>> {
    const MAX_SECONDS: u32 = 3600;
    names(file, "programs.delay")
        .into_iter()
        .flatten()
        .map(|item| {
            let (name, seconds) = item.split_once(':')?;
            let seconds = seconds.trim().parse().ok()?;
            (seconds <= MAX_SECONDS).then_some((name.trim(), seconds))
        })
}

/// The file when a program has another name or, without `new_name`, when it is not there any more.
/// Returns `None` if the file does not name it.
pub fn rename_program(file: &[u8], name: &str, new_name: Option<&str>) -> Option<String> {
    const WITH_PROGRAMS: [&str; 7] = [
        "programs.startup",
        "programs.network",
        "programs.time",
        "programs.delay",
        "programs.no-network",
        "programs.no-pins",
        "programs.no-files",
    ];
    // Some of them have something else after the name: see `delays`.
    let split = |item: &str| {
        let item = item.trim();
        let end = item.find(':').unwrap_or(item.len());
        (String::from(item[..end].trim()), String::from(&item[end..]))
    };
    let mut has_changed = false;
    let mut new_file = String::new();
    for line in str::from_utf8(file).ok()?.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        let setting = content.split_once('=').filter(|(key, _)| {
            let key = key.trim_start_matches('\u{FEFF}').trim();
            WITH_PROGRAMS.contains(&key)
        });
        let Some((key, value)) = setting else {
            new_file += line;
            continue;
        };
        let mut items: Vec<_> = value.split(',').map(split).collect();
        let is_in = |name: &str| {
            items
                .iter()
                .any(|(other, _)| other.eq_ignore_ascii_case(name))
        };
        if !is_in(name) {
            new_file += line;
            continue;
        }
        // It may have taken the place of another one.
        let new_name = new_name.filter(|new_name| !is_in(new_name));
        match new_name {
            Some(new_name) => {
                for (other, _) in &mut items {
                    if other.eq_ignore_ascii_case(name) {
                        *other = new_name.into();
                    }
                }
            }
            None => items.retain(|(other, _)| !other.eq_ignore_ascii_case(name)),
        }
        let items: Vec<_> = items.into_iter().map(|(name, rest)| name + &rest).collect();
        new_file += &format!("{key}={}{}", items.join(","), &line[content.len()..]);
        has_changed = true;
    }
    has_changed.then_some(new_file)
}

fn names<'a>(file: &'a [u8], key: &str) -> Option<impl Iterator<Item = &'a str> + use<'a>> {
    let names = find(str::from_utf8(file).ok()?, key)?.split(',');
    Some(names.map(str::trim).filter(|name| !name.is_empty()))
}

/// Who can manage the board. It does not depend on whether the rest is correct.
pub fn access(file: &[u8]) -> Result<Access, Error> {
    let text = str::from_utf8(file).map_err(|_| Error::NotText)?;
    let optional = |key| find(text, key).filter(|value| !value.is_empty());
    let port = match optional("admin.port") {
        Some(port) => port.parse().map_err(|_| Error::AdminPort)?,
        None => DEFAULT_PORT,
    };
    if !(1..tcp::FIRST_FREE_PORT).contains(&port) {
        return Err(Error::AdminPort);
    }
    let account = match (optional("admin.user"), optional("admin.password")) {
        (None, None) => None,
        (None, _) => return Err(Error::AdminUser),
        (_, None) => return Err(Error::AdminPassword),
        (Some(user), Some(password)) => Some((user, password)),
    };
    if let Some((user, password)) = account {
        if user.chars().count() > 32 {
            return Err(Error::AdminUser);
        }
        if !(8..=64).contains(&password.chars().count()) {
            return Err(Error::AdminPassword);
        }
    }
    let update_key = optional("update.key");
    if update_key.is_some_and(|key| !(16..=64).contains(&key.len())) {
        return Err(Error::UpdateKey);
    }
    Ok(Access {
        port,
        account: account.map(|(user, password)| Account {
            user: user.into(),
            password: password.into(),
        }),
        update_key: update_key.map(String::from),
    })
}

/// Whether the board can use a file, and every line of it. Otherwise, returns the reason.
pub fn check(file: &[u8]) -> Result<(), String> {
    Settings::parse(file)
        .and_then(|_| check_delays(file))
        .and_then(|()| serial_colors(file).map(|_| ()))
        .map_err(|error| format!("{error}"))?;
    let unknown = unknown_lines(file);
    match unknown.is_empty() {
        true => Ok(()),
        false => Err(format!("these lines are not settings: {unknown:?}")),
    }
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
