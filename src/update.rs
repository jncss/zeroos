//! Who can update the board over the network, control its programs, see and change what they have
//! saved, and read its messages: whoever knows the key in `settings.txt`.
//!
//! The key never travels. The board gives a number, and each request is signed with the key,
//! that number and the content. A number is only valid for one request, so an old one cannot
//! be repeated. Requests that only read have a number of their own, so that looking at the
//! messages does not spoil an update that is on its way. The settings, which have the password of
//! the Wi-Fi network, are also encrypted.
//!
//! The program for the computer (`tools/zboard.rs`) also uses this file.

use crate::crypto;
use alloc::{format, string::String, vec::Vec};

/// Largest file, except for the kernel.
#[allow(dead_code)] // Only the computer uses it.
pub const MAX_SIZE: usize = 1 << 20;

/// What is set aside on the card for each of the two kernels (also in the `Makefile` and in
/// `admin/app/update.js`). There is no more room in memory either: see `linker.ld`. The boards whose
/// cards have less make it larger by themselves (see `trial`).
pub const KERNEL_SIZE: usize = 3 << 19;

/// How much of a file is read at once.
pub const PIECE_SIZE: usize = 256 << 10;

/// Size of what goes before something encrypted.
const START_SIZE: usize = 16;

/// Port where the board listens, unless the settings choose another one.
pub const DEFAULT_PORT: u16 = 88;

pub type Number = [u8; 16];
pub type Signature = [u8; 32];

