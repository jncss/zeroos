//! Time zones, with their daylight saving rules.

use crate::calendar::{self, DAY, Date};

/// One rule per line, followed by the names of the zones that use it. `make timezones`
/// updates it.
static ZONES: &str = include_str!("timezones.txt");

const HOUR: i64 = 3_600;

/// Zone whose offset may change twice a year.
#[derive(Clone, Copy)]
pub struct Zone {
    standard: Period,
    /// The other period, when it starts and when it ends.
    summer: Option<(Period, Change, Change)>,
}

#[derive(Clone, Copy)]
struct Period {
    /// Abbreviation, such as CET.
    name: &'static str,
    /// Seconds ahead of universal time.
    offset: i64,
}

/// Moment of the year, in the local time that was in use until then.
#[derive(Clone, Copy)]
struct Change {
    month: u64,
    /// Which one of those in the month. 5: the last one.
    week: u64,
    /// 0: Sunday.
    weekday: u64,
    /// Seconds from the start of that day. It may be on another day.
    second: i64,
}

impl Zone {
    /// Finds a zone by its name, such as `Europe/Madrid`.
    pub fn find(name: &str) -> Option<Self> {
        let lines = ZONES.lines().filter(|line| !line.starts_with('#'));
        let mut rules = lines.filter_map(|line| line.split_once(' '));
        let (rule, _) = rules.find(|(_, names)| {
            let mut names = names.split(' ');
            names.any(|other| other.eq_ignore_ascii_case(name))
        })?;
        Self::parse(rule)
    }

    /// Time zone of a country, if it is known, or else universal time. For Spain, that of
    /// the mainland.
    pub fn of_country(country: [u8; 2]) -> Self {
        let name = match &country {
            b"AD" | b"AT" | b"BE" | b"CH" | b"CZ" | b"DE" | b"DK" | b"ES" | b"FR" | b"HR"
            | b"HU" | b"IT" | b"LI" | b"LU" | b"MC" | b"MT" | b"NL" | b"NO" | b"PL" | b"SE"
            | b"SI" | b"SK" | b"SM" => "Europe/Madrid",
            _ => "UTC",
        };
        Self::find(name).expect("missing time zone")
    }

    /// Parses a rule in the POSIX format, such as `CET-1CEST,M3.5.0,M10.5.0/3`.
    fn parse(rule: &'static str) -> Option<Self> {
        let mut parts = rule.split(',');
        let (name, rest) = split_name(parts.next()?)?;
        let (offset, rest) = split_offset(rest);
        let standard = Period {
            name,
            offset: -parse_time(offset)?,
        };
        if rest.is_empty() {
            let summer = None;
            return Some(Self { standard, summer });
        }
        let (name, offset) = split_name(rest)?;
        let summer = Period {
            name,
            offset: match offset {
                "" => standard.offset + HOUR,
                offset => -parse_time(offset)?,
            },
        };
        let (start, end) = (parse_change(parts.next()?)?, parse_change(parts.next()?)?);
        Some(Self {
            standard,
            summer: Some((summer, start, end)),
        })
    }

    /// Abbreviation and seconds ahead of universal time, at the moment `time`.
    pub fn at(&self, time: u64) -> (&'static str, i64) {
        let time = time as i64;
        let mut period = self.standard;
        if let Some((summer, start, end)) = self.summer {
            let year = Date::new((time + self.standard.offset) as u64).year;
            let start = start.moment(year) - self.standard.offset;
            let end = end.moment(year) - summer.offset;
            // In the southern hemisphere it lasts from one year to the next.
            let is_summer = if start < end {
                (start..end).contains(&time)
            } else {
                !(end..start).contains(&time)
            };
            if is_summer {
                period = summer;
            }
        }
        (period.name, period.offset)
    }
}

impl Change {
    /// Seconds since 1970, in local time.
    fn moment(&self, year: u64) -> i64 {
        let first = calendar::days_until(year, self.month);
        // Day 0 was a Thursday.
        let weekday = (first + 4) % 7;
        let mut day = (self.weekday + 7 - weekday) % 7 + (self.week - 1) * 7;
        if day >= calendar::month_days(year, self.month) {
            day -= 7;
        }
        ((first + day) * DAY) as i64 + self.second
    }
}

/// Separates the abbreviation, which is between `<` and `>` if it is not made of letters.
fn split_name(text: &str) -> Option<(&str, &str)> {
    match text.strip_prefix('<') {
        Some(text) => text.split_once('>'),
        None => {
            let end = text.find(|c: char| !c.is_ascii_alphabetic());
            Some(text.split_at(end.unwrap_or(text.len())))
        }
    }
}

fn split_offset(text: &str) -> (&str, &str) {
    let end = text.find(|c: char| !matches!(c, '0'..='9' | '+' | '-' | ':'));
    text.split_at(end.unwrap_or(text.len()))
}

/// Seconds in a time such as `3`, `-1` or `9:30`.
fn parse_time(text: &str) -> Option<i64> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(text) => (-1, text),
        None => (1, text),
    };
    let (hours, minutes) = text.split_once(':').unwrap_or((text, "0"));
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    Some(sign * (i64::from(hours) * HOUR + i64::from(minutes) * 60))
}

/// Parses a change such as `M10.5.0/3`: month, week, weekday and time.
fn parse_change(text: &str) -> Option<Change> {
    let (day, time) = text.split_once('/').unwrap_or((text, "2"));
    let mut numbers = day.strip_prefix('M')?.split('.').map(str::parse);
    let mut next = || numbers.next()?.ok();
    Some(Change {
        month: next()?,
        week: next()?,
        weekday: next()?,
        second: parse_time(time)?,
    })
}
