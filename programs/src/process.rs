//! Starting other programs and waiting for them.

use crate::{Error, Handle, abi, call};
use alloc::{string::String, vec};

/// Program started by this one. If it is dropped, the program goes on anyway.
pub struct Child(Handle);

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exit {
    Code(i32),
    /// The kernel stopped it, and has already printed the reason.
    Fault,
}

/// Starts a program from the microSD card, without waiting for it to end. `arguments` is
/// the text it will get with the `arguments` function.
pub fn start(path: &str, arguments: &str) -> Result<Child, Error> {
    let values = [
        path.as_ptr() as usize,
        path.len(),
        arguments.as_ptr() as usize,
        arguments.len(),
    ];
    call(abi::START, values).map(|number| Child(Handle(number)))
}

impl Child {
    /// Waits for it to end.
    pub fn wait(&self) -> Result<Exit, Error> {
        Ok(match call(abi::WAIT, [self.0.0, 0, 0, 0])? {
            abi::FAULTED => Exit::Fault,
            code => Exit::Code(code as u32 as i32),
        })
    }
}

/// Text this program was started with. It is empty if the kernel started it.
pub fn arguments() -> String {
    let mut buffer = vec![0; abi::MAX_TEXT];
    let address = buffer.as_mut_ptr() as usize;
    let size = call(abi::ARGUMENTS, [address, buffer.len(), 0, 0]).unwrap_or(0);
    buffer.truncate(size);
    String::from_utf8(buffer).unwrap_or_default()
}
