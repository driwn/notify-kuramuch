//! Saves the looks to BMP files, to check them without a screen.
use crate::{
    community,
    inbox::{Card, Key, Pose, Source},
    layout::{Rect, CAT, FLOOR, HEIGHT, WIDTH},
    mail,
    paint::Painter,
    settings::Settings,
    stage::Stage,
};
use std::{
    ffi::c_void,
    time::{Duration, Instant},
};
use windows::{
    core::{Error, Result},
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
};

const BACK: [u8; 4] = [150, 140, 125, 255];

struct Sheet {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
}

impl Sheet {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, pixels: BACK.repeat(w * h) }
    }

    /// Puts a part of the painter's surface over the background.
    fn put(&mut self, p: &Painter, part: Rect, at_x: usize, at_y: usize) {
        let px = |v: f32| (v * p.scale) as usize;
        let from = p.pixels();
        for y in 0..px(part.h).min(self.h - at_y) {
            for x in 0..px(part.w).min(self.w - at_x) {
                let a = ((px(part.y) + y) * p.size.0 as usize + px(part.x) + x) * 4;
                let b = ((at_y + y) * self.w + at_x + x) * 4;
                let hidden = 255 - from[a + 3] as u32;
                for k in 0..3 {
                    self.pixels[b + k] = (from[a + k] as u32 + self.pixels[b + k] as u32 * hidden / 255).min(255) as u8;
                }
            }
        }
    }

    fn save(&self, path: &str) -> Result<()> {
        let mut file = b"BM".to_vec();
        for v in [54 + self.pixels.len() as u32, 0, 54, 40, self.w as u32, (self.h as u32).wrapping_neg(), 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            file.extend(v.to_le_bytes());
        }
        file.extend(&self.pixels);
        std::fs::write(path, file).map_err(|e| Error::new(E_FAIL, e.to_string()))
    }
}

fn samples(now: Instant) -> Vec<Card> {
    [
        (Source::Personal, 0, "Анна Петрова", "Здравствуйте! Можно распечатать 20 листов? 😀"),
        (Source::Mail, 2, "Сергей", "Диплом, нужно сегодня до шести вечера, цветная печать на плотной бумаге, переплёт твёрдый"),
        (Source::Community, 5, "ООО «Очень длинное название заказчика»", "📎 макет визиток.pdf и ещё 2"),
        (Source::Personal, 14, "Марина", "Вы работаете?"),
        (Source::Mail, 80, "Игорь", "?"),
        (Source::Community, 1500, "Олег", "👍🏻"),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (source, minutes, title, body))| Card {
        key: Key { source, id: id as u64 },
        version: 0,
        title: title.into(),
        body: body.into(),
        at: now.checked_sub(Duration::from_secs(minutes * 60)).unwrap_or(now),
        url: String::new(),
        alerted: false,
    })
    .collect()
}

pub fn scenes(path: &str, scale: f32) -> Result<()> {
    let now = Instant::now();
    let cards = samples(now);
    let blind = Some("Chrome закрыт, личку VK не вижу");
    let both = Some("Chrome закрыт, личку VK не вижу\nПочта не приняла адрес или пароль");
    let list = [
        (0, Pose::Sleep, None),
        (2, Pose::Awake, None),
        (3, Pose::Nervous, blind),
        (6, Pose::Angry, both),
        (0, Pose::Blind, blind),
        (0, Pose::Happy, None),
    ];
    let p = Painter::new(scale)?;
    let step = p.size.0 as usize + 16;
    let mut sheet = Sheet::new(step * list.len() + 16, p.size.1 as usize);
    for (i, (n, pose, note)) in list.into_iter().enumerate() {
        let mut s = Stage::default();
        (0..60).for_each(|_| s.advance(0.04, &cards[..n], note, pose));
        p.paint(&s, now, false)?;
        sheet.put(&p, Rect { x: 0.0, y: 0.0, w: WIDTH, h: HEIGHT }, 16 + i * step, 0);
    }
    sheet.save(path)
}

/// Frames of every change of pose, one row per change.
pub fn motion(path: &str, scale: f32) -> Result<()> {
    const FRAMES: usize = 10;
    let changes = [
        (Pose::Sleep, Pose::Awake),
        (Pose::Awake, Pose::Nervous),
        (Pose::Nervous, Pose::Angry),
        (Pose::Angry, Pose::Happy),
        (Pose::Happy, Pose::Sleep),
        (Pose::Sleep, Pose::Blind),
    ];
    let p = Painter::new(scale)?;
    let (w, h) = ((CAT.w * scale) as usize, (CAT.h * scale) as usize);
    let mut sheet = Sheet::new(w * FRAMES, (h + 6) * changes.len());
    let mut s = Stage::default();
    for (row, (from, to)) in changes.into_iter().enumerate() {
        (0..80).for_each(|_| s.advance(0.031, &[], None, from));
        for i in 0..FRAMES {
            p.paint(&s, Instant::now(), i % 2 == 1)?; // both ways of painting must look the same
            sheet.put(&p, CAT, i * w, row * (h + 6));
            (0..3).for_each(|_| s.advance(0.0156, &[], None, to));
        }
    }
    sheet.save(path)
}

/// The angry cat starts running, makes a circle and is calmed down.
pub fn fury(path: &str, scale: f32) -> Result<()> {
    const COLUMNS: usize = 4;
    const ROWS: usize = 6;
    let p = Painter::new(scale)?;
    let (w, h) = ((FLOOR.w * scale) as usize, (FLOOR.h * scale) as usize);
    let mut sheet = Sheet::new((w + 6) * COLUMNS, (h + 6) * ROWS);
    let mut s = Stage::default();
    (0..80).for_each(|_| s.advance(0.031, &[], None, Pose::Angry));
    for i in 0..COLUMNS * ROWS {
        p.paint(&s, Instant::now(), i > 0)?;
        sheet.put(&p, FLOOR, i % COLUMNS * (w + 6), i / COLUMNS * (h + 6));
        let pose = if i < 19 { Pose::Fury } else { Pose::Happy };
        (0..if !(4..19).contains(&i) { 6 } else { 9 }).for_each(|_| s.advance(0.0156, &[], None, pose));
    }
    sheet.save(path)
}

pub fn settings_window(path: &str) -> Result<()> {
    unsafe {
        let example = Settings {
            point: "Ленина 5".into(),
            mail: Some(mail::Account { address: "shop@mail.ru".into(), password: String::new(), since: 0 }),
            community: Some(community::Account { token: String::new(), owner: 0, since: 0 }),
            ..Default::default()
        };
        let hwnd = crate::dialog::open(HWND::default(), example)?;
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r)?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let dc = CreateCompatibleDC(HDC::default());
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)?;
        SelectObject(dc, HGDIOBJ(bmp.0));
        // PrintWindow gives a black picture without a desktop, for example in a service session.
        let what = PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN;
        SendMessageW(hwnd, WM_PRINT, WPARAM(dc.0 as usize), LPARAM(what as isize));
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        Sheet { w: w as usize, h: h as usize, pixels }.save(path)
    }
}
