//! System calls. This file is used by both the kernel and the programs.
//!
//! They are made with `svc #0`: the call number goes in x8 and the arguments, from x0
//! onwards. The result comes back in x0, and the other registers do not change. If the call
//! fails, the result is an `Error`.
//!
//! Texts are UTF-8 and are passed as two arguments: address and size. Paths are separated by `/`,
//! and start at the root of the microSD card if they start with `/`, or in the directory of the
//! program otherwise: `/data/hello` for `/programs/hello.elf`. It can only write
//! there and in two directories that all of them share: `/shared`, and `/tmp`, which is emptied when the
//! board starts. A program that is not in `/programs` uses the one of the program that starts it. Some
//! paths cannot be used: see `Error::Forbidden`.
//!
//! Files, directories, started programs, connections, ports, pins, and I2C and SPI devices are
//! identified by a number given by the kernel, which is valid until `CLOSE` is called or the program ends.

use core::fmt;

/// Version of the system calls. It goes up when one is added or changes, so that a program that needs
/// it is not started by an older kernel. Each program carries the one it was built for.
pub const VERSION: u32 = 7;
/// The oldest one that still works. It only goes up when something that programs already use changes or
/// is removed.
pub const OLDEST_VERSION: u32 = 1;
/// That of the programs that do not carry any, as they are from before there were versions.
pub const UNMARKED_VERSION: u32 = 1;
/// Who the version belongs to, in the ELF note that has it, and the type of the note.
pub const NOTE_OWNER: [u8; 8] = *b"ZeroOS\0\0";
pub const NOTE_TYPE: u32 = 1;

/// Ends the program. x0: exit code, 0 if everything went well.
pub const EXIT: usize = 0;
/// Writes a text to the console. x0, x1: text. Returns the bytes written, which are never
/// more than `MAX_WRITE`.
pub const WRITE: usize = 1;
/// Puts the program to sleep. x0: milliseconds.
pub const SLEEP_MS: usize = 2;
/// Returns how many milliseconds the board has been running.
pub const UPTIME_MS: usize = 3;
/// Copies the text the program was started with. x0, x1: where, and how much fits. Returns
/// the total size of the text, even if it does not fit.
pub const ARGUMENTS: usize = 4;

/// Allocates memory. x0: bytes. Returns the address, a multiple of 64 KiB, of a region full
/// of zeros and rounded up to 4 KiB pages.
pub const ALLOCATE: usize = 5;
/// Gives back a whole memory region. x0: the address returned by `ALLOCATE`.
pub const FREE: usize = 6;

/// Opens a file. x0, x1: path. Returns the number.
pub const OPEN_FILE: usize = 7;
/// Opens a directory. x0, x1: path. Returns the number. The content is read as if it were
/// a file, one entry after another. Each one has: size (8 bytes), 1 if it is a directory
/// or 0 if not (1 byte), size of the name (2 bytes), date (8 bytes), only if x2 is 1, and name. Numbers
/// are little-endian. The date is that of the last change, in seconds since the start of 1970 and universal
/// time, or 0 if it is not known.
pub const OPEN_DIRECTORY: usize = 8;
/// Returns the size of the content. x0: number of a file or directory.
pub const SIZE: usize = 9;
/// Reads a chunk. x0: number of a file or directory; x1: starting position; x2, x3: where
/// to copy it, and how many bytes. Returns the bytes read, which are never more than
/// `MAX_READ`. 0 means that there are no more.
pub const READ: usize = 10;

/// Starts another program. x0, x1: path; x2, x3: text it will get with `ARGUMENTS`.
/// Returns the number, without waiting for it to end.
pub const START: usize = 11;
/// Waits for a program to end. x0: number. Returns the exit code, of 32 bits, or
/// `FAULTED` if the kernel stopped it.
pub const WAIT: usize = 12;
/// Forgets a number. x0: number. If it belongs to a program, it does not stop it. If it
/// belongs to a connection, it ends once everything has been sent. If it belongs to a port, the
/// connections that have not been accepted end too. If it belongs to a pin, it is an input again.
pub const CLOSE: usize = 13;

