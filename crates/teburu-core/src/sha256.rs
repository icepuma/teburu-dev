//! SHA-256 helpers backed by the `sha2` crate (ADR-0015).
//!
//! Teburu uses SHA-256 for deterministic identifier derivation and content
//! addressing. This module is the single hashing helper owner in the workspace;
//! other crates call these helpers instead of depending on a hash crate directly.

use sha2::{Digest, Sha256 as InnerSha256};

/// Size of a SHA-256 digest in bytes.
pub const DIGEST_LEN: usize = 32;

/// Streaming SHA-256 hasher.
///
/// A thin wrapper over [`sha2::Sha256`] that keeps an ergonomic chained
/// [`update`](Self::update) API and fixed-size digest arrays.
///
/// # Examples
///
/// ```
/// use teburu_core::sha256::{Sha256, sha256};
///
/// let one_shot = sha256(b"abc");
/// let mut hasher = Sha256::new();
/// hasher.update(b"a").update(b"bc");
/// assert_eq!(hasher.finalize(), one_shot);
/// ```
#[derive(Debug, Clone)]
pub struct Sha256(InnerSha256);

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Creates a new SHA-256 hasher initialized to the standard IV.
    #[must_use]
    pub fn new() -> Self {
        Self(InnerSha256::new())
    }

    /// Feeds `data` into the hasher and returns `&mut self` for chaining.
    pub fn update(&mut self, data: &[u8]) -> &mut Self {
        Digest::update(&mut self.0, data);
        self
    }

    /// Finalizes the hash and returns the 32-byte digest.
    #[must_use]
    pub fn finalize(self) -> [u8; DIGEST_LEN] {
        self.0.finalize().into()
    }

    /// Finalizes the hash and returns the digest as 64 lowercase hexadecimal characters.
    #[must_use]
    pub fn finalize_hex(self) -> String {
        encode_hex(&self.finalize())
    }
}

/// Computes the SHA-256 digest of `data` in one shot.
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; DIGEST_LEN] {
    InnerSha256::digest(data).into()
}

/// Computes the SHA-256 digest of `data` as 64 lowercase hexadecimal characters.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    encode_hex(&sha256(data))
}

/// Encodes bytes as lowercase hexadecimal text.
pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    append_hex(&mut out, bytes);
    out
}

pub(crate) fn append_hex(out: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
}

#[cfg(test)]
mod tests {
    use super::{Sha256, sha256, sha256_hex};

    #[test]
    fn known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
    }

    #[test]
    fn streaming_matches_one_shot() {
        let data = b"teburu-vendor-independent-sha256-test-vector";
        let expected = sha256(data);
        let mut hasher = Sha256::new();
        for chunk in data.chunks(5) {
            hasher.update(chunk);
        }
        assert_eq!(hasher.clone().finalize(), expected);
        assert_eq!(hasher.finalize_hex(), sha256_hex(data));
    }
}
