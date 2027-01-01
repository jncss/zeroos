//! Pieces of cryptography, for protocols that the library does not have. For a connection with a server
//! that speaks TLS there is [`crate::tls`], which has everything that is needed: joining these pieces is
//! easy to do wrong, and then there is no sign of it.
//!
//! They have been compared with other implementations, but no expert has reviewed them. Where something is
//! secret, how long they take does not depend on it.

pub mod ed25519;
pub mod ml_kem;

pub use crate::tls::{
    cipher::{Aes128Counter, Cipher, Nonce, TAG_SIZE, chacha20, poly1305},
    crypto::{hmac_sha256, is_equal, sha256},
    hash::sha512,
};

/// Agreement on a key with someone else, each one with their secret and the public part of the other.
pub mod x25519 {
    pub use crate::tls::x25519::{public_key, shared_key};
}

/// Keys of the curve P-256, to sign and to agree on a key.
pub mod p256 {
    pub use crate::tls::p256::{PrivateKey, signature_to_der};
}
