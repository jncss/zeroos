//! Where the programs were before they were put in `programs`, so that they can go back there. Whoever
//! manages the board moves them: nothing here is needed to start them.

use crate::{fat, programs};
use alloc::{format, string::String};

/// Each line has the name of a program, a tab, which no name can have, and a directory.
const FILE: &str = "system/origins.txt";

/// What is noted in the file.
pub struct Origins(String);

impl Origins {
    pub fn read() -> Self {
        let file = fat::read(FILE).unwrap_or_default();
        Self(String::from_utf8(file).unwrap_or_default())
    }

    /// The directory where a program can go back, if it is known and still there.
    pub fn find(&self, name: &str) -> Option<String> {
        let mut lines = self.0.lines().filter_map(|line| line.split_once('\t'));
        let noted = lines.find(|(other, _)| programs::is_same(other, name));
        let directory = match noted {
            Some((_, directory)) => directory.into(),
            // It may have been put in both places from the computer. The source of an example stays.
            None => {
                let examples = programs::EXAMPLES;
                fat::open(&format!("{examples}/{name}.rs")).ok()?;
                format!("/{examples}")
            }
        };
        fat::list(&directory).is_ok().then_some(directory)
    }
}

/// To be called when the file `from` has become a program. What is only on its way has another
/// extension, and does not come from anywhere.
pub fn note(name: &str, from: &str) {
    let Some((directory, file)) = from.rsplit_once('/') else {
        return;
    };
    let extension = file.rsplit_once('.').map(|(_, extension)| extension);
    if extension.is_some_and(|extension| programs::is_same(extension, "elf")) {
        save(
            name,
            Some(if directory.is_empty() { "/" } else { directory }),
        );
    }
}

/// To be called when a program has another name.
pub fn rename(name: &str, new_name: &str) {
    let origin = Origins::read().find(name);
    save(name, None);
    save(new_name, origin.as_deref());
}

/// To be called when a program is not in `programs` any more.
pub fn forget(name: &str) {
    save(name, None);
}

fn save(name: &str, origin: Option<&str>) {
    let Origins(old) = Origins::read();
    let mut new = String::new();
    for line in old.lines() {
        let owner = line.split('\t').next().unwrap_or_default();
        if !programs::is_same(owner, name) {
            new += &format!("{line}\n");
        }
    }
    if let Some(origin) = origin {
        new += &format!("{name}\t{origin}\n");
    }
    if new == old {
        return;
    }
    if let Err(error) = fat::write(FILE, new.as_bytes(), None) {
        warning!("admin", "{FILE}: {error}");
    }
}
