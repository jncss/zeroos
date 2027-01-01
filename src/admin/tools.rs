//! What the "Network" section of the page can ask for: pings, names, connections and who there is.

use super::{
    api::{address as mac_text, text},
    json::{self, Object},
};
use crate::{
    abi::Error,
    dns::{self, Answer, Question},
    mdns,
    net::{self, NEIGHBOR_MS},
    probe::{self, Outcome},
    programs,
    socket::{self, Socket},
    tcp, timer, wake,
};
use alloc::{format, string::String, vec::Vec};
use core::net::Ipv4Addr;

/// How long it waits for the answer to a ping.
const PING_WAIT_MS: u64 = 2_000;
/// The same for a connection. What gets lost is sent again after a second, and then after two.
const CONNECT_WAIT_MS: u64 = 4_000;

/// `next` gives the parameters.
pub fn run<'a>(action: &str, mut next: impl FnMut() -> &'a str) -> Result<String, String> {
    match action {
        "net-resolve" => {
            let address = resolve(next())?;
            Ok(Object::new().text("address", &text(address)).end())
        }
        "net-ping" => ping(next(), next(), next()),
        "net-connect" => connect(next(), next()),
        "net-lookup" => look_up(next(), next(), next()),
        "net-name" => {
            let name = name_of(parse(next())?).unwrap_or_default();
            Ok(Object::new().text("name", &name).end())
        }
        "net-wake" => wake(next()),
        "net-connections" => Ok(connections()),
        "net-neighbors" => neighbors(),
        "net-devices" => devices(next() == "scan"),
        "net-services" => services(next() == "scan"),
        _ => Err("the kernel does not know how to do it".into()),
    }
}

fn parse<T: core::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse().map_err(|_| "the request is not valid".into())
}

/// Address of a name, which can also be that of another device of the local network, or an address.
fn resolve(name: &str) -> Result<Ipv4Addr, String> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let is_own = socket::with_host(|host| host.is_own_name(name)) == Some(true);
    if !is_own && is_local(name) && dns::is_name(name) {
        let answer = ask(name.into(), dns::KIND_ADDRESS, (mdns::GROUP, mdns::PORT))?;
        return answer.address().map_err(|error| explain(error, true));
    }
    socket::resolve(name.into()).map_err(|error| match error {
        Error::Invalid => "it is neither a name nor an IPv4 address".into(),
        Error::NotFound => "the name does not exist, or has no IPv4 address".into(),
        Error::Timeout => explain(dns::Error::Silent, false),
        error => text(error),
    })
}

fn is_local(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(mdns::DOMAIN)
}

fn explain(error: dns::Error, is_local: bool) -> String {
    match error {
        dns::Error::Silent if is_local => "no device says that it has that name".into(),
        dns::Error::NotFound => "the name does not exist".into(),
        dns::Error::Refused(code) => format!("the name server cannot answer (code {code})"),
        dns::Error::Silent => "the name server does not answer".into(),
    }
}

fn ask(name: String, kind: u16, server: (Ipv4Addr, u16)) -> Result<Answer, String> {
    let question = Question { name, kind, server };
    let answer = socket::ask(question).map_err(text)?;
    answer.map_err(|error| explain(error, server.1 == mdns::PORT))
}

fn ping(address: &str, hops: &str, size: &str) -> Result<String, String> {
    let (address, hops, size): (_, _, usize) = (parse(address)?, parse(hops)?, parse(size)?);
    if hops == 0 || size > probe::MAX_SIZE {
        return Err(format!("the size can be up to {} bytes", probe::MAX_SIZE));
    }
    let echo = match socket::ping(address, hops, size, PING_WAIT_MS) {
        Ok(echo) => echo,
        Err(Error::Timeout) => return Ok(Object::new().text("outcome", "silence").end()),
        Err(error) => return Err(text(error)),
    };
    let (outcome, reason) = match echo.outcome {
        Outcome::Reply => ("reply", ""),
        Outcome::Expired => ("expired", ""),
        Outcome::Unreachable(reason) => ("unreachable", reason),
    };
    Ok(Object::new()
        .text("outcome", outcome)
        .text("reason", reason)
        .text("source", &text(echo.source))
        .number("time", echo.time)
        .number("hops", echo.hops)
        .end())
}

