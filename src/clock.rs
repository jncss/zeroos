//! Data i hora. La placa no té rellotge propi: no les sap fins que li diu la xarxa.

use core::{
    fmt,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

const DAY: u64 = 86_400;

/// Mil·lisegons des del 1970 fins que s'ha engegat la placa, o 0 si no se sap.
static BOOT_TIME: AtomicU64 = AtomicU64::new(0);

/// Posa el rellotge a l'hora. Retorna quants mil·lisegons s'ha mogut, si ja hi estava.
pub fn set(boot_time: u64) -> Option<i64> {
    match BOOT_TIME.swap(boot_time, Relaxed) {
        0 => None,
        before => Some(boot_time as i64 - before as i64),
    }
}

/// Zona horària.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Utc,
    /// La de l'Europa central, amb horari d'estiu.
    CentralEurope,
}

impl Zone {
    /// Zona d'un país, si se sap. A Espanya, la de la península.
    pub fn of_country(country: [u8; 2]) -> Self {
        match &country {
            b"AD" | b"AT" | b"BE" | b"CH" | b"CZ" | b"DE" | b"DK" | b"ES" | b"FR" | b"HR"
            | b"HU" | b"IT" | b"LI" | b"LU" | b"MC" | b"MT" | b"NL" | b"NO" | b"PL" | b"SE"
            | b"SI" | b"SK" | b"SM" => Zone::CentralEurope,
            _ => Zone::Utc,
        }
    }

    /// Segons d'avançament sobre l'hora universal en el moment `time`.
    fn offset(self, time: u64) -> u64 {
        const HOUR: u64 = 3_600;
        if self == Zone::Utc {
            return 0;
        }
        // De l'últim diumenge de març al d'octubre, a la 1 de l'hora universal.
        let (year, ..) = date(time / DAY);
        let change = |month| last_sunday(year, month) * DAY + HOUR;
        if (change(3)..change(10)).contains(&time) {
            2 * HOUR
        } else {
            HOUR
        }
    }
}

/// Moment, en segons des del 1970, per mostrar-lo en una zona horària.
pub struct Moment(pub u64, pub Zone);

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Moment(time, zone) = *self;
        let local = time + zone.offset(time);
        let (year, month, day) = date(local / DAY);
        let second = local % DAY;
        let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
        write!(
            f,
            "{day:02}/{month:02}/{year} {hour:02}:{minute:02}:{second:02}"
        )?;
        match zone {
            Zone::Utc => write!(f, " UTC"),
            Zone::CentralEurope => Ok(()),
        }
    }
}

/// Any, mes i dia, a partir dels dies des de l'1 de gener de 1970.
fn date(days: u64) -> (u64, u64, u64) {
    let (mut year, mut day) = (1970, days);
    while day >= year_days(year) {
        day -= year_days(year);
        year += 1;
    }
    let mut month = 1;
    while day >= month_days(year, month) {
        day -= month_days(year, month);
        month += 1;
    }
    (year, month, day + 1)
}

/// Últim diumenge d'un mes de 31 dies, en dies des del 1970.
fn last_sunday(year: u64, month: u64) -> u64 {
    let years: u64 = (1970..year).map(year_days).sum();
    let months: u64 = (1..month).map(|month| month_days(year, month)).sum();
    let last = years + months + 30;
    // El dia 0 va ser dijous: el 3 era diumenge.
    last - (last + 4) % 7
}

fn year_days(year: u64) -> u64 {
    337 + month_days(year, 2)
}

fn month_days(year: u64, month: u64) -> u64 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
