//! The time as the library of the programs has it, for the engine of the databases (see `file`).

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Time {
    /// Milliseconds since the start of 1970, in universal time.
    pub unix_ms: u64,
}
