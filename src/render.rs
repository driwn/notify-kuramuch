//! Saves the looks to BMP files, to check them without a screen.
use crate::{
    canvas::Canvas,
    inbox::{Card, Key, Pose, Source},
    layout::{Rect, CAT, FLOOR, HEIGHT, WIDTH},
    paint::Painter,
    report,
    stage::Stage,
};
use std::time::{Duration, Instant};
use windows::{
    core::{Error, Result},
    Win32::Foundation::E_FAIL,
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
    fn put(&mut self, p: &Canvas, part: Rect, at_x: usize, at_y: usize) {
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
        (Source::Telegram, 14, "Марина", "Вы работаете?"),
        (Source::Max, 80, "Игорь", "?"),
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
        by_hand: false,
    })
    .collect()
}

pub fn scenes(path: &str, scale: f32) -> Result<()> {
    let now = Instant::now();
    let cards = samples(now);
    let blind = Some("Нужно войти в VK. Нажмите сюда");
    let both = Some("Нужно войти в VK. Нажмите сюда\nПочта не приняла адрес или пароль");
    let crashed = format!("{}\n{}", report::CRASHED, report::CLICK);
    let list = [
        (0, Pose::Sleep, None),
        (2, Pose::Awake, None),
        (3, Pose::Nervous, blind),
        (6, Pose::Angry, both),
        (0, Pose::Blind, blind),
        (0, Pose::Happy, None),
        (0, Pose::Sleep, Some(crashed.as_str())),
    ];
    let p = Painter::new(scale)?;
    let step = p.size.0 as usize + 16;
    let mut sheet = Sheet::new(step * list.len() + 16, p.size.1 as usize);
    for (i, (n, pose, note)) in list.into_iter().enumerate() {
        let mut s = Stage::default();
        s.button = (pose == Pose::Happy).then(|| "Обновить до 2.0.0".into());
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
        (Pose::Awake, Pose::Held),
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
            // The hand pulls him to the right and stops.
            s.hand = if (2..5).contains(&i) { 160.0 } else { 0.0 };
            s.advance(0.2, &[], None, to);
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
        s.advance(0.2, &[], None, pose);
    }
    sheet.save(path)
}

/// Writes the icon of the program: `--render-icon assets/kuramych.ico`.
pub fn icon(path: &str) -> Result<()> {
    const SIZES: [i32; 8] = [16, 20, 24, 32, 40, 48, 64, 128];
    let (mut table, mut pictures) = (Vec::new(), Vec::new());
    for size in SIZES {
        let canvas = crate::paint::icon(size, Pose::Awake, None)?;
        // Rows go from the bottom up, colours are not multiplied by the opacity here.
        let mut picture: Vec<u8> = [40, size as u32, size as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        for row in canvas.pixels().chunks(size as usize * 4).rev() {
            for p in row.chunks(4) {
                let full = |c: u8| (c as u32 * 255).checked_div(p[3] as u32).unwrap_or(0).min(255) as u8;
                picture.extend([full(p[0]), full(p[1]), full(p[2]), p[3]]);
            }
        }
        picture.resize(picture.len() + (size as usize).div_ceil(32) * 4 * size as usize, 0); // the old one-bit mask
        table.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        table.extend((picture.len() as u32).to_le_bytes());
        table.extend((6 + 16 * SIZES.len() as u32 + pictures.len() as u32).to_le_bytes());
        pictures.extend(picture);
    }
    let file = [vec![0, 0, 1, 0, SIZES.len() as u8, 0], table, pictures].concat();
    std::fs::write(path, file).map_err(|e| Error::new(E_FAIL, e.to_string()))
}

/// Every page of the setup window as a file in the given folder.
pub fn setup(folder: &str, scale: f32) -> Result<()> {
    for (name, c) in crate::wizard::pictures(scale)? {
        let mut sheet = Sheet::new(c.size.0 as usize, c.size.1 as usize);
        sheet.put(&c, Rect { x: 0.0, y: 0.0, w: crate::pages::WIDTH, h: crate::pages::HEIGHT }, 0, 0);
        sheet.save(&format!("{folder}/{name}.bmp"))?;
    }
    Ok(())
}
