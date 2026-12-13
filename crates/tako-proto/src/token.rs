//! Agent tokens. The daemon gives each agent session a `TAKO_TOKEN` (32 random bytes as 64 hex
//! characters) and stores only its sha-256; a caller proves the session by sending the token,
//! which is hashed and compared in constant time.

use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

/// Random bytes in a token.
pub const TOKEN_BYTES: usize = 32;

/// The token text for `bytes`.
#[must_use]
pub fn encode(bytes: &[u8; TOKEN_BYTES]) -> String {
    hex::encode(bytes)
}

/// The stored form of a token: its sha-256 as lower-case hex.
#[must_use]
pub fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Whether `token` hashes to `stored`, compared in constant time. A stored value that isn't a
/// sha-256 in hex never matches.
#[must_use]
pub fn verify(token: &str, stored: &str) -> bool {
    let Ok(stored) = hex::decode(stored) else {
        return false;
    };
    let got = Sha256::digest(token.as_bytes());
    stored.len() == got.len() && bool::from(got.as_slice().ct_eq(&stored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_verify_against_their_hash_only() {
        let token = encode(&[7; TOKEN_BYTES]);
        assert_eq!(token.len(), 64);
        let stored = hash(&token);
        assert_eq!(stored.len(), 64);
        assert!(verify(&token, &stored));
        assert!(!verify("other", &stored));
        assert!(!verify(&token, "not hex"));
        assert!(!verify(&token, ""));
        assert!(!verify(&token, &stored[..62]));
    }
}
