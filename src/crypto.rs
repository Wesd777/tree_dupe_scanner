//! Hashing module supporting XXH3-128 (default) and SHA-1 alternate.
//!
//! Both algorithms share the same I/O strategy using a caller-supplied 4 MiB
//! scratch buffer so Rayon worker threads allocate once and are reused across files.

use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use xxhash_rust::xxh3::Xxh3;

/// `CHUNK_SIZE` (4 MiB) used for both single-read fast paths and streaming loops.
pub const CHUNK_SIZE: usize = 1 << 22;

/// `Xxh128` is the default and fastest option (XXH3 128-bit).
/// `Sha1` is retained as a user preference override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HashAlgorithm {
    /// XXH3 128-bit – extremely fast, non-cryptographic.
    #[default]
    Xxh128,
    /// SHA-1 – slower cryptographic.
    Sha1,
}

impl HashAlgorithm {
    /// Human-readable label used in report headers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Xxh128 => "XXH128",
            Self::Sha1 => "SHA-1",
        }
    }
}

/// Shared I/O engine: reuses `buf` (must be at least `CHUNK_SIZE` bytes) for both
/// single-read small files and 4 MiB chunked streaming on large files.
fn stream_file_bytes(
    path: &Path,
    buf: &mut [u8],
    mut on_chunk: impl FnMut(&[u8]),
) -> io::Result<()> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;

    // Fast path: non-empty file fits in `buf` → single `read_exact` call.
    if meta.is_file() && (1..=(buf.len() as u64)).contains(&meta.len()) {
        let slice = &mut buf[..meta.len() as usize];
        file.read_exact(slice)?;
        on_chunk(slice);
        return Ok(());
    }

    // Slow path (and 0-byte empty files): stream in fixed `buf.len()` chunks.
    loop {
        match file.read(buf) {
            Ok(0) => break,
            Ok(n) => on_chunk(&buf[..n]),
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }

    Ok(())
}

/// Compute the hash of a file using the specified algorithm and a reusable scratch buffer.
pub fn compute_hash_with_buf(
    path: &Path,
    algo: HashAlgorithm,
    scratch_buf: &mut [u8],
) -> io::Result<String> {
    match algo {
        HashAlgorithm::Xxh128 => {
            let mut hasher = Xxh3::new();
            stream_file_bytes(path, scratch_buf, |data| hasher.update(data))?;
            Ok(format!("{:032x}", hasher.digest128()))
        }
        HashAlgorithm::Sha1 => {
            let mut hasher = Sha1::new();
            stream_file_bytes(path, scratch_buf, |data| hasher.update(data))?;
            Ok(hex_encode_bytes(&hasher.finalize()))
        }
    }
}

/// Encode a byte slice as a lowercase hex string (avoids per-byte `format!` overhead).
fn hex_encode_bytes(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for &b in data {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
