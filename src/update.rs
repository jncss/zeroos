//! Who can update the board over the network, control its programs, see and change what they have
//! saved, and read its messages: whoever knows the key in `settings.txt`.
//!
//! The key never travels. The board gives a number, and each request is signed with the key,
//! that number and the content. A number is only valid for one request, so an old one cannot
//! be repeated. Requests that only read have a number of their own, so that looking at the
//! messages does not spoil an update that is on its way. The settings, which have the password of the Wi-Fi network, are also encrypted.
//!
//! The program for the computer (`tools/board.rs`) also uses this file.

use crate::crypto;
use alloc::{format, string::String, vec::Vec};

/// Largest file. For the kernel, it is what is set aside for it on the card.
pub const MAX_SIZE: usize = 1 << 20;

/// How much of a file is read at once.
pub const PIECE_SIZE: usize = 256 << 10;

/// Size of what goes before something encrypted.
const START_SIZE: usize = 16;

pub type Number = [u8; 16];
pub type Signature = [u8; 32];

/// What is asked for. It is part of the signature, so that one cannot be used as another.
#[derive(Clone, Copy, PartialEq)]
pub enum Action<'a> {
    Install,
    Confirm,
    /// Write a program, whose file has this name.
    Program(&'a str),
    /// The same, but in the directory of the examples, where it is not started.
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

/// Tells whether a file can be a program. In particular, it cannot be in another directory.
pub fn is_program(name: &str) -> bool {
    name.strip_suffix(".elf").is_some_and(is_program_name)
}

/// The same, without the extension.
pub fn is_program_name(name: &str) -> bool {
    let is_valid = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
    (1..=32).contains(&name.len()) && name.bytes().all(is_valid)
}

pub struct Guard {
    key: String,
    random: fn() -> Option<Number>,
    /// Different each time the board starts, so that whoever is updating it can tell.
    start: Number,
    /// The one that the next request must use. Without it, no request is accepted.
    number: Option<Number>,
    /// The same, for the requests that only read.
    read_number: Option<Number>,
}

impl Guard {
    /// Returns `None` if there are no random numbers: without them it would not be secure.
    pub fn new(key: &str, random: fn() -> Option<Number>) -> Option<Self> {
        Some(Self {
            key: key.into(),
            random,
            start: random()?,
            number: random(),
            read_number: random(),
        })
    }

    /// Lines that tell how to make the next request.
    pub fn status(&self) -> String {
        let hex = |number: Option<Number>| number.map(|number| to_hex(&number));
        format!(
            "start={}\nnumber={}\nread_number={}\n",
            to_hex(&self.start),
            hex(self.number).unwrap_or_default(),
            hex(self.read_number).unwrap_or_default()
        )
    }

    /// Checks a request. If it is correct, the number cannot be used again.
    pub fn check(&mut self, action: Action, content: &[u8], signature: &Signature) -> bool {
        let current = match action.is_read() {
            true => &mut self.read_number,
            false => &mut self.number,
        };
        let Some(number) = current else {
            return false;
        };
        let expected = sign(&self.key, action, number, content);
        let is_valid = crypto::is_equal(&expected, signature);
        if is_valid {
            *current = (self.random)();
        }
        is_valid
    }

    pub fn decrypt(&self, encrypted: &[u8]) -> Vec<u8> {
        decrypt(&self.key, encrypted)
    }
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