/// Waits until the board is connected to the network. x0: maximum wait, in milliseconds.
/// Returns its IPv4 address: 192.168.1.50 is 0xC0A80132.
pub const ADDRESS: usize = 14;
/// Looks up the address of an internet name. x0, x1: name; if it is already an address, it
/// is returned as it is.
pub const RESOLVE: usize = 15;
/// Opens a TCP connection. x0: address; x1: port; x2: 0 to wait until the other end accepts it, or 1 not to:
/// `WAIT_ANY` will say `CAN_SEND` when it has accepted or refused it, and then `SEND` tells which. Returns
/// the number.
pub const CONNECT: usize = 16;
/// Sends data. x0: number of a connection; x1, x2: data. Waits until there is room for a
/// part at least, and returns how many bytes will be sent, which are never more than
/// `MAX_READ`. They may still not arrive, if the connection is lost.
pub const SEND: usize = 17;
/// Waits for data to arrive. x0: number of a connection; x1, x2: where to copy it, and how
/// many bytes; x3: maximum wait, in milliseconds. Returns the bytes received, which are
/// never more than `MAX_READ`. 0 means that the other end will not send anything else.
pub const RECEIVE: usize = 18;

/// Lets others open TCP connections to a port of the board. x0: port, less than 49152. Returns
/// the number. It works without a network too, and it is not lost with it.
pub const LISTEN: usize = 19;
/// Waits until somebody opens a connection. x0: number of a port; x1: maximum wait, in
/// milliseconds. Returns the number of the connection.
pub const ACCEPT: usize = 20;
/// Returns who is at the other end of a connection. x0: number. The address is as in `ADDRESS`,
/// and the port is in the 16 bits above it.
pub const REMOTE: usize = 21;

/// Reserves a pin of the 40-pin connector, or `BOARD_LED`. x0: GPIO number, from 2 to 13 or from 16
/// to 27; x1: one of the following modes. Returns the number.
pub const OPEN_PIN: usize = 22;
/// Returns the level of a pin: 1 if it is high or 0 if it is low. x0: number.
pub const READ_PIN: usize = 23;
/// Changes the level of an output. x0: number; x1: 1 for high or 0 for low.
pub const WRITE_PIN: usize = 24;

/// Saves a file, or replaces it with another one. x0, x1: path; x2, x3: whole content, which can be
/// `MAX_SAVE` at most. If the power is cut, there will be either the old file or the new one. If a
/// program has the old one open, it cannot read it any more.
pub const WRITE_FILE: usize = 25;
/// Adds something to the end of a file, or creates it. The arguments are as in `WRITE_FILE`. If the
/// power is cut, all of it will be there or nothing.
pub const APPEND_FILE: usize = 26;
/// Removes a file. x0, x1: path.
pub const REMOVE_FILE: usize = 27;

/// Waits until the board knows the time. x0: maximum wait, in milliseconds. Returns the
/// milliseconds since the start of 1970, in universal time.
pub const TIME: usize = 28;
/// Converts a time to the time zone of the board. x0: seconds since the start of 1970, in universal
/// time. Returns the same moment in the local one.
pub const LOCAL_TIME: usize = 29;

/// Reserves a device connected through I2C. x0: address, from 0x08 to 0x77; x1: one of the following
/// speeds. Returns the number. GPIO 2 and 3 cannot be used as pins meanwhile.
pub const OPEN_I2C: usize = 30;
/// Sends bytes to a device and then, without leaving the bus, receives others. x0: number; x1: where
/// the ones to send are, and where to copy the others; x2: how many are sent; x3: how many are
/// received. Either can be 0, but not both. They can be `MAX_TRANSFER` at most, and if there are
/// both, only `MAX_REQUEST` can be sent. The error is `NotFound` if the device does not answer or
/// rejects something, and `Timeout` if it holds the bus.
pub const TRANSFER_I2C: usize = 31;

/// 100 kHz, which all devices support, and 400 kHz.
pub const I2C_STANDARD: usize = 0;
pub const I2C_FAST: usize = 1;
pub const MAX_TRANSFER: usize = 4096;
pub const MAX_REQUEST: usize = 15;

/// Reserves a device connected through SPI. x0: 0 or 1, which are chosen with GPIO 8 and 7; x1:
/// highest frequency, in Hz, from `MIN_SPI_FREQUENCY` to `MAX_SPI_FREQUENCY`; x2: mode, from 0 to 3.
/// Returns the number. That pin and GPIO 9, 10 and 11 cannot be used for anything else meanwhile.
pub const OPEN_SPI: usize = 32;
/// Sends bytes to a device, and replaces them with those that it sends at the same time. x0: number;
/// x1, x2: where they are, and how many, from 1 to `MAX_TRANSFER`.
pub const TRANSFER_SPI: usize = 33;

pub const MIN_SPI_FREQUENCY: usize = 100_000;
pub const MAX_SPI_FREQUENCY: usize = 50_000_000;

