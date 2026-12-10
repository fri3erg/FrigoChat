//! Encryption at rest with Windows DPAPI: only the current Windows user can decrypt.

use anyhow::{Context, Result};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

pub fn protect(plain: &[u8]) -> Result<Vec<u8>> {
    let input = blob(plain)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` borrows `plain`, which outlives the call; `output` is released by `take`.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .context("DPAPI could not encrypt")?;
        Ok(take(output))
    }
}

pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>> {
    let input = blob(sealed)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .context("DPAPI could not decrypt (different Windows user, or damaged data)")?;
        Ok(take(output))
    }
}

/// DPAPI takes a mutable pointer but does not write to its input.
fn blob(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_ptr().cast_mut(),
    })
}

/// Copies DPAPI's output and frees its buffer.
///
/// SAFETY: `output` must come from a successful DPAPI call and not be used afterwards.
unsafe fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if output.pbData.is_null() {
        return Vec::new();
    }
    unsafe {
        let copy = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip() {
        let secret = b"session key material".to_vec();
        let sealed = protect(&secret).unwrap();
        assert!(!sealed.windows(secret.len()).any(|w| w == secret));
        assert_eq!(unprotect(&sealed).unwrap(), secret);
    }

    #[test]
    fn empty_input_roundtrips() {
        assert_eq!(unprotect(&protect(&[]).unwrap()).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn tampered_data_is_an_error() {
        let mut sealed = protect(b"secret").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(unprotect(&sealed).is_err());
    }
}
