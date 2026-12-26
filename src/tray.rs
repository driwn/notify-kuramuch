//! His face next to the clock: shows the mood even when the cat himself is out of sight.
use crate::{
    canvas::{Canvas, Rgb},
    inbox::Pose,
    paint,
    stage::Look,
};
use std::{ffi::c_void, mem::size_of};
use windows::{
    core::*,
    Win32::{Foundation::*, Graphics::Gdi::*, UI::Shell::*, UI::WindowsAndMessaging::*},
};

/// Sent to the cat's window when the icon is clicked, the mouse message is in lParam.
pub const WM_TRAY: u32 = WM_APP + 4;

const RED: Rgb = 0xE0372F;
const YELLOW: Rgb = 0xF0B429;

#[derive(PartialEq, Clone)]
struct Face {
    pose: Pose,
    dot: Option<Rgb>,
    tip: String,
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    face: Option<Face>,
    shown: bool,
}

/// "2 заказчика ждут ответа"
pub fn waiting(n: usize) -> String {
    match (n % 10, n % 100) {
        _ if n == 0 => "все получили ответ".into(),
        (1, h) if h != 11 => format!("{n} заказчик ждёт ответа"),
        (2..=4, h) if !(12..=14).contains(&h) => format!("{n} заказчика ждут ответа"),
        _ => format!("{n} заказчиков ждут ответа"),
    }
}

fn to_icon(c: &Canvas) -> Result<HICON> {
    let (w, h) = c.size;
    unsafe {
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color = CreateDIBSection(HDC::default(), &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)?;
        std::ptr::copy_nonoverlapping(c.pixels().as_ptr(), bits as *mut u8, c.pixels().len());
        let mask = CreateBitmap(w, h, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() });
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        Self { hwnd, icon: HICON::default(), face: None, shown: false }
    }

    /// The taskbar has been restarted and has lost all icons.
    pub fn forget(&mut self) {
        self.shown = false;
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    /// Called every second, does nothing until something changes. Retries while there is no taskbar yet.
    pub fn show(&mut self, pose: Pose, cards: usize, note: Option<&str>) {
        let note = note.map(|n| n.replace('\n', ". "));
        let face = Face {
            // The icon does not move, so moods that differ only in motion share a face.
            pose: match pose {
                Pose::Sleep | Pose::Happy | Pose::Blind => Pose::Awake,
                Pose::Fury => Pose::Angry,
                other => other,
            },
            dot: if cards > 0 { Some(RED) } else { note.as_ref().map(|_| YELLOW) },
            tip: format!("Мистер Курамыч: {}{}", waiting(cards), note.map(|n| format!(". {n}")).unwrap_or_default()),
        };
        let old = if self.face.as_ref() == Some(&face) {
            if self.shown {
                return;
            }
            HICON::default()
        } else {
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
            let Ok(icon) = paint::icon(size, &Look::of(face.pose), face.dot).and_then(|c| to_icon(&c)) else { return };
            std::mem::replace(&mut self.icon, icon)
        };
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        (d.uCallbackMessage, d.hIcon) = (WM_TRAY, self.icon);
        for (to, from) in d.szTip.iter_mut().take(127).zip(face.tip.encode_utf16()) {
            *to = from;
        }
        self.shown = unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() || Shell_NotifyIconW(NIM_ADD, &d).as_bool() };
        self.face = Some(face);
        if !old.is_invalid() {
            let _ = unsafe { DestroyIcon(old) };
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customers_are_counted_in_russian() {
        for (n, text) in [
            (0, "все получили ответ"),
            (1, "1 заказчик ждёт ответа"),
            (3, "3 заказчика ждут ответа"),
            (5, "5 заказчиков ждут ответа"),
            (11, "11 заказчиков ждут ответа"),
            (13, "13 заказчиков ждут ответа"),
            (21, "21 заказчик ждёт ответа"),
        ] {
            assert_eq!(waiting(n), text);
        }
    }

    #[test]
    fn picture_becomes_an_icon() {
        let icon = to_icon(&paint::icon(16, &Look::of(Pose::Angry), Some(RED)).unwrap()).unwrap();
        assert!(!icon.is_invalid());
        unsafe { DestroyIcon(icon) }.unwrap();
    }
}
