//! The guide for people who have never set up anything. It is kept inside the exe, so that one file
//! is enough, and opens in the browser.
use crate::settings;
use windows::{
    core::*,
    Win32::{
        Foundation::HWND,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

const PAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guide.html"));

pub fn open() {
    if let Some(path) = settings::write_page("instruction.html", PAGE) {
        unsafe { ShellExecuteW(HWND::default(), w!("open"), &HSTRING::from(path.as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    }
}