/// What is asked for. It is part of the signature, so that one cannot be used as another.
#[derive(Clone, Copy, PartialEq)]
pub enum Action<'a> {
    Install,
    Confirm,
    /// Write a program, whose file has this name.
    Program(&'a str),
    /// Write a program in Lua with a directory of its own, which has this name. The content is made by `pack`.
    Project(&'a str),
    /// The same as `Program`, but in the directory of the examples, where it is not started. It can also be the
    /// source of one, which goes in a directory inside that one.
    Example(&'a str),
    Restart,
    /// List the programs.
    Programs,
    /// Start or stop the program with this name, without the extension.
    Start(&'a str),
    Stop(&'a str),
    /// Remove the program with this name, without the extension, from the card.
    RemoveProgram(&'a str),
    /// Try out other settings.
    Settings,
    /// List what the programs have saved.
    Files,
    /// Read, write or remove one of those files: `program/name`. It is read from a position on.
    ReadFile(&'a str, usize),
    WriteFile(&'a str),
    RemoveFile(&'a str),
    /// Read the messages of the screen, from a position on.
    Messages(usize),
    /// List the files of the log.
    Logs,
    /// Read the file of the log with this number.
    Log(u32),
}

impl Action<'_> {
    /// Tells whether it changes nothing on the board.
    pub fn is_read(self) -> bool {
        matches!(
            self,
            Action::Programs
                | Action::Files
                | Action::ReadFile(..)
                | Action::Messages(_)
                | Action::Logs
                | Action::Log(_)
        )
    }
}

pub fn sign(key: &str, action: Action, number: &Number, content: &[u8]) -> Signature {
    let action = match action {
        Action::Install => "install".into(),
        Action::Confirm => "confirm".into(),
        Action::Program(name) => format!("program {name}"),
        Action::Project(name) => format!("project {name}"),
        Action::Example(name) => format!("example {name}"),
        Action::Restart => "restart".into(),
        Action::Programs => "programs".into(),
        Action::Start(name) => format!("start {name}"),
        Action::Stop(name) => format!("stop {name}"),
        Action::RemoveProgram(name) => format!("remove-program {name}"),
        Action::Settings => "settings".into(),
        Action::Files => "files".into(),
        Action::ReadFile(path, position) => format!("read {path} {position}"),
        Action::WriteFile(path) => format!("write {path}"),
        Action::RemoveFile(path) => format!("remove {path}"),
        Action::Messages(position) => format!("messages {position}"),
        Action::Logs => "logs".into(),
        Action::Log(number) => format!("log {number}"),
    };
    let action = format!("zeroos {action}\n");
    crypto::hmac_sha256(key.as_bytes(), &[action.as_bytes(), number, content])
}

/// Checks a signature.
#[allow(dead_code)] // Only the board uses it.
pub fn is_signed(
    key: &str,
    action: Action,
    number: &Number,
    content: &[u8],
    signature: &Signature,
) -> bool {
    crypto::is_equal(&sign(key, action, number, content), signature)
}

/// Encrypts something for the board. It does not tell whether it is changed on the way: it must
/// be signed too.
#[allow(dead_code)] // Only the computer uses it.
pub fn encrypt(key: &str, content: &[u8]) -> Vec<u8> {
    // The mask must never be the same for two different contents. As it depends on the content,
    // nobody can cause it, not even by answering in the place of the board.
    let parts = [b"zeroos encryption start\n", content];
    let start = &crypto::hmac_sha256(key.as_bytes(), &parts)[..START_SIZE];
    let mut encrypted = [start, content].concat();
    apply_mask(key, &mut encrypted);
    encrypted
}

pub fn decrypt(key: &str, encrypted: &[u8]) -> Vec<u8> {
    let mut content = encrypted.to_vec();
    apply_mask(key, &mut content);
    content.drain(..START_SIZE.min(encrypted.len()));
    content
}

/// Doing it twice leaves the content as it was. What is before it, the start, does not change.
fn apply_mask(key: &str, encrypted: &mut [u8]) {
    let Some((start, content)) = encrypted.split_at_mut_checked(START_SIZE) else {
        return;
    };
    for (index, block) in (0u64..).zip(content.chunks_mut(32)) {
        let parts = [b"zeroos encryption\n", &*start, &index.to_le_bytes()];
        let mask = crypto::hmac_sha256(key.as_bytes(), &parts);
        for (byte, mask) in block.iter_mut().zip(mask) {
            *byte ^= mask;
        }
    }
}

/// Tells whether a file can be a program, also in Lua. In particular, it cannot be in another directory.
pub fn is_program(name: &str) -> bool {
    is_program_name(without_extension(name)) && name.contains('.')
}

/// The name of a program, from that of its file.
pub fn without_extension(file: &str) -> &str {
    let native = file.strip_suffix(".elf");
    native.or(file.strip_suffix(".lua")).unwrap_or(file)
}

/// What runs of a program in Lua with a directory of its own.
pub const MAIN: &str = "main.lua";
/// Files that one can have, and directories inside others.
const MAX_SOURCES: usize = 256;
const MAX_DEPTH: usize = 8;

pub fn is_script(file: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("lua"))
}

/// Whether it can be the path of a file inside the directory of a program. The card may still refuse it.
pub fn is_source(path: &str) -> bool {
    let is_valid = |name: &str| !name.is_empty() && !name.starts_with('.');
    path.split('/').all(is_valid)
        && path.split('/').count() <= MAX_DEPTH
        && !path.contains(|letter: char| letter.is_control() || letter == '\\')
}

/// Puts the files of a program together, with their paths inside its directory: before each one there is a line with
/// its size and its path.
#[allow(dead_code)] // Only the computer uses it.
pub fn pack<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let mut packed = Vec::new();
    for (path, content) in files {
        packed.extend(format!("{} {path}\n", content.len()).bytes());
        packed.extend(content);
    }
    packed
}

/// The opposite, if they can be a program.
#[allow(dead_code)] // Only the board uses it.
pub fn unpack(mut packed: &[u8]) -> Result<Vec<(&str, &[u8])>, String> {
    let mut files: Vec<(&str, &[u8])> = Vec::new();
    while !packed.is_empty() {
        let end = packed.iter().position(|&byte| byte == b'\n');
        let line = end.and_then(|end| str::from_utf8(&packed[..end]).ok());
        let parts = line.and_then(|line| line.split_once(' '));
        let parts = parts.and_then(|(size, path)| Some((size.parse().ok()?, path)));
        let (size, path): (usize, _) = parts.ok_or("it is not complete")?;
        let rest = &packed[end.unwrap_or_default() + 1..];
        let (content, rest) = rest.split_at_checked(size).ok_or("it is not complete")?;
        if !is_source(path) {
            return Err(format!("{path}: not a valid name for a file"));
        }
        // The card does not tell capital letters apart.
        if files
            .iter()
            .any(|(other, _)| other.to_lowercase() == path.to_lowercase())
        {
            return Err(format!("{path}: it is twice"));
        }
        files.push((path, content));
        if files.len() > MAX_SOURCES {
            return Err(format!("it has more than {MAX_SOURCES} files"));
        }
        packed = rest;
    }
    match files
        .iter()
        .any(|(path, _)| path.eq_ignore_ascii_case(MAIN))
    {
        true => Ok(files),
        false => Err(format!("{MAIN} is missing")),
    }
}

/// The same as `is_program`, for an example or its source.
pub fn is_example(name: &str) -> bool {
    is_program(name) || name.strip_suffix(".rs").is_some_and(is_program_name)
}

/// Whether it can be the name of a program, without the extension.
pub fn is_program_name(name: &str) -> bool {
    let is_valid = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
    (1..=32).contains(&name.len()) && name.bytes().all(is_valid)
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Returns `None` unless there are exactly `N` bytes.
pub fn from_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let (pairs, rest) = text.as_chunks::<2>();
    if pairs.len() != N || !rest.is_empty() {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(pairs) {
        let digit = |digit: u8| char::from(digit).to_digit(16);
        *byte = (digit(pair[0])? << 4 | digit(pair[1])?) as u8;
    }
    Some(bytes)
}