/// Reserves a pin whose level goes up and down by itself. x0: GPIO number: 12 or 18, which cannot be
/// used at once, or 13 or 19, which cannot either; x1: times per second, from 1 to
/// `MAX_PWM_FREQUENCY`. Returns the number. It is low until `WRITE_PWM` is called.
pub const OPEN_PWM: usize = 34;
/// Changes how much of the time it is high. x0: number; x1, x2: x1 out of every x2.
pub const WRITE_PWM: usize = 35;

pub const MAX_PWM_FREQUENCY: usize = 100_000;

/// Gets random bytes, good for keys. x0, x1: where to copy them, and how many, which can be
/// `MAX_RANDOM` at most. The error is `Timeout` if the generator of the chip does not work.
pub const RANDOM: usize = 36;

/// Waits until something can be done with any of several connections and ports. x0, x1: a list, and how
/// many it has, which can be `MAX_HANDLES` at most; x2: maximum wait, in milliseconds. Each one takes up
/// 4 bytes, little-endian: its number, and `CAN_RECEIVE`, `CAN_SEND` or both, which are replaced with
/// what can be done. Returns how many of them can do something: 0 if the time is over.
pub const WAIT_ANY: usize = 37;

/// `RECEIVE` would not wait, as something has arrived or nothing else will. With a port, somebody is
/// waiting for `ACCEPT`.
pub const CAN_RECEIVE: u32 = 1 << 16;
/// `SEND` would not wait, as there is room or the connection has been lost or refused. Not for ports.
pub const CAN_SEND: u32 = 1 << 17;

/// Gives another name to a file, or takes it to another directory, among those where the program can write.
/// x0, x1: path; x2, x3: new path. If there is a file with the new one, it is replaced. Directories can
/// be renamed inside `/shared`, but they do not replace anything.
pub const RENAME: usize = 38;
/// Creates a directory inside `/shared`. x0, x1: path. Returns 1, or 0 if it already existed.
pub const CREATE_DIRECTORY: usize = 39;
/// Removes an empty directory of `/shared`. x0, x1: path.
pub const REMOVE_DIRECTORY: usize = 40;
/// Tells what a file or directory is. x0, x1: path; x2: where to copy its size, its date and whether it is a
/// directory, as in `OPEN_DIRECTORY` but with 8 bytes for each one.
pub const FILE_INFO: usize = 41;
/// Returns how many bytes can still be saved in `/shared`, if x0 is 0, or all those that the card has,
/// if it is 1. The first time, it takes a moment.
pub const CARD_SPACE: usize = 42;

/// Gives the board another name on the local network, besides its own. x0, x1: the name, such as
/// `lamp.local`, or `lamp` alone. Returns a number, and the board answers to the name until `CLOSE` is called
/// or the program ends. If another device has it, the board waits for it to be free. The error is `InUse` if
/// another program has asked for it.
pub const ADD_NAME: usize = 43;

/// Opens a file to change it in place, or creates it. x0, x1: path, among those where the program can write.
/// Returns the number, which is also good for `SIZE` and `READ`. Several programs can have the same file
/// open, and each one sees at once what the others do. If it is replaced with another one or removed, the
/// error is `NotFound` from then on.
pub const EDIT_FILE: usize = 44;
/// Writes over a part of a file, and makes it longer if it does not fit. x0: number of a file opened with
/// `EDIT_FILE`; x1: where to start, which cannot be after the end; x2, x3: content, which can be `MAX_SAVE` at
/// most. When it returns, it is on the card. If the power is cut before, what was there may have changed only in
/// part, in blocks of 512 bytes; what is added at the end, will be there whole or not at all. The date
/// of the file only changes with its size.
pub const WRITE_AT: usize = 45;
/// Makes a file shorter, or longer with zeros. x0: number of a file opened with `EDIT_FILE`; x1: size,
/// which can be `MAX_SAVE` more than the one it has at most.
pub const SET_SIZE: usize = 46;
/// Takes a file, so that the programs that do the same do not get in the way of each other. It does not stop those
/// that do not ask for it. x0: number of a file opened with `EDIT_FILE`; x1: one of the following; x2: maximum
/// wait, in milliseconds. They are attended to in the order in which they ask. It is also left when the number is
/// closed or the program ends, whatever the reason. To change from one to another, it has to be left before:
/// otherwise, the error is `Invalid`.
pub const LOCK_FILE: usize = 47;

/// Leaves it.
pub const LOCK_NONE: usize = 0;
/// To read: others can read it at the same time, but nobody can write.
pub const LOCK_READ: usize = 1;
/// To write: nobody else has it.
pub const LOCK_WRITE: usize = 2;

