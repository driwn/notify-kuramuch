//! What is drawn: the cards and Mister Kuramych himself.
use crate::{
    canvas::{then, Canvas, Font, Rgb, STILL},
    inbox::{ago, Card, Source},
    layout::*,
    stage::{Look, Stage},
};
use std::{ops::Deref, time::Instant};
use windows::{
    core::*,
    Foundation::Numerics::Matrix3x2,
    Win32::Graphics::DirectWrite::{DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING},
};

pub const PAPER: Rgb = 0xFFFDF8;
pub const EDGE: Rgb = 0xD9D2C7;
pub const INK: Rgb = 0x2B2624;
pub const GREY: Rgb = 0x8A817A;
pub const WARN: Rgb = 0xFFE9B8;
const FUR: Rgb = 0xEBA45C;
const DARK: Rgb = 0xB87238;
const WHITE: Rgb = 0xFFF9F0;
const SHADE: Rgb = 0xDCCBB8;
const OUTLINE: Rgb = 0x8A6A52;
const OLIVE: Rgb = 0x7C8848;
const PINK: Rgb = 0xEE9C93;

/// The picture of the cat's window.
pub struct Painter {
    canvas: Canvas,
    title: Font,
    body: Font,
    small: Font,
    right: Font,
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
        let (small, right) = (canvas.font(false, 11.5, true)?, canvas.font(false, 11.5, false)?);
        unsafe {
            small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
        }
        Ok(Self { title: canvas.font(true, 14.0, false)?, body: canvas.font(false, 13.0, true)?, small, right, canvas })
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

/// Stretch and turn around a point, then shift.
fn around(x: f32, y: f32, (sx, sy): (f32, f32), degrees: f32, (dx, dy): (f32, f32)) -> Matrix3x2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (a, b, c, d) = (sx * cos, sx * sin, -sy * sin, sy * cos);
    Matrix3x2 { M11: a, M12: b, M21: c, M22: d, M31: x - a * x - c * y + dx, M32: y - b * x - d * y + dy }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn mix_points<const N: usize>(a: [(f32, f32); N], b: [(f32, f32); N], t: f32) -> [(f32, f32); N] {
    std::array::from_fn(|i| (mix(a[i].0, b[i].0, t), mix(a[i].1, b[i].1, t)))
}

fn mix_color(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let part = |shift: u32| (mix((a >> shift & 255) as f32, (b >> shift & 255) as f32, t).round() as u32) << shift;
    part(16) | part(8) | part(0)
}

/// Mister Kuramych, drawn after his photo: white chest and muzzle, ginger cap with a white blaze,
/// tall ears, olive eyes, striped tail. Lives in his own box, CAT_W by CAT_H.
pub struct Cat<'a> {
    pub p: &'a Canvas,
    pub s: &'a Stage,
    pub x: f32,
    pub y: f32,
}

/// Outline width. He is mostly white and would vanish on a white window without it.
const RIM: f32 = 1.5;
/// Centre of the sitting cat.
const MID: f32 = 62.0;
const GROUND: f32 = 118.5;

