//! Memory, clock, clipboard and version of the computer.
use std::mem::size_of;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, GlobalFree, HANDLE, HWND, SYSTEMTIME},
        System::{DataExchange::*, Diagnostics::ToolHelp::*, Memory::*, ProcessStatus::*, Registry::*, SystemInformation::*, Threading::*},
    },
};

pub fn clock() -> String {
    let t: SYSTEMTIME = unsafe { GetLocalTime() };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

fn registry(name: PCWSTR) -> String {
    let mut buf = [0u16; 64];
    let mut size = size_of_val(&buf) as u32;
    let path = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, path, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) };
    if r.is_ok() {
        String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)])
    } else {
        String::new()
    }
}

pub fn about() -> String {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    let gb = |v: u64| v as f64 / 1_073_741_824.0;
    format!("Windows сборка {}, памяти {:.1} ГБ, свободно {:.1} ГБ", registry(w!("CurrentBuild")), gb(m.ullTotalPhys), gb(m.ullAvailPhys))
}

/// The process and all it has started: how many, MB in RAM not shared with others, MB allocated.
pub fn memory(root: u32) -> (u32, f64, f64) {
    let (mut count, mut ram, mut all) = (0, 0, 0);
    if root == 0 {
        return (0, 0.0, 0.0);
    }
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return (0, 0.0, 0.0) };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut list = Vec::new();
        let mut more = Process32FirstW(snap, &mut p).is_ok();
        while more {
            list.push((p.th32ProcessID, p.th32ParentProcessID));
            more = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
        let mut mine = vec![root];
        loop {
            let new: Vec<u32> = list.iter().filter(|(id, parent)| mine.contains(parent) && !mine.contains(id)).map(|p| p.0).collect();
            if new.is_empty() {
                break;
            }
            mine.extend(new);
        }
        for id in mine {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else { continue };
            // Windows 10 22H2 and later tell the private part of the working set, older ones refuse.
            let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            if GetProcessMemoryInfo(h, (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(), size).is_ok() {
                count += 1;
                ram += c.PrivateWorkingSetSize;
                all += c.PrivateUsage;
            }
            let _ = CloseHandle(h);
        }
    }
    (count, ram as f64 / 1_048_576.0, all as f64 / 1_048_576.0)
}

pub fn copy(owner: HWND, text: &str) -> bool {
    const UNICODE_TEXT: u32 = 13;
    let wide: Vec<u16> = HSTRING::from(text).as_wide().iter().copied().chain([0]).collect();
    unsafe {
        if OpenClipboard(owner).is_err() {
            return false;
        }
        let done = (|| {
            EmptyClipboard().ok()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let p = GlobalLock(memory) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(memory);
                return None;
            }
            p.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(UNICODE_TEXT, HANDLE(memory.0)).ok()
        })();
        let _ = CloseClipboard();
        done.is_some()
    }
}

pub fn from_base64(s: &str) -> Vec<u8> {
    let (mut out, mut bits, mut n) = (Vec::with_capacity(s.len() / 4 * 3), 0u32, 0);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_read() {
        assert_eq!(from_base64("0J/RgNC40LLQtdGC"), "Привет".as_bytes());
        assert_eq!(from_base64("YQ=="), b"a");
    }

    #[test]
    fn own_memory_is_measured() {
        let (count, ram, all) = memory(std::process::id());
        assert!(count >= 1 && ram > 0.1 && all > 0.1, "{count} {ram} {all}");
    }
}
