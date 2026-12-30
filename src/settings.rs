//! Dades de la xarxa Wi-Fi, que s'escriuen en un fitxer de la microSD.

use alloc::string::String;
use core::fmt;

pub const FILE: &str = "wifi.txt";

// Sense `Debug`, perquè la contrasenya no acabi a la pantalla per error.
pub struct Settings {
    /// Codi de dues lletres, com ara ES. Decideix els canals i la potència permesos.
    pub country: [u8; 2],
    pub name: String,
    pub password: String,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    NotText,
    Country,
    Name,
    Password,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::NotText => "no es un fitxer de text UTF-8",
            Error::Country => "falta «pais», amb un codi de dues lletres",
            Error::Name => "falta «xarxa», d'entre 1 i 32 bytes",
            Error::Password => "falta «contrasenya», d'entre 8 i 63 caracters",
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
        Ok(Self {
            country: country.map(|letter| letter.to_ascii_uppercase()),
            name: name.into(),
            password: password.into(),
        })
    }
}