/// Whether somebody accepts connections on a port. It is closed at once.
fn connect(address: &str, port: &str) -> Result<String, String> {
    let (address, port) = (parse(address)?, parse(port)?);
    let start = timer::uptime_ms();
    let outcome = match Socket::open_within(address, port, CONNECT_WAIT_MS) {
        Ok(_) => "open",
        Err(Error::Refused) => "closed",
        Err(Error::Timeout) => "silence",
        Err(error) => return Err(text(error)),
    };
    Ok(Object::new()
        .text("outcome", outcome)
        .number("time", timer::uptime_ms() - start)
        .end())
}

fn wake(mac: &str) -> Result<String, String> {
    let mac = wake::parse_mac(mac).ok_or("the MAC address is not valid")?;
    wake::turn_on(mac).map_err(text)?;
    note!("admin", "signal to turn on {}", mac_text(mac));
    Ok("{}".into())
}

/// `server` can be empty, for the usual one. For an address, it always looks for its name.
fn look_up(name: &str, kind: &str, server: &str) -> Result<String, String> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let (name, kind) = match name.parse() {
        Ok(address) => (dns::reverse_name(address), dns::KIND_POINTER),
        Err(_) => (
            name.into(),
            dns::kind(kind).ok_or("unknown kind of record")?,
        ),
    };
    if !dns::can_ask(&name) {
        return Err("it is neither a name nor an IPv4 address".into());
    }
    let server = match server {
        "" if is_local(&name) => (mdns::GROUP, mdns::PORT),
        "" => (name_server()?, dns::PORT),
        server => (resolve(server)?, dns::PORT),
    };
    let start = timer::uptime_ms();
    let answer = ask(name, kind, server)?;
    let records = answer.records.iter().map(|record| {
        Object::new()
            .text("name", &record.name)
            .text("kind", record.kind)
            .number("lifetime", record.lifetime)
            .text("value", &record.value)
            .end()
    });
    Ok(Object::new()
        .text("server", &text(server.0))
        .number("time", timer::uptime_ms() - start)
        .number("partial", answer.is_partial)
        .raw("records", &json::list(records))
        .end())
}

fn name_server() -> Result<Ipv4Addr, String> {
    let server = socket::with_host(|host| host.name_server()).flatten();
    server.ok_or_else(|| text(Error::Unreachable))
}

/// Name of an address: the one that the name server knows or, on the local network, the one that the
/// device itself says.
fn name_of(address: Ipv4Addr) -> Option<String> {
    let config = socket::with_host(|host| host.config()).flatten()?;
    let find = |server| {
        let answer = ask(dns::reverse_name(address), dns::KIND_POINTER, server).ok()?;
        let mut records = answer.records.into_iter();
        let record = records.find(|record| record.kind == "PTR")?;
        Some(record.value).filter(|name| !name.is_empty())
    };
    let known = name_server()
        .ok()
        .and_then(|server| find((server, dns::PORT)));
    known.or_else(|| match config.is_near(address) {
        true => find((address, mdns::PORT)),
        false => None,
    })
}

