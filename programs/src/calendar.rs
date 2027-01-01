//! Dates. This file is used by both the kernel and the programs.

use core::fmt;

pub const DAY: u64 = 86_400;

/// A moment, as the clocks around show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Date {
    pub year: u64,
    pub month: u64,
    pub day: u64,
    pub hour: u64,
    pub minute: u64,
    pub second: u64,
}

impl Date {
    /// From the seconds since the start of 1970, in the same zone.
    pub fn new(seconds: u64) -> Self {
        let (mut year, mut day) = (1970, seconds / DAY);
        while day >= year_days(year) {
            day -= year_days(year);
            year += 1;
        }
        let mut month = 1;
        while day >= month_days(year, month) {
            day -= month_days(year, month);
            month += 1;
        }
        let second = seconds % DAY;
        Self {
            year,
            month,
            day: day + 1,
            hour: second / 3_600,
            minute: second / 60 % 60,
            second: second % 60,
        }
    }

    /// Undoes `new`.
    #[allow(dead_code)] // Only the kernel uses it.
    pub fn seconds(&self) -> u64 {
        let days = days_until(self.year, self.month) + self.day.saturating_sub(1);
        days * DAY + self.hour * 3_600 + self.minute * 60 + self.second
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        } = self;
        write!(
            f,
            "{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        )
    }
}

/// Days from January 1, 1970 until the first one of a month.
#[allow(dead_code)] // Only the kernel uses it.
pub fn days_until(year: u64, month: u64) -> u64 {
    let years: u64 = (1970..year).map(year_days).sum();
    let months: u64 = (1..month).map(|month| month_days(year, month)).sum();
    years + months
}

fn year_days(year: u64) -> u64 {
    337 + month_days(year, 2)
}

pub fn month_days(year: u64, month: u64) -> u64 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
