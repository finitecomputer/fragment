//! An account's backup key (FIN-622, Paul's word 12-11): twelve words a
//! person saves when their account is made, the one way back in when
//! their passkeys are lost. Their browser makes an Ed25519 key of the
//! words (WebCrypto, door.js) on the door's own page; the door keeps the
//! public key alone (`Backup`), so its state recovers no one, and the
//! words never leave the browser.
//!
//! - **The words:** 16 random bytes and the first 4 bits of their SHA-256,
//!   11 bits a word from BIP-39's English list (`WORDS`, the list as BIP-39
//!   publishes it: SHA-256 2f5eed53…dbda). Nothing else of BIP-39 is used.
//! - **The key:** its Ed25519 seed is the SHA-256 of `SEED_DOMAIN` and the
//!   16 bytes. 128 random bits need no stretching, so guessing is no way
//!   in, and recovery needs no limit on tries.
//! - **What it signs** (`message`): `fragment backup key v1`, the purpose
//!   (`Purpose`), and the SHA-256 of the ceremony's flow token, a line
//!   each. A flow is sealed by this door and answers once (passkeys.rs),
//!   so a signature answers one ceremony, for one purpose.
//!
//! The key is the person's second signer for the release policy of the
//! provable milestone (FIN-622); that signing, `fragment release policy
//! v1`, is not built here.

use ring::signature::{Ed25519KeyPair, KeyPair as _, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// BIP-39's English list: 2048 words, one a line.
pub const WORDS: &str = include_str!("bip39-english.txt");
/// Words in a backup key.
pub const WORD_COUNT: usize = 12;
/// What the seed hashes before the words' bytes.
pub const SEED_DOMAIN: &[u8] = b"fragment backup key v1 seed\n";
/// The first line of everything a backup key signs.
pub const SIGNED_DOMAIN: &str = "fragment backup key v1";

/// An account's backup key, as the door keeps it: its public key and when
/// it was made. Nothing secret.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    /// The Ed25519 public key, 64 hex.
    pub public_key: String,
    pub made_at_s: i64,
}

impl Backup {
    /// Its public key's bytes, if it is one (a state file is checked by
    /// this as it loads).
    pub fn key(&self) -> Option<[u8; 32]> {
        public_key_of(&self.public_key)
    }
}

/// What a backup key's signature is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A new account's key, kept with its first passkey.
    Enroll,
    /// A lost passkey's account, its passkeys replaced by a new one.
    Recover,
    /// New words for an account, approved by one of its passkeys.
    Replace,
}

impl Purpose {
    fn word(self) -> &'static str {
        match self {
            Purpose::Enroll => "enroll",
            Purpose::Recover => "recover",
            Purpose::Replace => "replace",
        }
    }
}

/// What a backup key signs for `purpose` in the flow whose token is
/// `flow`.
pub fn message(purpose: Purpose, flow: &str) -> String {
    format!("{SIGNED_DOMAIN}\n{}\n{}", purpose.word(), hex::encode(Sha256::digest(flow.as_bytes())))
}

/// What a browser sends of a backup key: its signature of `message`, and,
/// for a key the door is to keep, its public key (both hex).
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Offered {
    #[serde(default)]
    pub public_key: Option<String>,
    pub signature: String,
}

/// 64 hex as a public key's 32 bytes.
pub fn public_key_of(hex_key: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(hex_key).ok()?;
    bytes.try_into().ok()
}

/// Whether `signature` (hex) is `public_key`'s of `message(purpose, flow)`.
pub fn verify(public_key: &[u8; 32], purpose: Purpose, flow: &str, signature: &str) -> bool {
    let Ok(sig) = hex::decode(signature) else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, public_key).verify(message(purpose, flow).as_bytes(), &sig).is_ok()
}

fn list() -> impl Iterator<Item = &'static str> {
    WORDS.lines()
}

/// The words of 16 bytes: their 128 bits, then the checksum's 4, 11 bits
/// a word.
pub fn words_of(entropy: &[u8; 16]) -> String {
    let words: Vec<&str> = list().collect();
    let check = Sha256::digest(entropy)[0] >> 4;
    let bit = |i: usize| -> usize { usize::from(if i < 128 { entropy[i / 8] >> (7 - i % 8) & 1 } else { check >> (131 - i) & 1 }) };
    (0..WORD_COUNT).map(|w| words[(0..11).fold(0, |at, b| at << 1 | bit(w * 11 + b))]).collect::<Vec<_>>().join(" ")
}

/// The 16 bytes twelve words stand for, if they are a backup key's: each
/// word BIP-39's, their checksum right. Case and spaces aside.
pub fn entropy_of(words: &str) -> Option<[u8; 16]> {
    let typed: Vec<String> = words.split_whitespace().map(str::to_ascii_lowercase).collect();
    if typed.len() != WORD_COUNT {
        return None;
    }
    let mut bits = Vec::with_capacity(WORD_COUNT * 11);
    for w in &typed {
        let index = list().position(|l| l == w)?;
        bits.extend((0..11).rev().map(|b| index >> b & 1 == 1));
    }
    let mut entropy = [0u8; 16];
    for (i, _) in bits[..128].iter().enumerate().filter(|(_, on)| **on) {
        entropy[i / 8] |= 1 << (7 - i % 8);
    }
    let check = bits[128..].iter().fold(0u8, |at, &on| at << 1 | u8::from(on));
    (Sha256::digest(entropy)[0] >> 4 == check).then_some(entropy)
}

