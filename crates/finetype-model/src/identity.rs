//! Model identity: weights SHA-256 digest and label count.
//!
//! Used by both the CLI (`finetype --version`) and the DuckDB extension
//! (`finetype_version()`) so a version reading names the weights that produced
//! its labels, not only the code release.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

/// Number of lowercase hex characters shown for the short weights digest.
pub const SHORT_HASH_LEN: usize = 12;

/// Identifies a multi-branch model's weights and label space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelIdentity {
    /// Full lowercase hexadecimal SHA-256 of `model.safetensors`.
    pub weights_sha256: String,
    /// Number of labels in `label_map.json`.
    pub label_count: usize,
}

impl ModelIdentity {
    /// Build an identity from raw `model.safetensors` bytes and an already-parsed label count.
    pub fn from_weights_and_label_count(weights_bytes: &[u8], label_count: usize) -> Self {
        Self {
            weights_sha256: sha256_hex(weights_bytes),
            label_count,
        }
    }

    /// Build an identity from raw `model.safetensors` and `label_map.json` bytes.
    pub fn from_bytes(weights_bytes: &[u8], label_bytes: &[u8]) -> Result<Self, String> {
        let labels: Vec<String> = serde_json::from_slice(label_bytes)
            .map_err(|e| format!("Failed to parse label_map.json: {e}"))?;
        Ok(Self::from_weights_and_label_count(
            weights_bytes,
            labels.len(),
        ))
    }

    /// Build an identity by streaming `model.safetensors` and reading `label_map.json` from `dir`.
    pub fn from_dir(dir: &Path) -> Result<Self, String> {
        let weights_path = dir.join("model.safetensors");
        let file = File::open(&weights_path)
            .map_err(|e| format!("Failed to open {}: {e}", weights_path.display()))?;
        let mut reader = BufReader::new(file);
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("Failed to read {}: {e}", weights_path.display()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let weights_sha256 = hex_lower(&hasher.finalize());

        let labels_path = dir.join("label_map.json");
        let label_bytes = std::fs::read(&labels_path)
            .map_err(|e| format!("Failed to read {}: {e}", labels_path.display()))?;
        let labels: Vec<String> = serde_json::from_slice(&label_bytes)
            .map_err(|e| format!("Failed to parse {}: {e}", labels_path.display()))?;

        Ok(Self {
            weights_sha256,
            label_count: labels.len(),
        })
    }

    /// First [`SHORT_HASH_LEN`] hex characters of [`Self::weights_sha256`].
    pub fn short_hash(&self) -> &str {
        let end = SHORT_HASH_LEN.min(self.weights_sha256.len());
        &self.weights_sha256[..end]
    }
}

/// Compute the lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_lower(&digest)
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn from_bytes_and_from_dir_agree() {
        let dir = tempfile::tempdir().unwrap();
        let weights = b"fake-safetensors-payload";
        let labels = br#"["a.b.c", "d.e.f", "g.h.i"]"#;
        std::fs::write(dir.path().join("model.safetensors"), weights).unwrap();
        std::fs::write(dir.path().join("label_map.json"), labels).unwrap();

        let by_bytes = ModelIdentity::from_bytes(weights, labels).unwrap();
        let by_dir = ModelIdentity::from_dir(dir.path()).unwrap();

        assert_eq!(by_bytes, by_dir);
        assert_eq!(by_dir.label_count, 3);
        assert_eq!(by_dir.short_hash().len(), SHORT_HASH_LEN);
        assert!(by_dir.weights_sha256.starts_with(by_dir.short_hash()));
    }

    #[test]
    fn different_weights_produce_different_digests() {
        let labels = br#"["a.b.c"]"#;
        let a = ModelIdentity::from_bytes(b"weights-v1", labels).unwrap();
        let b = ModelIdentity::from_bytes(b"weights-v2", labels).unwrap();
        assert_ne!(a.weights_sha256, b.weights_sha256);
        assert_ne!(a.short_hash(), b.short_hash());
    }

    #[test]
    fn from_dir_fails_on_missing_or_malformed_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ModelIdentity::from_dir(dir.path()).is_err());

        std::fs::write(dir.path().join("model.safetensors"), b"x").unwrap();
        assert!(ModelIdentity::from_dir(dir.path()).is_err());

        std::fs::write(dir.path().join("label_map.json"), b"not-json").unwrap();
        assert!(ModelIdentity::from_dir(dir.path()).is_err());
    }
}