/// The TCP connections of the board, and the ports where it accepts them.
fn connections() -> String {
    let now = timer::uptime_ms();
    let (ports, sockets) = socket::list();
    // The kernel itself has no name.
    let owner = |object: Object, program: Option<usize>| {
        let name = program.and_then(|program| match program {
            0 => Some(String::new()),
            mark => programs::with_mark(mark),
        });
        match name {
            Some(name) => object.text("program", &name),
            None => object.raw("program", "null"),
        }
    };
    let ports = json::list(ports.iter().map(|info| {
        let object = Object::new().number("port", info.port);
        owner(object, Some(info.program)).end()
    }));
    let sockets = json::list(sockets.iter().map(|info| {
        let connection = &info.connection;
        let object = Object::new()
            .number("port", connection.port)
            .text("address", &text(connection.remote.0))
            .number("remote", connection.remote.1)
            .number("incoming", connection.port < tcp::FIRST_FREE_PORT)
            .text("state", connection.state)
            .number("unread", connection.received)
            .number("unsent", connection.outgoing)
            .option(
                "seconds",
                info.since.map(|since| now.saturating_sub(since) / 1000),
            );
        owner(object, info.program).end()
    }));
    Object::new()
        .raw("ports", &ports)
        .raw("connections", &sockets)
        .end()
}

fn neighbors() -> Result<String, String> {
    let now = timer::uptime_ms();
    let list = socket::with_host(|host| {
        let neighbors = host.neighbors().map(|neighbor| {
            let left = neighbor.expires_at.saturating_sub(now);
            Object::new()
                .text("address", &text(neighbor.address))
                .text("mac", &mac_text(neighbor.mac))
                .number("valid", left > 0)
                .number(
                    "seconds",
                    (now + NEIGHBOR_MS).saturating_sub(neighbor.expires_at) / 1000,
                )
                .end()
        });
        json::list(neighbors)
    });
    list.ok_or_else(|| text(Error::Unreachable))
}

/// The devices of the last search, or of a new one.
fn devices(is_new: bool) -> Result<String, String> {
    let now = timer::uptime_ms();
    let found = socket::with_host(|host| {
        if is_new {
            host.start_sweep(now)?;
        }
        let sweep = host.sweep().map(|sweep| {
            let mut devices = sweep.devices.clone();
            devices.sort_by_key(|device| device.address);
            let state = Object::new()
                .number("running", sweep.is_running())
                .number("progress", sweep.progress())
                .option(
                    "age",
                    sweep.ended_at.map(|end| now.saturating_sub(end) / 1000),
                )
                .text("first", &text(sweep.first))
                .text("last", &text(sweep.last))
                .number("partial", sweep.is_partial);
            (state, devices)
        });
        Ok::<_, net::Refusal>(sweep)
    });
    let found = found.ok_or(Error::Unreachable).map_err(text)?;
    let Some((state, devices)) = found.map_err(|refusal| text(Error::from(refusal)))? else {
        return Ok("null".into());
    };
    let devices: Vec<String> = devices
        .iter()
        .map(|device| {
            Object::new()
                .text("address", &text(device.address))
                .text("mac", &mac_text(device.mac))
                .end()
        })
        .collect();
    Ok(state.raw("devices", &json::list(devices.into_iter())).end())
}

/// What the devices said that they offer in the last search, or in a new one.
fn services(is_new: bool) -> Result<String, String> {
    let now = timer::uptime_ms();
    let found = socket::with_host(|host| {
        if is_new {
            host.start_browsing(now)?;
        }
        let browser = host.browser().map(|browser| {
            let state = Object::new()
                .number("running", browser.is_running())
                .number("progress", browser.progress())
                .option(
                    "age",
                    browser.ended_at.map(|end| now.saturating_sub(end) / 1000),
                );
            (state, browser.services().collect::<Vec<_>>())
        });
        Ok::<_, net::Refusal>(browser)
    });
    let found = found.ok_or(Error::Unreachable).map_err(text)?;
    let Some((state, services)) = found.map_err(|refusal| text(Error::from(refusal)))? else {
        return Ok("null".into());
    };
    let services = json::list(services.iter().map(|service| {
        Object::new()
            .text("name", &service.name)
            .text("kind", &service.kind)
            .text("host", &service.host)
            .option("port", service.port)
            .text("address", &service.address.map(text).unwrap_or_default())
            .raw(
                "text",
                &json::list(service.text.iter().map(|text| json::text(text))),
            )
            .end()
    }));
    Ok(state.raw("services", &services).end())
}
