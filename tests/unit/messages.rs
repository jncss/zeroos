//! Messages on the screen, on the serial port and in the log.

use crate::{
    clock,
    console::{self, Level},
    screen, timer, uart,
};
use std::sync::atomic::Ordering::Relaxed;

fn take(written: &std::sync::Mutex<String>) -> String {
    std::mem::take(&mut *written.lock().unwrap())
}

/// They all share the console: only one test uses it.
#[test]
fn messages_have_when_who_and_what() {
    timer::NOW.store(3_268, Relaxed);
    console::print(Level::Normal, "wifi", format_args!("connected"));
    console::print(Level::Error, "blink", format_args!("not found"));
    console::print(Level::Detail, "wifi", format_args!("two\nlines"));
    let expected = "       3.268        wifi     connected\n\
                    \x20      3.268 ERROR  blink    not found\n\
                    \x20      3.268 detail wifi     two\n\
                    \x20      3.268 detail wifi     lines\n";
    assert_eq!(take(&uart::WRITTEN), expected);
    // The details are not on the screen.
    let expected = "   3.268  wifi     connected\n   3.268  blink    ERROR: not found\n";
    assert_eq!(take(&screen::WRITTEN), expected);
    assert_eq!(console::problems(), (1, 0));

    // What a program writes in pieces is a single line, unless somebody else writes meanwhile.
    timer::NOW.store(4_000, Relaxed);
    console::print_program("hello", format_args!("one "));
    timer::NOW.store(5_000, Relaxed);
    console::print_program("hello", format_args!("two\n\nthree"));
    console::print_program("my | program", format_args!("four"));
    console::print(Level::Warning, "net", format_args!("five"));
    let expected = "       4.000        hello  | one two\n\
                    \x20      5.000        hello  | \n\
                    \x20      5.000        hello  | three\n\
                    \x20      5.000        my___program| four\n\
                    \x20      5.000 WARN   net      five\n";
    let written = take(&uart::WRITTEN);
    assert_eq!(written, expected);

    // What the computer asks for: without the date, and then with it.
    let answer = String::from_utf8(console::messages(0)).unwrap();
    let (first, text) = answer.split_once('\n').unwrap();
    assert_eq!(first, format!("{} 0", console::written()));
    assert!(text.ends_with(expected));
    // The clocks showed 23:59:56 when it started: the day changes among the messages.
    *clock::START.lock().unwrap() = Some((20_818 * 86_400 - 4) * 1000);
    let answer = String::from_utf8(console::messages(0)).unwrap();
    assert!(
        answer.contains("\n2026-12-30\n23:59:59.268        wifi     connected\n"),
        "{answer}"
    );
    assert!(
        answer.contains("\n2026-12-31\n00:00:00.000        hello  | one two\n"),
        "{answer}"
    );
    let days: Vec<_> = console::days(answer.as_bytes()).collect();
    assert_eq!(days, [b"2026-12-30\n", b"2026-12-31\n"]);
    assert_eq!(console::count_problems(&answer), (1, 1));

    // Only the latest ones are kept.
    let end = console::written();
    for number in 0..5_000 {
        console::print(Level::Normal, "many", format_args!("{number}"));
    }
    let answer = String::from_utf8(console::messages(end)).unwrap();
    let lost: usize = answer
        .lines()
        .next()
        .unwrap()
        .split_once(' ')
        .unwrap()
        .1
        .parse()
        .unwrap();
    assert_eq!(lost, console::written() - end - 64 * 1024);

    // With colours, for the terminals that can show them.
    take(&uart::WRITTEN);
    console::set_serial_colors(true);
    console::print(Level::Error, "blink", format_args!("no"));
    let expected = "<red>       5.000 ERROR  blink    no<normal>\n";
    assert_eq!(take(&uart::WRITTEN), expected);
}
