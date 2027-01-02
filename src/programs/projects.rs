//! Programs in Lua with a directory of their own, inside that of the programs, for their modules. `MAIN` is what
//! runs, and the program has the name of the directory.
//!
//! A new version is written next to the old one, and takes its place once it is complete: if the power is cut,
//! there is either one or the other. Names that start with a dot are not programs, and nobody shows them.

use super::{DIRECTORY, check_script};
use crate::{
    clock,
    fat::{self, Error},
    sched,
    update::{self, MAIN},
};
use alloc::{format, string::String, vec::Vec};
use core::sync::atomic::{
    AtomicBool,
    Ordering::{Acquire, Release},
};

const NEW: &str = ".new-";
const OLD: &str = ".old-";
/// Directories inside others.
const MAX_DEPTH: usize = 8;

/// Somebody is changing one. The places for the new version and the old one are only for one at a time.
static IS_CHANGING: AtomicBool = AtomicBool::new(false);

struct Turn;

impl Turn {
    fn take() -> Self {
        const CHECK_MS: u64 = 20;
        while IS_CHANGING.swap(true, Acquire) {
            sched::sleep_ms(CHECK_MS);
        }
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        IS_CHANGING.store(false, Release);
    }
}

fn place(prefix: &str, name: &str) -> String {
    format!("{DIRECTORY}/{prefix}{name}")
}

/// Whether a directory has what a project needs to run.
pub fn is_project(directory: &str) -> bool {
    fat::info(&format!("{directory}/{MAIN}")).is_ok_and(|main| !main.is_directory)
}

/// Checks that a directory of the card can be a program.
pub fn check(directory: &str) -> Result<(), String> {
    let main = format!("{directory}/{MAIN}");
    let content = fat::read(&main).map_err(|error| format!("{main}: {error}"))?;
    check_script(&main, &content)
}

/// Writes a project, from what `update::pack` has made. Returns how many files it has, or `None` if it was already
/// there.
pub fn write(name: &str, packed: &[u8]) -> Result<Option<usize>, String> {
    let sources = update::unpack(packed).map_err(|error| format!("{name}: {error}"))?;
    for (path, content) in &sources {
        if update::is_script(path) {
            check_script(path, content)?;
        }
    }
    let _turn = Turn::take();
    let target = place("", name);
    if is_there(&target, &sources) {
        return Ok(None);
    }
    let new = place(NEW, name);
    let result = prepare(&new).and_then(|()| {
        fat::create_directory(&new)?;
        for (path, content) in &sources {
            create_above(&new, path)?;
            fat::write(&format!("{new}/{path}"), content, clock::local_time())?;
        }
        swap(&new, name)
    });
    match result {
        Ok(()) => Ok(Some(sources.len())),
        Err(error) => {
            let _ = prepare(&new);
            Err(format!("{name}: {error}"))
        }
    }
}

/// Puts a directory of the card in the place of a program.
pub fn move_in(from: &str, name: &str, can_replace: bool) -> Result<(), Error> {
    let _turn = Turn::take();
    if !can_replace && fat::info(&place("", name)).is_ok() {
        return Err(Error::Exists);
    }
    // Not through the place for the new ones: `recover` removes what it finds there.
    swap(from, name)
}

/// Removes one. If the power is cut, `recover` ends it.
pub fn remove(name: &str) -> Result<(), Error> {
    let _turn = Turn::take();
    let new = place(NEW, name);
    prepare(&new)?;
    fat::rename(&place("", name), &new, false)?;
    fat::remove_all(&new)
}

/// Creates the directories that a file needs, inside another one.
pub fn create_above(directory: &str, path: &str) -> Result<(), Error> {
    for (end, _) in path.match_indices('/') {
        fat::create_directory(&format!("{directory}/{}", &path[..end]))?;
    }
    Ok(())
}

/// Leaves a place empty.
fn prepare(path: &str) -> Result<(), Error> {
    match fat::remove_all(path) {
        Err(Error::NotFound) => Ok(()),
        result => result,
    }
}

/// Puts the new version, which is complete, in the place of the old one.
fn swap(new: &str, name: &str) -> Result<(), Error> {
    let [target, old] = ["", OLD].map(|prefix| place(prefix, name));
    prepare(&old)?;
    let has_old = match fat::rename(&target, &old, false) {
        Err(Error::NotFound) => false,
        result => result.map(|()| true)?,
    };
    if let Err(error) = fat::rename(new, &target, false) {
        if has_old {
            fat::rename(&old, &target, false)?;
        }
        return Err(error);
    }
    if has_old && let Err(error) = fat::remove_all(&old) {
        // It does no harm there, and the next start removes it.
        warning!("programs", "{old}: {error}");
    }
    Ok(())
}

/// Ends what was half done when the power was cut. It has to be before anybody uses the programs.
pub fn recover() {
    let Ok(entries) = fat::list(DIRECTORY) else {
        return; // whoever needs it will tell
    };
    // First the old versions: what is left in the place of the program tells what to do with the new ones.
    for prefix in [OLD, NEW] {
        for entry in &entries {
            let Some(name) = entry.name.strip_prefix(prefix) else {
                continue;
            };
            let (path, target) = (place(prefix, name), place("", name));
            let result = match fat::info(&target) {
                Err(Error::NotFound) if prefix == OLD => fat::rename(&path, &target, false),
                // The same one with both names, as it was being renamed.
                Ok(other) if other.is_same(entry) => fat::remove_name(&path),
                _ => fat::remove_all(&path),
            };
            match result {
                Ok(()) => note!(
                    "programs",
                    "{name}: a change that was not complete is undone"
                ),
                Err(error) => warning!("programs", "{path}: {error}"),
            }
        }
    }
}

/// Whether a directory has these files, and no more.
fn is_there(directory: &str, sources: &[(&str, &[u8])]) -> bool {
    let mut files = Vec::new();
    if list(directory, "", MAX_DEPTH, &mut files).is_err() || files.len() != sources.len() {
        return false;
    }
    sources.iter().all(|(path, content)| {
        files
            .iter()
            .any(|(file, size)| file == path && *size == content.len())
            && fat::read(&format!("{directory}/{path}")).is_ok_and(|old| old == *content)
    })
}

/// The files of a directory and those inside it, with their sizes.
fn list(
    directory: &str,
    above: &str,
    depth: usize,
    files: &mut Vec<(String, usize)>,
) -> Result<(), Error> {
    let depth = depth.checked_sub(1).ok_or(Error::NotAFile)?;
    for entry in fat::list(&format!("{directory}/{above}"))? {
        let path = format!("{above}{}", entry.name);
        match entry.is_directory {
            true => list(directory, &format!("{path}/"), depth, files)?,
            false => files.push((path, entry.size)),
        }
    }
    Ok(())
}
