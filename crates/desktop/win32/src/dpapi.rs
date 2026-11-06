//! Data Protection API, current-user scope: bytes only this Windows user, on this machine, can
//! turn back into plaintext. Used for Motus's bearer token at rest.

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

use crate::Error;

fn blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB, Error> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| Error::new("dpapi", "input too large"))?,
        // DPAPI does not write through the input pointers; the cast only fits the C signature.
        pbData: bytes.as_ptr().cast_mut(),
    })
}

/// Copies DPAPI's output and frees it with `LocalFree`, as the API requires.
fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if out.pbData.is_null() {
        return Vec::new();
    }
    // SAFETY: on success DPAPI returns `cbData` readable bytes at `pbData`, allocated with
    // LocalAlloc; they are copied before the single LocalFree below.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        bytes
    }
}

/// Encrypts `plain` for the current user. `entropy` must be given again to decrypt.
pub fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, Error> {
    let input = blob(plain)?;
    let extra = blob(entropy)?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the blobs point at live slices for the duration of the call; `out` receives a
    // LocalAlloc buffer that `take` frees. No UI is allowed.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            Some(&extra),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(|e| Error::os("CryptProtectData", &e))?;
    Ok(take(out))
}

/// Decrypts bytes produced by [`protect`] for the same user with the same `entropy`.
pub fn unprotect(sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, Error> {
    let input = blob(sealed)?;
    let extra = blob(entropy)?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            Some(&extra),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(|e| Error::os("CryptUnprotectData", &e))?;
    Ok(take(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_entropy_and_tampering() {
        let sealed = protect(b"secret value", b"motus-test").expect("protect");
        assert!(
            !sealed.windows(6).any(|w| w == b"secret"),
            "plaintext visible"
        );
        assert_eq!(
            unprotect(&sealed, b"motus-test").expect("unprotect"),
            b"secret value"
        );
        assert!(
            unprotect(&sealed, b"other").is_err(),
            "wrong entropy accepted"
        );
        let mut bad = sealed.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0xFF;
        assert!(
            unprotect(&bad, b"motus-test").is_err(),
            "tampered blob accepted"
        );
    }
}
