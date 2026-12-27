//! What is drawn: the cards and Mister Kuramych himself.
use crate::{
    canvas::{Canvas, Font, Rgb},
    inbox::{ago, Card, Pose, Source},
    layout::*,
    sprite,
    stage::{Stage, START},
};
use std::{ops::Deref, time::Instant};
use windows::{
    core::*,
    Win32::Graphics::DirectWrite::{DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING},
};

pub const PAPER: Rgb = 0xFFFDF8;
pub const EDGE: Rgb = 0xD9D2C7;
pub const INK: Rgb = 0x2B2624;
pub const GREY: Rgb = 0x8A817A;
pub const WARN: Rgb = 0xFFE9B8;
const CALL: Rgb = 0xC2601A;

/// The picture of the cat's window.
pub struct Painter {
    canvas: Canvas,
    title: Font,
    body: Font,
    small: Font,
    right: Font,
    button: Font,
}

impl Deref for Painter {
    type Target = Canvas;
    fn deref(&self) -> &Canvas {
        &self.canvas
    }
}

fn source_color(s: Source) -> Rgb {
    match s {
        Source::Personal => 0x2787F5,
        Source::Community => 0x7A5CE0,
        Source::Mail => 0xF5A623,
        Source::Telegram => 0x29B6D8,
        Source::Max => 0xE0459B,
    }
}

impl Painter {
    pub fn new(scale: f32) -> Result<Self> {
        let canvas = Canvas::new(WIDTH, HEIGHT, scale)?;
        let (small, right, button) = (canvas.font(false, 11.5, true)?, canvas.font(false, 11.5, false)?, canvas.font(true, 12.0, false)?);
        unsafe {
            small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            button.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            button.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        }
        Ok(Self { title: canvas.font(true, 14.0, false)?, body: canvas.font(false, 13.0, true)?, small, right, button, canvas })
    }

    /// Draws the stage. With `cat_only` the rows are left as they are: that is most frames.
    pub fn paint(&self, s: &Stage, now: Instant, cat_only: bool) -> Result<()> {
        self.draw(cat_only.then(|| s.cat_area()), || {
            if !cat_only {
                self.rows(s, now)?;
            }
            Cat { p: self, s, x: CAT.x, y: CAT.y }.draw()
        })
    }

    fn rows(&self, s: &Stage, now: Instant) -> Result<()> {
        for row in &s.rows {
            self.alpha.set(row.shown);
            let slide = (1.0 - row.shown) * if row.leaving { 80.0 } else { 40.0 };
            self.card(&Rect { x: 1.0 + slide, y: row.y, w: WIDTH - 2.0, h: CARD_H - 2.0 }, &row.card, now)?;
        }
        self.alpha.set(1.0);
        let places = layout(s.more + if s.more > 0 { MAX_CARDS } else { 0 }, s.note_shown > 0.5);
        if let Some(r) = &places.more {
            self.panel(r, 10.0, PAPER, EDGE, 1.0)?;
            self.text(&format!("Ещё {}", s.more), &self.small, Rect { x: r.x + 14.0, w: r.w - 28.0, ..*r }, GREY)?;
        }
        if s.note_shown > 0.0 {
            self.alpha.set(s.note_shown);
            if let Some(r) = layout(0, true).note {
                self.panel(&r, 12.0, WARN, EDGE, 1.0)?;
                self.text(&s.note, &self.small, Rect { x: r.x + 14.0, w: r.w - 28.0, ..r }, INK)?;
            }
        }
        self.alpha.set(1.0);
        if let Some(label) = &s.button {
            self.panel(&BUTTON, 9.0, CALL, PAPER, 1.0)?;
            self.text(label, &self.button, Rect { y: BUTTON.y - 1.0, ..BUTTON }, 0xFFFFFF)?;
        }
        Ok(())
    }

    fn card(&self, r: &Rect, c: &Card, now: Instant) -> Result<()> {
        self.panel(r, 12.0, PAPER, EDGE, 1.0)?;
        self.fill(&Rect { x: r.x + 7.0, y: r.y + 12.0, w: 4.0, h: r.h - 24.0 }, 2.0, source_color(c.key.source))?;
        let title = if c.title.is_empty() { "Новое сообщение" } else { &c.title };
        let when = format!("{} · {}", c.key.source.label(), ago(now.saturating_duration_since(c.at)));
        let w = self.measure(&when, &self.small, 200.0)?.0 + 3.0;
        self.text(title, &self.title, Rect { x: r.x + 19.0, y: r.y + 6.0, w: r.w - 57.0 - w, h: 20.0 }, INK)?;
        self.text(&when, &self.right, Rect { x: r.x + r.w - 30.0 - w, y: r.y + 8.0, w, h: 17.0 }, GREY)?;
        self.text(&c.body, &self.body, Rect { x: r.x + 19.0, y: r.y + 27.0, w: r.w - 32.0, h: 36.0 }, INK)?;
        let b = close_button(r);
        let (cx, cy, k) = (b.x + b.w / 2.0, b.y + b.h / 2.0, 4.0);
        self.line((cx - k, cy - k), (cx + k, cy + k), 1.6, GREY)?;
        self.line((cx - k, cy + k), (cx + k, cy - k), 1.6, GREY)
    }
}