/// The key twelve words stand for, if they are a backup key's.
pub fn key_of(words: &str) -> Option<Ed25519KeyPair> {
    let entropy = entropy_of(words)?;
    let mut h = Sha256::new();
    h.update(SEED_DOMAIN);
    h.update(entropy);
    Ed25519KeyPair::from_seed_unchecked(&h.finalize()).ok()
}

/// A key's public half, as the door keeps it (64 hex).
pub fn public_hex(key: &Ed25519KeyPair) -> String {
    hex::encode(key.public_key().as_ref())
}

/// `key`'s signature (hex) of `message(purpose, flow)`, as a browser makes
/// it.
pub fn sign(key: &Ed25519KeyPair, purpose: Purpose, flow: &str) -> String {
    hex::encode(key.sign(message(purpose, flow).as_bytes()).as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: the list is BIP-39's as published, 2048 words.
    #[test]
    fn the_list_is_bip39s() {
        assert_eq!(hex::encode(Sha256::digest(WORDS.as_bytes())), "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda");
        assert_eq!(list().count(), 2048);
    }

    // Goal: words read back as the bytes they stand for, and as BIP-39's
    // own published vectors say (Trezor's test vectors, 128-bit ones);
    // a wrong word, a wrong count, or a checksum that doesn't hold reads
    // as no key.
    #[test]
    fn words_read_back_as_their_bytes() {
        for (bytes, words) in [
            ("00000000000000000000000000000000", "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"),
            ("7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f", "legal winner thank year wave sausage worth useful legal winner thank yellow"),
            ("80808080808080808080808080808080", "letter advice cage absurd amount doctor acoustic avoid letter advice cage above"),
            ("ffffffffffffffffffffffffffffffff", "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong"),
            ("9e885d952ad362caeb4efe34a8e91bd2", "ozone drill grab fiber curtain grace pudding thank cruise elder eight picnic"),
        ] {
            let entropy: [u8; 16] = hex::decode(bytes).unwrap().try_into().unwrap();
            assert_eq!(words_of(&entropy), words, "{bytes}");
            assert_eq!(entropy_of(words), Some(entropy), "{words}");
            assert_eq!(entropy_of(&format!("  {}\n", words.to_uppercase())), Some(entropy), "case and spaces aside");
        }
        for _ in 0..200 {
            let entropy: [u8; 16] = crate::codes::random_code()[..16].try_into().unwrap();
            assert_eq!(entropy_of(&words_of(&entropy)), Some(entropy));
        }
        let good = "legal winner thank year wave sausage worth useful legal winner thank yellow";
        for bad in [
            "legal winner thank year wave sausage worth useful legal winner thank year",
            "legal winner thank year wave sausage worth useful legal winner thank",
            "legal winner thank year wave sausage worth useful legal winner thank yellow yellow",
            "legal winner thank year wave sausage worth useful legal winner thank yelow",
            "",
        ] {
            assert_eq!(entropy_of(bad), None, "{bad:?}");
        }
        assert!(entropy_of(good).is_some());
    }

    // Goal: a signature answers its own purpose and flow, by its own key.
    // Invalid: another purpose, another flow, another key, a bad hex, a
    // signature cut short. The same words always make the same key.
    #[test]
    fn a_signature_answers_its_purpose_and_flow() {
        let words = words_of(&[7; 16]);
        let key = key_of(&words).unwrap();
        let public = public_key_of(&public_hex(&key)).unwrap();
        assert_eq!(public_hex(&key_of(&words).unwrap()), public_hex(&key), "the same words, the same key");
        let sig = sign(&key, Purpose::Recover, "flow-a");
        assert!(verify(&public, Purpose::Recover, "flow-a", &sig));
        assert!(!verify(&public, Purpose::Enroll, "flow-a", &sig), "another purpose");
        assert!(!verify(&public, Purpose::Recover, "flow-b", &sig), "another flow");
        let other = public_key_of(&public_hex(&key_of(&words_of(&[8; 16])).unwrap())).unwrap();
        assert!(!verify(&other, Purpose::Recover, "flow-a", &sig), "another key");
        assert!(!verify(&public, Purpose::Recover, "flow-a", "zz"), "not hex");
        assert!(!verify(&public, Purpose::Recover, "flow-a", &sig[..64]), "cut short");
        assert_eq!(message(Purpose::Enroll, "x"), format!("fragment backup key v1\nenroll\n{}", hex::encode(Sha256::digest(b"x"))));
        assert_eq!(public_key_of("ab"), None);
        assert_eq!(public_key_of(&"zz".repeat(32)), None);
    }
}
