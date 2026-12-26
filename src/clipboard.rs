//! Puts a text on the clipboard.
use std::{mem::size_of_val, time::Duration};
use windows::{
    core::*,
    Win32::{
        Foundation::{GlobalFree, HANDLE, HINSTANCE, HWND},
        System::{DataExchange::*, Memory::*},
        UI::WindowsAndMessaging::*,
    },
};

/// Works from any window of this process, or without one.
pub fn copy(owner: HWND, text: &str) -> Result<()> {
    unsafe {
        if !owner.is_invalid() {
            return put(owner, text);
        }
        // Windows gives the clipboard only to a window.
        let none = (HMENU::default(), HINSTANCE::default());
        let hidden = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, none.0, none.1, None)?;
        let done = put(hidden, text);
        let _ = DestroyWindow(hidden);
        done
    }
}

unsafe fn put(owner: HWND, text: &str) -> Result<()> {
    const UNICODE: u32 = 13;
    let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // Another program may be holding it for a moment.
    let mut open = OpenClipboard(owner);
    for _ in 0..10 {
        if open.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        open = OpenClipboard(owner);
    }
    open?;
    let done = EmptyClipboard().and_then(|_| GlobalAlloc(GMEM_MOVEABLE, size_of_val(&data[..]))).and_then(|memory| {
        let to = GlobalLock(memory) as *mut u16;
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len());
            let _ = GlobalUnlock(memory);
        }
        // After success the memory belongs to Windows.
        SetClipboardData(UNICODE, HANDLE(memory.0)).map(|_| ()).inspect_err(|_| {
            let _ = GlobalFree(memory);
        })
    });
    done.and(CloseClipboard())
}
