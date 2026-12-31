//! When a job is due: the first five fields of its line, as in Linux.
//!
//! Times are in minutes since 1970. What is written in the file is the time that the clocks around
//! show, so each function gets `offset`, which tells by how many minutes they are ahead at a moment.

use crate::calendar::{self, Date};
use alloc::{format, string::String};

const DAY: u64 = 24 * 60;
/// An hour of difference is the usual, and nobody changes it by more than this at once.
const MAX_CHANGE: u64 = 3 * 60;
/// February 29 may take 8 years to come, and 40 to also be on a certain weekday.
const MAX_WAIT: u64 = 41 * 366 * DAY;

const MONTHS: &str = "jan feb mar apr may jun jul aug sep oct nov dec";
const WEEKDAYS: &str = "sun mon tue wed thu fri sat";

const SHORTCUTS: [(&str, &str); 7] = [
    ("@hourly", "0 * * * *"),
    ("@daily", "0 0 * * *"),
    ("@midnight", "0 0 * * *"),
    ("@weekly", "0 0 * * 0"),
    ("@monthly", "0 0 1 * *"),
    ("@yearly", "0 0 1 1 *"),
    ("@annually", "0 0 1 1 *"),
];

/// In each one, the bit of each chosen value.
#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    /// 0: Sunday.
    weekdays: u64,
    /// It has to be one of the days and also one of the weekdays. Otherwise, either is enough.
    needs_both: bool,
    /// It has a time of its own, instead of being repeated along the day.
    is_fixed: bool,
}

/// Separates the expression from the command that comes after it.
pub fn split(line: &str) -> Option<(&str, &str)> {
    let count = if line.starts_with('@') { 1 } else { 5 };
    let mut rest = line;
    for _ in 0..count {
        let end = rest.find(char::is_whitespace)?;
        rest = rest[end..].trim_start();
    }
    let expression = &line[..line.len() - rest.len()];
    (!rest.is_empty()).then_some((expression.trim_end(), rest))
}