/// Input, without any resistor or with one inside the chip.
pub const PIN_INPUT: usize = 0;
pub const PIN_PULL_UP: usize = 1;
pub const PIN_PULL_DOWN: usize = 2;
/// Output, with its first level.
pub const PIN_LOW: usize = 3;
pub const PIN_HIGH: usize = 4;
/// GPIO number of the green LED of the board. It can only be an output, and high turns it on.
pub const BOARD_LED: u32 = 29;

/// What is written in a single call comes out together, not mixed with anything else.
pub const MAX_WRITE: usize = 256;
pub const MAX_READ: usize = 32 << 10;
/// It takes the chip some time to make them.
pub const MAX_RANDOM: usize = 256;
/// What can be saved at once.
pub const MAX_SAVE: usize = 1 << 20;
/// Maximum size of paths and arguments.
pub const MAX_TEXT: usize = 1024;
/// Numbers a program can have in use at the same time.
pub const MAX_HANDLES: usize = 64;

pub const FAULTED: usize = 1 << 32;

/// Why a call failed. The first one is represented by `usize::MAX`, the second one by
/// `usize::MAX - 1`, and so on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    /// The call does not exist or some argument is wrong.
    Invalid,
    NotFound,
    NotAFile,
    NotADirectory,
    /// The microSD card cannot be read, or its file system is damaged.
    Card,
    NoMemory,
    NotExecutable,
    /// There are too many programs running, or too many numbers or connections in use.
    TooMany,
    /// The board is not connected to the network, or there is no way to that address.
    Unreachable,
    Timeout,
    /// The other end does not accept the connection, or the name server the question.
    Refused,
    /// The connection has been lost.
    Lost,
    /// Programs cannot open `system`, the directories of other programs in `data`, anything whose
    /// name starts with a dot, the settings, nor the pins that the board needs. They can only write
    /// files in their own directory, in `/tmp` and in `/shared`, where any name can be read. The settings of the board can also take away from a program the
    /// network, the pins, or everything on the card but its own directory.
    Forbidden,
    /// Another program, or the kernel, already uses the port, the pin or the I2C device.
    InUse,
    /// There is no space left on the card, or the program has saved too much: 256 files or 64 MiB.
    Full,
    /// The other end of an encrypted connection has not proved that it is who it should be. It is the
    /// library that finds it out, not the kernel.
    Untrusted,
    /// There is something with the new name that cannot be replaced.
    Exists,
    /// The directory has something inside.
    NotEmpty,
}

// Each side only uses a part of it.
#[allow(dead_code)]
impl Error {
    const ALL: [Self; 18] = [
        Self::Invalid,
        Self::NotFound,
        Self::NotAFile,
        Self::NotADirectory,
        Self::Card,
        Self::NoMemory,
        Self::NotExecutable,
        Self::TooMany,
        Self::Unreachable,
        Self::Timeout,
        Self::Refused,
        Self::Lost,
        Self::Forbidden,
        Self::InUse,
        Self::Full,
        Self::Untrusted,
        // Only the calls of version 5 give these: an older program would not know that they are errors.
        Self::Exists,
        Self::NotEmpty,
    ];

    /// The value of x0 for a result.
    pub fn encode(result: Result<usize, Self>) -> usize {
        result.unwrap_or_else(|error| usize::MAX - error as usize)
    }

    /// Undoes `encode`.
    pub fn decode(value: usize) -> Result<usize, Self> {
        match Self::ALL.get(usize::MAX - value) {
            Some(&error) => Err(error),
            None => Ok(value),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Error::Invalid => "the call is not valid",
            Error::NotFound => "not found",
            Error::NotAFile => "it is not a file",
            Error::NotADirectory => "it is not a directory",
            Error::Card => "the microSD card cannot be read or written",
            Error::NoMemory => "not enough memory",
            Error::NotExecutable => "it is not a valid program",
            Error::TooMany => "too many of them open or running",
            Error::Unreachable => "there is no network, or no way to get there",
            Error::Timeout => "there is no answer",
            Error::Refused => "the other end refuses it",
            Error::Lost => "the connection has been lost",
            Error::Forbidden => "the program is not allowed to use it",
            Error::InUse => "it is already in use",
            Error::Full => "there is no space left for it",
            Error::Untrusted => "the server cannot prove who it is",
            Error::Exists => "there is already something with that name",
            Error::NotEmpty => "the directory is not empty",
        })
    }
}
