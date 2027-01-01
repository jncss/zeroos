//! How the page and the board agree on the keys of a session.
//!
//! Each end has a pair of keys, and only sends the public one: with its own secret, each one works out
//! the same number, which nobody who only listens can get (X25519). Everything comes from that number and
//! from the password, so what has been recorded is no good for trying out passwords, nor can it be
//! decrypted if the password is found out later.
//!
//! `admin/app/board.js` does the same at the other end.

use crate::{crypto::hmac_sha256, x25519};

/// The pair of the board. It is only in memory, and there is another one after each start.
pub struct Pair {
    secret: [u8; 32],
    pub public: [u8; 32],
}

/// What both ends get.
pub struct Agreement {
    /// What the browser sends, to prove that it knows the password, and what the board answers.
    pub browser_proof: [u8; 32],
    pub board_proof: [u8; 32],
    pub signing_key: [u8; 32],
    pub encryption_key: [u8; 32],
}

impl Pair {
    pub fn new(secret: [u8; 32]) -> Self {
        Self {
            secret,
            public: x25519::public_key(&secret),
        }
    }

    /// `password_key` comes from the password, `nonce` is what the board has given to sign in, and
    /// `browser` is the public key of the browser. `None` if that key gives the same to everybody.
    pub fn agree(
        &self,
        password_key: &[u8; 32],
        user: &str,
        nonce: &[u8],
        browser: &[u8; 32],
    ) -> Option<Agreement> {
        let shared = x25519::shared_key(&self.secret, browser)?;
        let parts: [&[u8]; 5] = [b"exchange\n", nonce, &self.public, browser, &shared];
        let key = hmac_sha256(password_key, &parts);
        Some(Agreement {
            browser_proof: hmac_sha256(&key, &[b"login\n", user.as_bytes()]),
            board_proof: hmac_sha256(&key, &[b"board"]),
            signing_key: hmac_sha256(&key, &[b"signature"]),
            encryption_key: hmac_sha256(&key, &[b"encryption"]),
        })
    }
}
