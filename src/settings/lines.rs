//! Lines of the settings file, in the form `name=value`.
//!
//! The program for the computer (`tools/zboard.rs`) also uses this file.

pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    // Some Windows editors put a mark at the beginning.
    text.trim_start_matches('\u{FEFF}').lines()
}

pub fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// Value of a setting.
pub fn find<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    // The password may contain "=" and "#": only the first "=" and the lines starting with
    // "#" count.
    lines(text)
        .filter(|line| !is_comment(line))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == name)
        .map(|(_, value)| value.trim())
}
