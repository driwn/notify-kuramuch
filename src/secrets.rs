//! Keys are stored encrypted by Windows (DPAPI): only this Windows user on this computer can read them.
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::*,
    },
};

fn transform(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out.pbData.cast()));
        Some(result)
    }
}

pub fn protect(secret: &str) -> Option<String> {
    Some(transform(secret.as_bytes(), true)?.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn unprotect(hex: &str) -> Option<String> {
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
    String::from_utf8(transform(&bytes?, false)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_survives_and_is_not_readable_on_disk() {
        let stored = protect("пароль-123").unwrap();
        let plain: String = "пароль-123".bytes().map(|b| format!("{b:02x}")).collect();
        assert!(!stored.contains(&plain));
        assert_eq!(unprotect(&stored).as_deref(), Some("пароль-123"));
        assert_eq!(unprotect("zz"), None);
        assert_eq!(unprotect("abcdef"), None);
    }
}