/// Mister Kuramych. Lives in his own box, CAT_W by CAT_H.
pub struct Cat<'a> {
    pub p: &'a Canvas,
    pub s: &'a Stage,
    pub x: f32,
    pub y: f32,
}

impl Cat<'_> {
    pub fn draw(&self) -> Result<()> {
        if self.s.pose == Pose::Fury {
            self.running()
        } else {
            self.still()
        }
    }

    /// In his place, whatever the mood.
    pub fn still(&self) -> Result<()> {
        self.sprite(Rect { x: self.x, y: self.y, w: CAT_W, h: CAT_H })
    }

    fn sprite(&self, r: Rect) -> Result<()> {
        let k = self.p.density();
        let size = ((r.w * k).round().max(1.0) as usize, (r.h * k).round().max(1.0) as usize);
        // Whole pixels, or the picture would be blurred.
        let at = |v: f32| (v * k).round() / k;
        let place = Rect { x: at(r.x), y: at(r.y), w: size.0 as f32 / k, h: size.1 as f32 / k };
        self.p.picture(&place, size, &sprite::picture(self.s.pose, self.s.frame(), [0.0, 0.0, sprite::W as f32, sprite::H as f32], size))
    }

    /// Hops along an oval seen in perspective: closer is larger. The fire follows the same path.
    fn running(&self) -> Result<()> {
        const PUFFS: usize = 14;
        let lap = self.s.lap as f32;
        let place = |lap: f32| {
            let (sin, cos) = lap.sin_cos();
            (WIDTH / 2.0 + 88.0 * cos, self.y + 112.0 + 7.0 * sin, 0.84 + 0.06 * sin)
        };
        let (x, ground, k) = place(lap);
        for i in (0..PUFFS).rev() {
            let age = i as f32 / PUFFS as f32;
            let at = lap - 0.35 - age * 2.2;
            // Nothing burns where he has not been yet.
            if at >= START as f32 {
                let (fx, fy, _) = place(at);
                self.puff(fx, fy - 4.0, age, i)?;
            }
        }
        let hop = if self.s.frame() % 2 == 0 { 0.0 } else { 4.0 };
        self.sprite(Rect { x: x - CAT_W * k / 2.0, y: ground - hop - CAT_H * k, w: CAT_W * k, h: CAT_H * k })
    }

    /// A tongue of flame made of squares, like the rest of him.
    fn puff(&self, x: f32, y: f32, age: f32, index: usize) -> Result<()> {
        let tall = 5 - (age * 4.0) as i32 + ((self.s.frame() + index) % 2) as i32;
        let cell = 3.0;
        let at = |v: f32| (v / cell).round() * cell;
        for level in 0..tall {
            let wide = ((tall - level) as f32 / 2.0).ceil() * 2.0 * cell;
            let sway = if (level as usize + self.s.frame() + index).is_multiple_of(3) { cell } else { 0.0 };
            for (k, c) in [(1.0, if age > 0.6 { 0xB3240A } else { 0xE8330C }), (0.5, if age > 0.6 { 0xE8330C } else { 0xFFA51E })] {
                if k == 1.0 || level + 1 < tall {
                    let w = wide * k;
                    self.p.block(&Rect { x: at(x) - w / 2.0 + sway, y: at(y) - level as f32 * cell, w, h: cell }, c)?;
                }
            }
        }
        Ok(())
    }
}

