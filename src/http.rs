//! HTTPS through WinHTTP: system certificates and proxy, no extra libraries.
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

/// The body of the answer, whatever its status: errors of the servers we post to are explained there.
pub fn post(host: &str, path: &str, form: &str) -> Result<String> {
    let (_, body) = request("POST", host, path, form, LIMIT)?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Status and body, no more than about `limit` bytes. Follows redirects, but never to plain HTTP.
pub fn get(host: &str, path: &str, limit: usize) -> Result<(u32, Vec<u8>)> {
    request("GET", host, path, "", limit)
}

fn request(method: &str, host: &str, path: &str, form: &str, limit: usize) -> Result<(u32, Vec<u8>)> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Mozilla/5.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            &HSTRING::from(method),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers: Vec<u16> = "Content-Type: application/x-www-form-urlencoded\r\n".encode_utf16().collect();
        let size = form.len() as u32;
        let form = (size > 0).then_some(form.as_ptr().cast());
        WinHttpSendRequest(request.0, form.map(|_| &headers[..]), form, size, size, 0)?;
        WinHttpReceiveResponse(request.0, null_mut())?;
        let (mut status, mut room) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some((&raw mut status).cast()), &mut room, null_mut())?;
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        while out.len() < limit {
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        Ok((status, out))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn form_values_are_escaped() {
        assert_eq!(super::encode("a b&c=Я"), "a%20b%26c%3D%D0%AF");
    }
}
