//! Dades de la xarxa Wi-Fi, que s'escriuen en un fitxer de la microSD.

use crate::net::{self, Config};
use alloc::string::String;
use core::{fmt, net::Ipv4Addr};

pub const FILE: &str = "wifi.txt";

// Sense `Debug`, perquè la contrasenya no acabi a la pantalla per error.
pub struct Settings {
    /// Codi de dues lletres, com ara ES. Decideix els canals i la potència permesos.
    pub country: [u8; 2],
    pub name: String,
    pub password: String,
    /// Adreça fixa. Si no n'hi ha, es demana al router.
    pub address: Option<Config>,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    NotText,
    Country,
    Name,
    Password,
    Address,
    Gateway,
    NameServer,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NotText => "no es un fitxer de text UTF-8",
            Error::Country => "falta «pais», amb un codi de dues lletres",
            Error::Name => "falta «xarxa», d'entre 1 i 32 bytes",
            Error::Password => "falta «contrasenya», d'entre 8 i 63 caracters",
            Error::Address => "«ip» no es valida; ha de ser com ara 192.168.1.50/24",
            Error::Gateway => "«gateway» ha de ser una altra adreca de la xarxa de «ip»",
            Error::NameServer => "«dns» ha de ser una adreca com ara 192.168.1.1",
        })
    }
}

impl Settings {
    /// Interpreta el fitxer: una dada per línia, amb la forma `nom=valor`.
    pub fn parse(file: &[u8]) -> Result<Self, Error> {
        let text = str::from_utf8(file).map_err(|_| Error::NotText)?;
        // Alguns editors de Windows hi posen una marca al principi.
        let text = text.trim_start_matches('\u{FEFF}');
        // La contrasenya pot tenir «=» i «#»: només compten el primer «=» i les línies que
        // comencen amb «#».
        let value = |key: &str| {
            text.lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .filter_map(|line| line.split_once('='))
                .find(|(name, _)| name.trim() == key)
                .map(|(_, value)| value.trim())
        };

        let country = value("pais").ok_or(Error::Country)?;
        let country = <[u8; 2]>::try_from(country.as_bytes()).map_err(|_| Error::Country)?;
        if !country.iter().all(u8::is_ascii_alphabetic) {
            return Err(Error::Country);
        }
        let name = value("xarxa").unwrap_or_default();
        if !(1..=32).contains(&name.len()) {
            return Err(Error::Name);
        }
        let password = value("contrasenya").unwrap_or_default();
        if !(8..=63).contains(&password.len()) {
            return Err(Error::Password);
        }
        // Si es deixen en blanc, és com si no hi fossin.
        let optional = |key| value(key).filter(|value| !value.is_empty());
        let (gateway, name_server) = (optional("gateway"), optional("dns"));
        let address = match optional("ip") {
            Some(ip) => Some(parse_address(ip, gateway, name_server)?),
            None if gateway.is_some() || name_server.is_some() => return Err(Error::Address),
            None => None,
        };
        Ok(Self {
            country: country.map(|letter| letter.to_ascii_uppercase()),
            name: name.into(),
            password: password.into(),
            address,
        })
    }
}

/// Interpreta una adreça com ara `192.168.1.50/24`, i les del gateway i del servidor de noms.
fn parse_address(
    ip: &str,
    gateway: Option<&str>,
    name_server: Option<&str>,
) -> Result<Config, Error> {
    /// La de gairebé totes les xarxes de casa.
    const DEFAULT_PREFIX: u32 = 24;
    let (address, prefix) = match ip.split_once('/') {
        Some((address, prefix)) => (address, prefix.trim().parse().ok()),
        None => (ip, Some(DEFAULT_PREFIX)),
    };
    let address: Ipv4Addr = address.trim().parse().map_err(|_| Error::Address)?;
    let prefix = prefix
        .filter(|prefix| (1..=30).contains(prefix))
        .ok_or(Error::Address)?;

    // La primera adreça és la de la xarxa mateixa i l'última, la de tothom.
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
