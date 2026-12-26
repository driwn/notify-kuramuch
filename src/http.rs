//! HTTPS POST through WinHTTP: system certificates and proxy, no extra libraries.
use std::{ffi::c_void, ptr::null_mut};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

const LIMIT: usize = 4 * 1024 * 1024;

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self> {
        if h.is_null() {
            Err(Error::from_win32())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn post(host: &str, path: &str, form: &str) -> Result<String> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Mozilla/5.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("POST"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers: Vec<u16> = "Content-Type: application/x-www-form-urlencoded\r\n".encode_utf16().collect();
        let size = form.len() as u32;
        WinHttpSendRequest(request.0, Some(&headers), Some(form.as_ptr().cast()), size, size, 0)?;
        WinHttpReceiveResponse(request.0, null_mut())?;
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        while out.len() < LIMIT {
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn form_values_are_escaped() {
        assert_eq!(super::encode("a b&c=Я"), "a%20b%26c%3D%D0%AF");
    }
}
