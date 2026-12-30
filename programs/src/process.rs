//! Engegar altres programes i esperar-los.

use crate::{Error, Handle, abi, call};
use alloc::{string::String, vec};

/// Programa engegat per aquest. Si es descarta, el programa continua igualment.
pub struct Child(Handle);

/// Com ha acabat un programa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exit {
    Code(i32),
    /// L'ha aturat el kernel, que ja n'ha escrit el motiu.
    Fault,
}

/// Engega un programa de la microSD, sense esperar que acabi. `arguments` és el text que
/// rebrà amb la funció `arguments`.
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
    /// Espera que acabi.
    pub fn wait(&self) -> Result<Exit, Error> {
        Ok(match call(abi::WAIT, [self.0.0, 0, 0, 0])? {
            abi::FAULTED => Exit::Fault,
            code => Exit::Code(code as u32 as i32),
        })
    }
}

/// Text amb què s'ha engegat aquest programa. És buit si l'ha engegat el kernel.
pub fn arguments() -> String {
    let mut buffer = vec![0; abi::MAX_TEXT];
    let address = buffer.as_mut_ptr() as usize;
    let size = call(abi::ARGUMENTS, [address, buffer.len(), 0, 0]).unwrap_or(0);
    buffer.truncate(size);
    String::from_utf8(buffer).unwrap_or_default()
}
