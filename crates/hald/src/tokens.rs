//! Virtual tokens: `hal_vt_` + 64 hex chars. Only the SHA-256 is stored; the
//! first 14 characters are kept as a display/revocation handle.

use sha2::{Digest, Sha256};

pub const PREFIX: &str = "hal_vt_";
const HANDLE_LEN: usize = PREFIX.len() + 7;

pub struct NewToken {
    pub secret: String,
    pub handle: String,
    pub hash: Vec<u8>,
}

pub fn generate() -> NewToken {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).expect("OS randomness");
    let secret = format!("{PREFIX}{}", hex(&raw));
    NewToken {
        handle: secret[..HANDLE_LEN].to_string(),
        hash: hash(&secret),
        secret,
    }
}

pub fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

pub fn looks_like_token(s: &str) -> bool {
    s.len() == PREFIX.len() + 64
        && s.starts_with(PREFIX)
        && s[PREFIX.len()..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_well_formed() {
        let a = generate();
        let b = generate();
        assert_ne!(a.secret, b.secret);
        assert!(looks_like_token(&a.secret));
        assert!(a.secret.starts_with(&a.handle));
        assert_eq!(a.hash, hash(&a.secret));
        assert!(!looks_like_token("sk-ant-api03-xyz"));
        assert!(!looks_like_token(&a.secret[..20]));
    }
}
