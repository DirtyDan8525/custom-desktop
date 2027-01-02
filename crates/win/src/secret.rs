//! Encrypts something so that only this Windows account on this PC can read it.

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::Result;

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if blob.pbData.is_null() {
        return Vec::new();
    }
    unsafe {
        let bytes = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(blob.pbData.cast())));
        bytes
    }
}

pub fn lock(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut locked = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&blob(bytes), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut locked)?;
    }
    Ok(take(locked))
}

/// Fails for another account, another PC, or a damaged file.
pub fn unlock(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut open = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&blob(bytes), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut open)?;
    }
    Ok(take(open))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_readable_after_unlocking() {
        let locked = lock(b"somewhere").unwrap();
        assert!(!locked.windows(9).any(|part| part == b"somewhere"));
        assert_eq!(unlock(&locked).unwrap(), b"somewhere");
        assert!(unlock(b"somewhere").is_err());
    }
}