impl Cat<'_> {
    fn oval(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgb) -> Result<()> {
        self.p.oval(self.x + cx, self.y + cy, rx, ry, c)
    }

    fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: Rgb) -> Result<()> {
        self.p.line((self.x + a.0, self.y + a.1), (self.x + b.0, self.y + b.1), w, c)
    }

    fn shape(&self, points: &[(f32, f32)], round: f32, c: Rgb) -> Result<()> {
        let moved: Vec<_> = points.iter().map(|q| (self.x + q.0, self.y + q.1)).collect();
        self.p.shape(&moved, round, c)
    }

    fn curve(&self, q: [(f32, f32); 4], w: f32, c: Rgb) -> Result<()> {
        self.p.curve(q.map(|q| (self.x + q.0, self.y + q.1)), w, c)
    }

    fn tail(&self, q: [(f32, f32); 4], fur: Rgb, dark: Rgb) -> Result<()> {
        self.curve(q, 11.0 + 2.0 * RIM, OUTLINE)?;
        self.curve(q, 11.0, fur)?;
        for t in [0.28f32, 0.46, 0.64, 0.82] {
            let u = 1.0 - t;
            let sum = |k: [f32; 4], f: fn(&(f32, f32)) -> f32| -> f32 { k.iter().zip(&q).map(|(k, p)| k * f(p)).sum() };
            let place = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let slope = [-u * u, u * u - 2.0 * u * t, 2.0 * u * t - t * t, t * t];
            let (x, y) = (sum(place, |p| p.0), sum(place, |p| p.1));
            let (dx, dy) = (sum(slope, |p| p.0), sum(slope, |p| p.1));
            let k = 3.7 / dx.hypot(dy).max(0.001);
            self.line((x - dy * k, y + dx * k), (x + dy * k, y - dx * k), 3.4, dark)?;
        }
        Ok(())
    }

    fn closed_eye(&self, cx: f32, cy: f32, w: f32) -> Result<()> {
        self.curve([(cx - w, cy), (cx - w * 0.5, cy + 4.5), (cx + w * 0.5, cy + 4.5), (cx + w, cy)], 2.4, INK)
    }

    fn happy_eye(&self, cx: f32, cy: f32, w: f32) -> Result<()> {
        self.curve([(cx - w, cy + 3.0), (cx - w * 0.5, cy - 4.5), (cx + w * 0.5, cy - 4.5), (cx + w, cy + 3.0)], 2.6, INK)
    }

    fn heart(&self, x: f32, y: f32, s: f32) -> Result<()> {
        for (grow, c) in [(1.6, WHITE), (0.0, 0xE8565B)] {
            self.oval(x - s * 0.5, y, s * 0.6 + grow, s * 0.6 + grow, c)?;
            self.oval(x + s * 0.5, y, s * 0.6 + grow, s * 0.6 + grow, c)?;
            self.shape(&[(x - s * 0.95, y + s * 0.3), (x + s * 0.95, y + s * 0.3), (x, y + s * 1.3)], 1.0 + grow * 2.0, c)?;
        }
        Ok(())
    }

    fn alpha(&self, a: f32) {
        self.p.alpha.set(a.clamp(0.0, 1.0));
    }

    /// Asleep and sitting are two drawings: one stretches, the other rises from a crouch.
    pub fn draw(&self) -> Result<()> {
        let (s, look) = (self.s, &self.s.look);
        let (x, y) = (self.x + MID, self.y + GROUND);
        if look.awake < 0.4 {
            let wake = look.awake / 0.4;
            let breath = s.wave(1.7) * (1.0 - wake);
            self.p.transform(around(x, y, (1.0 - breath * 0.006, 1.0 + breath * 0.022 + wake * 0.12), 0.0, (0.0, 0.0)));
            self.asleep()?;
            self.p.transform(STILL);
            self.dream(1.0 - wake)
        } else if look.run > 0.3 {
            self.running((look.run - 0.3) / 0.7)
        } else {
            let up = (look.awake - 0.4) / 0.6;
            let stretch = (up * std::f32::consts::PI).sin() * 0.05;
            let hop = look.joy * s.wave(6.5).abs() * 5.0;
            let tremble = look.anger * s.wave(23.0) * 0.5;
            let crouch = look.run / 0.3; // before the jump
            let size = (mix(1.1, 1.0, up) - stretch + crouch * 0.1, mix(0.72, 1.0, up) + stretch + s.wave(2.1) * 0.008 - crouch * 0.25);
            let body = around(x, y, size, 0.0, (tremble, -hop));
            self.p.transform(body);
            self.sitting(look, body)?;
            self.p.transform(STILL);
            self.hearts(look.joy)
        }
    }

    fn dream(&self, strength: f32) -> Result<()> {
        for i in 0..3 {
            let p = self.s.float(i, 3, 0.22);
            self.alpha(strength * (p * std::f32::consts::PI).sin() * 1.3);
            let (x, y, z) = (76.0 + p * 34.0 + self.s.wave(1.3) * 1.5, 56.0 - p * 44.0, 2.6 + p * 4.2);
            for (w, c) in [(5.0, WHITE), (2.2, GREY)] {
                self.line((x - z, y - z), (x + z, y - z), w, c)?;
                self.line((x + z, y - z), (x - z, y + z), w, c)?;
                self.line((x - z, y + z), (x + z, y + z), w, c)?;
            }
        }
        self.alpha(1.0);
        Ok(())
    }

    fn hearts(&self, joy: f32) -> Result<()> {
        if joy > 0.01 {
            for (i, x) in [115.0, 11.0, 104.0].into_iter().enumerate() {
                let p = self.s.float(i, 3, 0.6);
                self.alpha(joy * (p * std::f32::consts::PI).sin() * 1.3);
                self.heart(x + self.s.wave(3.0) * 2.0, 46.0 - p * 34.0, 3.5 + p * 2.5)?;
            }
            self.alpha(1.0);
        }
        Ok(())
    }

    /// Runs along an oval seen in perspective: closer is larger. The fire follows the same path.
    fn running(&self, speed: f32) -> Result<()> {
        const PUFFS: usize = 26;
        let home = (self.x + MID, self.y + 110.0);
        let place = |lap: f32| {
            let (sin, cos) = lap.sin_cos();
            let (x, y) = (WIDTH / 2.0 + 98.0 * cos, self.y + 86.0 + 25.0 * sin);
            (mix(home.0, x, speed), mix(home.1, y, speed), 1.05 + 0.19 * sin)
        };
        let lap = self.s.lap as f32;
        let (x, y, size) = place(lap);
        let fire = |front: bool| -> Result<()> {
            for i in (0..PUFFS).rev() {
                let age = i as f32 / PUFFS as f32;
                let (fx, fy, k) = place(lap - 0.16 - age * 2.3);
                if (fy > y) == front {
                    self.flame(fx, fy - 5.0, k, age, i, speed)?;
                }
            }
            Ok(())
        };
        fire(false)?;
        // He turns at the ends of the oval, so there he is seen almost from the front.
        let side = -lap.sin();
        let facing = side.signum() * side.abs().max(0.4);
        let gallop = self.s.time as f32 * 15.0;
        let (hop, pitch) = (gallop.sin().abs() * 4.0, gallop.cos() * 5.0 * facing.signum());
        self.p.transform(around(0.0, 0.0, (facing * size, size), pitch, (x, y - hop)));
        Cat { x: 0.0, y: 0.0, ..*self }.gallop(gallop)?;
        self.p.transform(STILL);
        fire(true)
    }

    fn flame(&self, x: f32, y: f32, size: f32, age: f32, index: usize, strength: f32) -> Result<()> {
        let flicker = (self.s.time as f32 * 19.0 + index as f32 * 1.9).sin();
        let r = size * mix(9.5, 2.0, age) * (1.0 + flicker * 0.18);
        let (x, y) = (x - self.x, y - self.y - age * 15.0);
        self.alpha(strength * (1.0 - age).powf(0.6));
        for (k, c) in [(1.0, mix_color(0xF2501E, 0x9C2A18, age)), (0.68, mix_color(0xFF9B22, 0xD8501E, age)), (0.36, 0xFFE58A)] {
            let r = r * k;
            self.oval(x, y, r * 0.85, r * 0.8, c)?;
            self.shape(&[(x - r * 0.7, y - r * 0.2), (x + r * 0.7, y - r * 0.2), (x + flicker * r * 0.4, y - r * 1.9)], 1.0, c)?;
        }
        self.alpha(1.0);
        Ok(())
    }

    /// Side view, facing right, feet at the origin.
    fn gallop(&self, beat: f32) -> Result<()> {
        let (fur, dark) = (0xE8743F, 0xA8431F);
        let leg = |hip: (f32, f32), delay: f32, c: Rgb| -> Result<()> {
            let (sin, cos) = (beat + delay).sin_cos();
            let paw = (hip.0 + sin * 14.0, -3.5 - cos.max(0.0) * 7.0);
            self.line(hip, paw, 7.0 + 2.0 * RIM, OUTLINE)?;
            self.line(hip, paw, 7.0, c)?;
            self.oval(paw.0 + 1.5, paw.1, 4.6, 3.4, WHITE)
        };
        leg((14.0, -17.0), 0.6, SHADE)?;
        leg((-15.0, -17.0), 3.7, dark)?;
        let wave = (beat * 0.6).sin() * 5.0;
        self.tail([(-20.0, -24.0), (-32.0, -30.0), (-40.0, -22.0 + wave), (-51.0, -30.0 - wave)], fur, dark)?;
        self.oval(0.0, -23.0, 26.0 + RIM, 13.0 + RIM, OUTLINE)?;
        self.oval(0.0, -23.0, 26.0, 13.0, fur)?;
        self.oval(4.0, -16.5, 19.0, 6.0, WHITE)?;
        for x in [-14.0, -5.0, 4.0] {
            self.line((x, -34.0), (x - 1.5, -27.0), 3.6, dark)?;
        }
        leg((18.0, -17.0), 0.0, WHITE)?;
        leg((-18.0, -18.0), 3.1, fur)?;
        let ears = [[(13.0, -41.0), (8.0, -54.0), (24.0, -45.0)], [(24.0, -45.0), (22.0, -59.0), (34.0, -42.0)]];
        for e in &ears {
            self.shape(e, 3.0 + 2.0 * RIM, OUTLINE)?;
        }
        self.oval(25.0, -34.0, 15.5 + RIM, 13.5 + RIM, OUTLINE)?;
        for e in &ears {
            self.shape(e, 3.0, fur)?;
        }
        self.oval(25.0, -34.0, 15.5, 13.5, fur)?;
        self.oval(31.0, -29.0, 9.0, 7.5, WHITE)?;
        for (x, k) in [(23.0, 1.0), (34.0, 0.8)] {
            self.oval(x, -37.0, 4.6 * k, 4.8, INK)?;
            self.oval(x, -37.0, 3.7 * k, 3.9, 0xA9B85C)?;
            self.oval(x + 0.8, -36.8, 1.3, 3.2, INK)?;
        }
        self.line((16.5, -44.5), (26.5, -40.5), 3.2, dark)?;
        self.line((38.5, -44.0), (32.0, -40.5), 3.2, dark)?;
        self.oval(32.5, -25.8, 5.0, 3.0, 0x7A2222)?;
        self.shape(&[(31.5, -31.5), (35.0, -31.5), (33.3, -29.8)], 1.6, PINK)
    }

    fn asleep(&self) -> Result<()> {
        let flick = self.s.ear_twitch() * 4.0;
        let ears = [[(16.0, 74.0), (14.0, 48.0), (35.0, 61.0)], [(66.0, 74.0), (68.0 + flick, 48.0 + flick * 0.7), (47.0, 61.0)]];
        self.oval(74.0, 93.0, 50.0 + RIM, 24.5 + RIM, OUTLINE)?;
        self.oval(74.0, 93.0, 50.0, 24.5, FUR)?;
        for (x, y) in [(80.0, 72.5), (92.0, 74.0), (104.0, 78.5)] {
            self.curve([(x, y), (x + 4.0, y + 4.0), (x + 4.0, y + 8.0), (x + 2.0, y + 12.0)], 4.0, DARK)?;
        }
        self.oval(72.0, 105.0, 38.0, 12.0, WHITE)?;
        let tip = self.s.wag.sin() as f32;
        self.tail([(117.0, 98.0), (118.0, 115.0), (86.0, 113.0), (57.0 + tip * 1.5, 109.5 - tip * 1.5)], FUR, DARK)?;
        for e in &ears {
            self.shape(e, 4.0 + 2.0 * RIM, OUTLINE)?;
        }
        self.oval(41.0, 83.0, 31.0 + RIM, 25.0 + RIM, OUTLINE)?;
        for e in &ears {
            self.shape(e, 4.0, FUR)?;
        }
        self.shape(&[(20.0, 67.0), (19.0, 56.0), (29.0, 62.0)], 3.0, PINK)?;
        self.shape(&[(62.0, 67.0), (63.0 + flick * 0.8, 56.0 + flick * 0.5), (53.0, 62.0)], 3.0, PINK)?;
        self.oval(41.0, 83.0, 31.0, 25.0, FUR)?;
        self.oval(41.0, 93.5, 27.0, 14.0, WHITE)?;
        self.shape(&[(40.0, 67.0), (42.0, 67.0), (47.0, 86.0), (35.0, 86.0)], 3.0, WHITE)?;
        self.closed_eye(27.0, 83.0, 6.0)?;
        self.closed_eye(55.0, 83.0, 6.0)?;
        self.shape(&[(39.3, 90.0), (42.7, 90.0), (41.0, 92.2)], 2.6, PINK)?;
        self.curve([(41.0, 94.0), (40.0, 98.0), (36.0, 98.0), (35.0, 96.0)], 1.5, INK)?;
        self.curve([(41.0, 94.0), (42.0, 98.0), (46.0, 98.0), (47.0, 96.0)], 1.5, INK)
    }

    fn sitting(&self, look: &Look, body: Matrix3x2) -> Result<()> {
        let (fur, dark) = (mix_color(FUR, 0xE8743F, look.anger), mix_color(DARK, 0xA8431F, look.anger));
        let wag = |delay: f64| (self.s.wag - delay).sin() as f32;
        let swing = 4.5 + look.anger * 2.5;
        // The wave runs from the root of the tail to its tip.
        let raised = [(98.0, 108.0), (118.0, 112.0), (119.0 + swing * wag(0.5), 86.0), (110.0 + swing * 1.2 * wag(1.2), 64.0)];
        let wrapped = [(107.0, 101.0), (110.0, 115.0), (92.0, 114.0), (66.0, 108.0 - 1.8 * wag(0.0))];
        let tail = mix_points(wrapped, raised, look.tail);
        if look.tail > 0.5 {
            self.tail(tail, fur, dark)?;
        }
        let haunch = (85.0, 94.0, 26.0, 24.0);
        let chest = (MID, 84.0, 23.0, 30.0);
        let paws = [(53.0, 113.0, 9.5, 5.0), (71.0, 113.0, 9.5, 5.0)];
        let legs = [(54.0, 101.0, 8.5, 15.0), (70.0, 101.0, 8.5, 15.0)];
        for (x, y, rx, ry) in [haunch, chest].into_iter().chain(paws).chain(legs) {
            self.oval(x, y, rx + RIM, ry + RIM, OUTLINE)?;
        }
        self.oval(haunch.0, haunch.1, haunch.2, haunch.3, fur)?;
        self.oval(88.0, 109.0, 19.0, 8.5, WHITE)?;
        self.oval(76.0, 103.0, 8.0, 12.0, WHITE)?;
        for (x, y, rx, ry) in [chest].into_iter().chain(legs).chain(paws) {
            self.oval(x, y, rx, ry, WHITE)?;
        }
        if look.hide < 0.5 {
            self.line((MID, 98.0), (MID, 114.0), 1.5, SHADE)?;
        }
        self.curve([(80.0, 92.0), (84.0, 98.0), (83.0, 106.0), (80.0, 111.0)], 1.5, SHADE)?;
        for x in [50.0, 55.0, 69.0, 74.0] {
            self.line((x, 113.5), (x, 116.0), 1.3, SHADE)?;
        }
        if look.tail <= 0.5 {
            self.tail(tail, fur, dark)?;
        }

        let tilt = self.s.wave(0.9) * 1.6 + look.joy * self.s.wave(6.5) * 4.0 + look.hide * 3.0;
        self.p.transform(then(around(self.x + MID, self.y + 72.0, (1.0, 1.0), tilt, (0.0, look.hide * 3.0)), body));
        self.head(look, fur, dark)?;
        self.p.transform(body);
        if look.hide > 0.01 {
            self.cover_eyes(look.hide)?;
        }
        Ok(())
    }

    fn head(&self, look: &Look, fur: Rgb, dark: Rgb) -> Result<()> {
        // Ears: tall when calm, flat to the sides when angry.
        let flick = self.s.ear_twitch() * (1.0 - look.anger) * 3.5;
        let ear = |m: f32, inner: bool| {
            let mut p = if inner {
                mix_points([(25.5, 26.0), (26.5, 13.5), (16.5, 20.0)], [(34.0, 31.0), (40.0, 18.5), (27.0, 23.0)], look.anger)
            } else {
                mix_points([(28.0, 33.0), (30.0, 5.0), (9.0, 19.5)], [(33.0, 40.0), (46.0, 13.0), (16.0, 22.0)], look.anger)
            };
            if m > 0.0 {
                p[1] = (p[1].0 + flick, p[1].1 + flick * 0.6);
            }
            p.map(|(x, y)| (MID + m * x, y))
        };
        for m in [-1.0, 1.0] {
            self.shape(&ear(m, false), 4.0 + 2.0 * RIM, OUTLINE)?;
        }
        self.oval(MID, 46.0, 34.0 + RIM, 29.0 + RIM, OUTLINE)?;
        for m in [-1.0, 1.0] {
            self.shape(&ear(m, false), 4.0, fur)?;
            self.shape(&ear(m, true), 3.0, PINK)?;
        }
        self.oval(MID, 46.0, 34.0, 29.0, fur)?;
        self.oval(MID, 58.8, 30.0, 16.2, WHITE)?;
        self.shape(&[(MID - 1.0, 28.0), (MID + 1.0, 28.0), (MID + 7.0, 52.0), (MID - 7.0, 52.0)], 3.0, WHITE)?;
        let open = (1.0 - self.s.blink()).max(0.0);
        for m in [-1.0f32, 1.0] {
            let (x, y) = (MID + m * 15.5, 46.0);
            self.line((MID + m * 7.0, 20.5), (MID + m * 8.0, 28.0), 3.0, dark)?;
            self.line((MID + m * 14.0, 22.5), (MID + m * 15.0, 28.0), 3.0, dark)?;
            self.eye(look, x, y, open)?;
            if look.anger > 0.01 {
                let lift = (1.0 - look.anger) * 7.0;
                self.alpha(look.anger * 1.5);
                self.line((MID + m * 27.0, 31.0 - lift), (MID + m * 8.0, 40.0 - lift), 5.0, dark)?;
                self.alpha(1.0);
            }
            let nervous = look.alarm * self.s.wave(9.0) * 0.8;
            for dy in [0.0, 5.0] {
                self.line((MID + m * 22.0, 61.0 + dy), (MID + m * 43.0, 58.5 + dy * 1.8 + nervous), 1.2, OUTLINE)?;
            }
        }
        self.shape(&[(MID - 2.6, 56.0), (MID + 2.6, 56.0), (MID, 59.0)], 3.0, PINK)?;
        self.mouth(look)
    }

    fn eye(&self, look: &Look, x: f32, y: f32, open: f32) -> Result<()> {
        if look.joy > 0.5 {
            return self.happy_eye(x, y, 6.5);
        }
        let open = open * (1.0 - look.joy * 1.4).max(0.0);
        if open < 0.25 {
            return self.closed_eye(x, y, 6.5);
        }
        let wide = look.alarm * 1.8;
        self.oval(x, y, 7.6 + wide, (7.8 + wide) * open, INK)?;
        self.oval(x, y, 6.2 + wide, (6.6 + wide) * open, mix_color(OLIVE, 0xA9B85C, look.alarm))?;
        let pupil = (mix(mix(4.6, 4.0, look.alarm), 2.4, look.anger), mix(mix(5.6, 4.6, look.alarm), 7.0, look.anger));
        self.oval(x, y, pupil.0, pupil.1 * open, INK)?;
        if open > 0.7 {
            self.oval(x + 2.3, y - 3.0, 1.9, 2.1, 0xFFFFFF)?;
        }
        Ok(())
    }

    fn mouth(&self, look: &Look) -> Result<()> {
        let gasp = look.alarm * (1.0 - look.anger);
        let smile = 1.0 - gasp.max(look.anger).max(look.joy);
        if smile > 0.02 {
            self.alpha(smile);
            for m in [-1.0f32, 1.0] {
                self.curve([(MID, 61.0), (MID + m, 66.0), (MID + m * 7.0, 66.0), (MID + m * 8.0, 63.0)], 1.7, INK)?;
            }
            self.alpha(1.0);
        }
        if gasp > 0.05 {
            self.oval(MID, 66.0, 4.2 * gasp, 4.8 * gasp, 0x8E3B3B)?;
        }
        if look.joy > 0.05 {
            let k = look.joy;
            self.oval(MID, 65.5, 6.5 * k, 5.5 * k, 0x8E3B3B)?;
            self.oval(MID, 68.0, 4.0 * k, 2.6 * k, PINK)?;
            self.oval(MID, 61.2, 8.0 * k, 2.4 * k, WHITE)?;
        }
        if look.anger > 0.05 {
            let k = look.anger;
            self.oval(MID, 66.5, 10.0 * k, 5.6 * k, 0x7A2222)?;
            for m in [-1.0f32, 1.0] {
                let x = MID + m * 5.5 * k;
                self.shape(&[(x - 1.5 * k, 62.8), (x + 1.5 * k, 62.8), (x, 62.8 + 3.2 * k)], 1.5 * k, 0xFFFFFF)?;
            }
        }
        Ok(())
    }

    /// Both paws over the eyes, one slides down now and then to peek.
    fn cover_eyes(&self, hide: f32) -> Result<()> {
        self.alpha(hide * 3.0);
        for m in [-1.0f32, 1.0] {
            let peek = if m > 0.0 { self.s.peek() * 11.0 } else { 0.0 };
            let elbow = (MID + m * mix(9.0, 21.0, hide), mix(100.0, 84.0, hide));
            let paw = (MID + m * mix(9.0, 14.5, hide), mix(110.0, 49.0, hide) + peek);
            self.line(elbow, paw, 14.0 + 2.0 * RIM, OUTLINE)?;
            self.oval(paw.0, paw.1, 10.5 + RIM, 9.0 + RIM, OUTLINE)?;
            self.line(elbow, paw, 14.0, WHITE)?;
            self.oval(paw.0, paw.1, 10.5, 9.0, WHITE)?;
            for dx in [-4.0, 0.0, 4.0] {
                self.line((paw.0 + dx, paw.1 - 7.0), (paw.0 + dx, paw.1 - 3.5), 1.4, SHADE)?;
            }
        }
        self.alpha(1.0);
        Ok(())
    }
}