impl Expression {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("@reboot") {
            return Err("@reboot: use \"programs.startup\", in the settings".into());
        }
        let text = match text.starts_with('@') {
            true => {
                let mut shortcuts = SHORTCUTS.iter();
                let shortcut = shortcuts.find(|(name, _)| name.eq_ignore_ascii_case(text));
                shortcut.ok_or_else(|| format!("{text}: not known"))?.1
            }
            false => text,
        };
        let mut fields = text.split_whitespace();
        let mut next = || {
            let missing = "there must be five fields: minute, hour, day, month and weekday";
            fields.next().ok_or(missing)
        };
        let [minute, hour, day, month, weekday] = [next()?, next()?, next()?, next()?, next()?];
        if let Some(other) = fields.next() {
            return Err(format!("{other}: there are only five fields"));
        }
        // Sunday is both 0 and 7.
        let weekdays = parse_field(weekday, "weekday", 0, 7, WEEKDAYS)?;
        let is_any = |field: &str| field.starts_with('*');
        let expression = Self {
            minutes: parse_field(minute, "minute", 0, 59, "")?,
            hours: parse_field(hour, "hour", 0, 23, "")?,
            days: parse_field(day, "day", 1, 31, "")?,
            months: parse_field(month, "month", 1, 12, MONTHS)?,
            weekdays: (weekdays | weekdays >> 7) & 0x7F,
            needs_both: is_any(day) || is_any(weekday),
            is_fixed: !is_any(minute) && !is_any(hour),
        };
        if !expression.is_possible() {
            return Err("those months do not have that day".into());
        }
        Ok(expression)
    }

    /// Whether some day meets it.
    fn is_possible(&self) -> bool {
        const LEAP_YEAR: u64 = 2024;
        let first_day: u64 = self.days.trailing_zeros().into();
        let has_day = |month| first_day <= calendar::month_days(LEAP_YEAR, month);
        !self.needs_both || (1..=12).any(|month| has(self.months, month) && has_day(month))
    }

    /// `day`: since 1970.
    fn is_on_day(&self, day: u64) -> bool {
        let date = Date::new(day * calendar::DAY);
        let is_day = has(self.days, date.day);
        // Day 0 was a Thursday.
        let is_weekday = has(self.weekdays, (day + 4) % 7);
        has(self.months, date.month)
            && match self.needs_both {
                true => is_day && is_weekday,
                false => is_day || is_weekday,
            }
    }

    /// `local`: what the clocks around show.
    fn is_at(&self, local: u64) -> bool {
        let time = local % DAY;
        has(self.minutes, time % 60) && has(self.hours, time / 60) && self.is_on_day(local / DAY)
    }

    /// Whether it is due at a minute. When the clocks go forward, what had a time that does not
    /// exist is done right after it. When they go back, what has a time of its own is not repeated.
    pub fn is_due(&self, minute: u64, offset: impl Fn(u64) -> i64) -> bool {
        let show = |minute: u64| minute.saturating_add_signed(offset(minute));
        let local = show(minute);
        if !self.is_fixed {
            return self.is_at(local);
        }
        let before = offset(minute.saturating_sub(MAX_CHANGE)) - offset(minute);
        let is_repeated = before > 0 && show(minute.saturating_sub(before as u64)) == local;
        let skipped = show(minute.saturating_sub(1)) + 1..local;
        !is_repeated && (self.is_at(local) || skipped.into_iter().any(|local| self.is_at(local)))
    }

    /// The first minute after another one in which it is due.
    pub fn next(&self, after: u64, offset: impl Fn(u64) -> i64) -> Option<u64> {
        let mut minute = after + 1;
        while minute < after + MAX_WAIT {
            let ahead = offset(minute);
            let local = minute.saturating_add_signed(ahead);
            let next_day = minute + DAY - local % DAY;
            let is_steady = [minute.saturating_sub(MAX_CHANGE), next_day]
                .into_iter()
                .all(|minute| offset(minute) == ahead);
            if !is_steady {
                // The clocks change around here.
                if self.is_due(minute, &offset) {
                    return Some(minute);
                }
                minute += 1;
                continue;
            }
            if self.is_on_day(local / DAY)
                && let Some(time) = self.next_time(local % DAY)
            {
                return Some(minute + time - local % DAY);
            }
            minute = next_day;
        }
        None
    }

    /// The first time of the day, in minutes, from another one on.
    fn next_time(&self, from: u64) -> Option<u64> {
        let hours = (from / 60..24).filter(|&hour| has(self.hours, hour));
        let mut times = hours.filter_map(|hour| {
            let first = if hour == from / 60 { from % 60 } else { 0 };
            let minutes = self.minutes >> first;
            (minutes != 0).then(|| hour * 60 + first + u64::from(minutes.trailing_zeros()))
        });
        times.next()
    }
}

fn has(values: u64, value: u64) -> bool {
    values >> value & 1 != 0
}

/// Parses a field, such as `*`, `*/15`, `1-5`, `8-20/2` or `1,15,mon`. `names` has those of the
/// values, of three letters, from the first one on.
fn parse_field(field: &str, kind: &str, min: u64, max: u64, names: &str) -> Result<u64, String> {
    let wrong = || format!("{kind} {field}: it must be from {min} to {max}");
    let parse_value = |text: &str| {
        let mut names = names.split(' ');
        let named = names.position(|name| name.eq_ignore_ascii_case(text) && !name.is_empty());
        let is_number = text.bytes().all(|byte| byte.is_ascii_digit());
        let value = match named {
            Some(position) => min + position as u64,
            None if is_number => text.parse().map_err(|_| wrong())?,
            None => return Err(wrong()),
        };
        (min..=max)
            .contains(&value)
            .then_some(value)
            .ok_or_else(wrong)
    };
    let mut values = 0;
    for part in field.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, Some(step)),
            None => (part, None),
        };
        let (first, last) = match range.split_once('-') {
            _ if range == "*" => (min, max),
            Some((first, last)) => (parse_value(first)?, parse_value(last)?),
            None if step.is_some() => {
                return Err(format!("{kind} {field}: / goes after * or a range"));
            }
            None => (parse_value(range)?, parse_value(range)?),
        };
        if first > last {
            return Err(format!("{kind} {field}: the range is the other way round"));
        }
        let step = match step.map(str::parse) {
            None => 1,
            Some(Ok(step)) if step > 0 => step,
            Some(_) => return Err(format!("{kind} {field}: wrong number after /")),
        };
        for value in (first..=last).step_by(step) {
            values |= 1 << value;
        }
    }
    Ok(values)
}
