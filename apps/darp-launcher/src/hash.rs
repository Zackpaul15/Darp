//! SHA-256 through Windows' own `bcrypt.dll`, so the launcher needs no hashing crate.

use std::fs;
use std::io;
use std::path::Path;

use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> io::Result<String> {
    // BCryptHash takes a 32-bit length.
    if u32::try_from(bytes.len()).is_err() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "too large to hash in one call"));
    }
    let mut digest = [0u8; 32];
    // SAFETY: both slices are valid for the call and the output is the 32 bytes SHA-256 writes.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
    if status.is_err() {
        return Err(io::Error::other(format!("BCryptHash failed: 0x{:08x}", status.0)));
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Lower-case hex SHA-256 of the file at `path`.
pub fn sha256_file_hex(path: &Path) -> io::Result<String> {
    sha256_hex(&fs::read(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b"").unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