/// His face as an icon of the given size in pixels, with a dot in the corner when there is news.
pub fn icon(pixels: i32, pose: Pose, dot: Option<Rgb>) -> Result<Canvas> {
    const BOX: f32 = 76.0;
    // Where the face is in the frames.
    let [x, y, side] = match pose {
        Pose::Sleep => [4.0, 98.0, 130.0],
        Pose::Angry => [62.0, 14.0, 138.0],
        Pose::Fury => [54.0, 28.0, 152.0],
        _ => [76.0, 2.0, 112.0],
    };
    let p = Canvas::new(BOX, BOX, pixels as f32 / BOX)?;
    let size = (pixels as usize, pixels as usize);
    p.draw(None, || {
        p.picture(&Rect { x: 0.0, y: 0.0, w: BOX, h: BOX }, size, &sprite::picture(pose, 0, [x, y, side, side], size))?;
        if let Some(c) = dot {
            p.oval(BOX - 17.0, BOX - 17.0, 17.0, 17.0, 0xFFFFFF)?;
            p.oval(BOX - 17.0, BOX - 17.0, 13.0, 13.0, c)?;
        }
        Ok(())
    })?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::Key;

    #[test]
    #[ignore = "a measurement, run with: cargo test --release speed -- --ignored --nocapture"]
    fn speed() {
        const FRAMES: u32 = 600;
        for scale in [1.0, 1.5, 2.0] {
            let p = Painter::new(scale).unwrap();
            for pose in [Pose::Sleep, Pose::Awake, Pose::Angry, Pose::Fury, Pose::Held] {
                let mut s = Stage::default();
                s.advance(0.2, &[], None, pose);
                let start = Instant::now();
                for _ in 0..FRAMES {
                    s.advance(0.2, &[], None, pose);
                    p.paint(&s, start, true).unwrap();
                }
                let ms = start.elapsed().as_secs_f32() * 1000.0 / FRAMES as f32;
                println!("scale {scale} {pose:?}: {ms:.2} ms per frame every 200 ms, {:.2}% of one core", ms / 2.0);
            }
        }
    }

    #[test]
    fn notes_fit_the_yellow_card() {
        use crate::{report::COPIED, web::Health::*, yellow_card};
        let p = Painter::new(1.0).unwrap();
        let place = layout(0, true).note.unwrap();
        let mut all = vec![COPIED.to_owned(), yellow_card([].iter(), true).unwrap()];
        for h in [Lost, Offline, SignedOut, NoEngine, Stuck] {
            let notes = ["VK", "MAX", "VK"].map(|name| crate::web::words(h, name).flatten().unwrap());
            all.extend((1..=3).map(|n| yellow_card(notes[..n].iter(), false).unwrap()));
            all.push(yellow_card(notes.iter(), true).unwrap());
        }
        for note in all {
            let (w, h) = p.measure(&note, &p.small, place.w - 28.0).unwrap();
            assert!(w <= place.w - 28.0 && h <= place.h, "{note}: {w} x {h}");
        }
        for label in crate::Offer::labels() {
            let (w, h) = p.measure(&label, &p.button, 1000.0).unwrap();
            assert!(w <= BUTTON.w - 8.0 && h <= BUTTON.h, "{label}: {w} x {h}");
        }
        let both = yellow_card(["нужно войти в VK. Нажмите сюда".to_owned()].iter(), true).unwrap();
        assert_eq!(both.matches("ажмите сюда").count(), 1, "one place to click: {both}");
    }

    /// Paints frames as the program does: mostly the cat alone, everything now and then.
    fn leak(name: &str, cards: bool, pose: Pose, note: Option<&str>, full_every: u32, times: u32) {
        let p = Painter::new(1.0).unwrap();
        let now = Instant::now();
        let text = |s: &str| s.to_string();
        let key = Key { source: Source::Mail, id: 1 };
        let card = Card {
            key, version: 0, title: text("Анна 😀"), body: text("Добрый день ❤️"), at: now, url: text(""), by_hand: false
        };
        let cards = if cards { vec![card] } else { Vec::new() };
        let (mut s, mut frame) = (Stage::default(), 0u32);
        crate::leak::check(&format!("paint {name}"), times, crate::leak::DRAWING_CACHE, || {
            frame = frame.wrapping_add(1);
            s.advance(0.03, &cards, note, pose);
            p.paint(&s, now, frame % full_every != 0 && !s.rows_moving).unwrap();
        });
    }

    #[test]
    #[ignore = "slow, run with: cargo test --release leak -- --ignored --nocapture --test-threads=1"]
    fn leak_card() {
        leak("card", true, Pose::Fury, None, 1, 1000);
    }

    #[test]
    #[ignore = "slow, run with: cargo test --release leak -- --ignored --nocapture --test-threads=1"]
    fn leak_asleep() {
        leak("asleep", false, Pose::Sleep, None, 80, 4000);
    }

    #[test]
    #[ignore = "slow, run with: cargo test --release leak -- --ignored --nocapture --test-threads=1"]
    fn leak_size() {
        let mut turn = 0;
        crate::leak::check("change of size", 100, crate::leak::SIZE_CACHE, || {
            turn += 1;
            let p = Painter::new(SIZES[turn % SIZES.len()] as f32 / 100.0).unwrap();
            let mut s = Stage::default();
            s.advance(0.2, &[], Some("Нет связи с VK"), Pose::Awake);
            p.paint(&s, Instant::now(), false).unwrap();
        });
    }

    #[test]
    #[ignore = "slow, run with: cargo test --release leak -- --ignored --nocapture --test-threads=1"]
    fn leak_blind() {
        leak("blind", false, Pose::Blind, Some("Нужно войти в VK. Нажмите сюда"), 160, 4000);
    }
}
