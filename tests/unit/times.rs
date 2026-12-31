//! Dates, time zones and the schedule.

use crate::{
    calendar::{DAY, Date, days_until},
    cron::expression::{Expression, split},
    zone::Zone,
};

/// Seconds since 1970.
fn at(year: u64, month: u64, day: u64, hour: u64, minute: u64) -> u64 {
    (days_until(year, month) + day - 1) * DAY + hour * 3600 + minute * 60
}

#[test]
fn dates_go_there_and_back() {
    assert_eq!(format!("{}", Date::new(0)), "1970-01-01 00:00:00");
    assert_eq!(format!("{}", Date::new(951_782_399)), "2000-02-28 23:59:59");
    assert_eq!(format!("{}", Date::new(951_782_400)), "2000-02-29 00:00:00");
    for day in 0..60_000 {
        let date = Date::new(day * DAY);
        assert_eq!(at(date.year, date.month, date.day, 0, 0), day * DAY);
    }
    // The first year divisible by 4 that is not a leap one.
    let date = Date::new(at(2100, 2, 28, 0, 0) + DAY);
    assert_eq!((date.month, date.day), (3, 1));
}

#[test]
fn zones_change_twice_a_year() {
    let madrid = Zone::find("Europe/Madrid").unwrap();
    // On the last Sunday of March and of October, at 1:00 of universal time.
    let changes = [
        (at(2027, 3, 28, 0, 59), "CET", 3600),
        (at(2027, 3, 28, 1, 0), "CEST", 7200),
        (at(2027, 10, 31, 0, 59), "CEST", 7200),
        (at(2027, 10, 31, 1, 0), "CET", 3600),
    ];
    for (time, name, offset) in changes {
        assert_eq!(madrid.at(time), (name, offset), "{}", Date::new(time));
    }
    // In the south, the summer goes from one year to the next.
    let sydney = Zone::find("australia/sydney").unwrap();
    assert_eq!(sydney.at(at(2027, 1, 1, 0, 0)).1, 11 * 3600);
    assert_eq!(sydney.at(at(2027, 7, 1, 0, 0)).1, 10 * 3600);
    assert_eq!(Zone::find("Asia/Kolkata").unwrap().at(0).1, 5 * 3600 + 1800);
    assert_eq!(Zone::of_country(*b"ES").at(0).0, "CET");
    assert_eq!(Zone::of_country(*b"US").at(0).1, 0);
    assert!(Zone::find("Europe/Nowhere").is_none());
}

#[test]
fn all_the_zones_can_be_read() {
    let lines = include_str!("../../src/timezones.txt").lines();
    let mut count = 0;
    for line in lines.filter(|line| !line.starts_with('#')) {
        for name in line.split(' ').skip(1) {
            let zone = Zone::find(name).unwrap_or_else(|| panic!("{name}"));
            let (_, offset) = zone.at(at(2027, 6, 1, 0, 0));
            assert!(offset.abs() <= 14 * 3600, "{name}: {offset}");
            count += 1;
        }
    }
    assert!(count > 400, "{count}");
}

/// Minutes in which it is due, among those of some days.
fn due(expression: &str, first: u64, days: u64, offset: impl Fn(u64) -> i64) -> Vec<u64> {
    let expression = Expression::parse(expression).unwrap();
    let minutes = first / 60..first / 60 + days * 24 * 60;
    let due: Vec<_> = minutes
        .filter(|&minute| expression.is_due(minute, &offset))
        .collect();
    // `next` skips what it can, and must find the same ones.
    let mut minute = first / 60 - 1;
    for &expected in &due {
        minute = expression.next(minute, &offset).unwrap();
        assert_eq!(minute, expected);
    }
    due
}

#[test]
fn schedule_is_due_when_it_says() {
    let start = at(2027, 2, 1, 0, 0);
    let count = |expression: &str, days| due(expression, start, days, |_| 0).len();
    assert_eq!(count("* * * * *", 1), 1440);
    assert_eq!(count("*/15 8-20/2 * * *", 1), 4 * 7);
    assert_eq!(count("0 7 * * mon-fri", 28), 20);
    assert_eq!(count("0 7 * * 7", 28), 4);
    assert_eq!(count("0 7 * * 0", 28), 4);
    assert_eq!(count("@hourly", 2), 48);
    // Either the day or the weekday is enough, unless one of them is any.
    assert_eq!(count("0 0 1 * mon", 28), 4);
    assert_eq!(count("0 0 2 * mon", 28), 5);
    let leap = Expression::parse("30 6 29 2 *").unwrap();
    let next = leap.next(start / 60, |_| 0).unwrap();
    assert_eq!(next * 60, at(2028, 2, 29, 6, 30));
}

#[test]
fn schedule_follows_the_clocks_when_they_change() {
    let madrid = Zone::find("Europe/Madrid").unwrap();
    let offset = |minute: u64| madrid.at(minute * 60).1 / 60;
    let local = |minute: u64| {
        let date = Date::new((minute * 60).saturating_add_signed(offset(minute) * 60));
        (date.hour, date.minute)
    };
    let times = |expression: &str, start| {
        let due = due(expression, start, 1, offset);
        due.into_iter().map(local).collect::<Vec<_>>()
    };
    let (forward, back) = (at(2027, 3, 27, 23, 0), at(2027, 10, 30, 22, 0));
    // 2:30 does not exist that day: it is done as soon as it is 3:00, and only once.
    assert_eq!(times("30 2 * * *", forward), [(3, 0)]);
    // This one exists twice.
    assert_eq!(times("30 2 * * *", back), [(2, 30)]);
    // Those that are repeated along the day follow the hours that go by.
    assert_eq!(times("0 * * * *", forward).len(), 24);
    assert_eq!(times("0 * * * *", back).len(), 24);
}

#[test]
fn wrong_schedules_are_rejected() {
    let wrong = [
        "",
        "* * * *",
        "* * * * * *",
        "60 * * * *",
        "* 24 * * *",
        "* * 0 * *",
        "* * * 13 *",
        "* * * * 8",
        "5-1 * * * *",
        "*/0 * * * *",
        "5/2 * * * *",
        "a * * * *",
        "* * 31 2 *",
        "@reboot",
        "@sometimes",
        "1,,2 * * * *",
        "-1 * * * *",
        "99999999999999999999 * * * *",
    ];
    for expression in wrong {
        assert!(Expression::parse(expression).is_err(), "{expression}");
    }
    assert_eq!(
        split("0 7 * * 1  start web"),
        Some(("0 7 * * 1", "start web"))
    );
    assert_eq!(split("@daily restart"), Some(("@daily", "restart")));
    assert_eq!(split("0 7 * * 1"), None);
}