/// His face as an icon of the given size in pixels, with a dot in the corner when there is news.
pub fn icon(pixels: i32, look: &Look, dot: Option<Rgb>) -> Result<Canvas> {
    const BOX: f32 = 76.0;
    let p = Canvas::new(BOX, BOX, pixels as f32 / BOX)?;
    p.draw(None, || {
        Cat { p: &p, s: &Stage::default(), x: BOX / 2.0 - MID, y: -1.0 }.head(
            look,
            mix_color(FUR, 0xE8743F, look.anger),
            mix_color(DARK, 0xA8431F, look.anger),
        )?;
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
    use crate::inbox::{Key, Pose};

    #[test]
    #[ignore = "a measurement, run with: cargo test --release speed -- --ignored --nocapture"]
    fn speed() {
        const FRAMES: u32 = 600;
        for scale in [1.0, 1.5] {
            let p = Painter::new(scale).unwrap();
            for pose in [Pose::Sleep, Pose::Awake, Pose::Angry, Pose::Fury] {
                let mut s = Stage::default();
                (0..80).for_each(|_| s.advance(0.031, &[], None, pose));
                let start = Instant::now();
                for _ in 0..FRAMES {
                    s.advance(0.0156, &[], None, pose);
                    p.paint(&s, start, true).unwrap();
                }
                let ms = start.elapsed().as_secs_f32() * 1000.0 / FRAMES as f32;
                let pause = s.pause(ms);
                println!("scale {scale} {pose:?}: {ms:.2} ms per frame every {pause} ms, {:.1}% of one core", ms * 100.0 / pause as f32);
            }
        }
    }

    #[test]
    fn notes_about_a_crash_fit() {
        use crate::report::{CLICK, COPIED, CRASHED};
        let p = Painter::new(1.0).unwrap();
        let place = layout(0, true).note.unwrap();
        for note in [format!("{CRASHED}\n{CLICK}"), format!("Chrome закрыт, сообщения VK не вижу\n{CLICK}"), COPIED.into()] {
            let (w, h) = p.measure(&note, &p.small, place.w - 28.0).unwrap();
            assert!(w <= place.w - 28.0 && h <= place.h, "{note}: {w} x {h}");
        }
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
    fn leak_blind() {
        leak("blind", false, Pose::Blind, Some("Chrome закрыт, личку VK не вижу"), 160, 4000);
    }
}
