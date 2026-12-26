//! Motion: what is drawn right now on the way to what should be drawn. No Windows calls here.
use crate::{
    inbox::{Card, Pose},
    layout::{layout, Rect, CAT, FLOOR, MAX_CARDS},
};
use std::f64::consts::PI;

/// How strongly each feeling shows, from 0 to 1. They blend, so the cat never jumps between poses.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Look {
    /// 0 is curled up asleep, 1 is sitting.
    pub awake: f32,
    pub alarm: f32,
    pub anger: f32,
    pub joy: f32,
    /// Paws over the eyes.
    pub hide: f32,
    /// 0 is wrapped around the paws, 1 is raised.
    pub tail: f32,
    /// Running in circles.
    pub run: f32,
}

impl Look {
    pub fn of(pose: Pose) -> Self {
        let up = Self { awake: 1.0, ..Default::default() };
        match pose {
            Pose::Sleep => Self::default(),
            Pose::Awake => up,
            Pose::Nervous => Self { alarm: 1.0, tail: 1.0, ..up },
            Pose::Angry => Self { alarm: 1.0, anger: 1.0, tail: 1.0, ..up },
            Pose::Fury => Self { alarm: 1.0, anger: 1.0, tail: 1.0, run: 1.0, ..up },
            Pose::Blind => Self { hide: 1.0, ..up },
            Pose::Happy => Self { joy: 1.0, tail: 1.0, ..up },
        }
    }

    fn parts(&mut self) -> [&mut f32; 7] {
        [&mut self.awake, &mut self.alarm, &mut self.anger, &mut self.joy, &mut self.hide, &mut self.tail, &mut self.run]
    }
}

pub struct Row {
    pub card: Card,
    pub y: f32,
    pub shown: f32,
    pub leaving: bool,
}

#[derive(Default)]
pub struct Stage {
    pub rows: Vec<Row>,
    pub note: String,
    pub note_shown: f32,
    pub more: usize,
    pub look: Look,
    /// Seconds since the start.
    pub time: f64,
    /// Phase of the tail, kept apart from time so that a change of speed does not make it jump.
    pub wag: f64,
    /// Where on the circle he is, in radians.
    pub lap: f64,
    /// The whole floor has to be redrawn, not only his usual place.
    pub on_floor: bool,
    /// Rows are on the move and must be redrawn.
    pub rows_moving: bool,
    look_moving: bool,
}

/// About a tenth of one processor core at 64 frames a second.
const CHEAP_MS: f32 = 1.5;

/// The point of the circle nearest to his usual place.
const START: f64 = 0.5;

/// Moves towards the target at the same speed whatever the frame rate is. True while on the way.
fn ease(v: &mut f32, target: f32, dt: f32, speed: f32) -> bool {
    *v += (target - *v) * (1.0 - (-speed * dt).exp());
    if (target - *v).abs() < 0.004 {
        *v = target;
    }
    *v != target
}

impl Stage {
    pub fn advance(&mut self, dt: f32, cards: &[Card], note: Option<&str>, pose: Pose) {
        self.time += dt as f64;
        let speed = match pose {
            Pose::Sleep => 1.1,
            Pose::Awake | Pose::Blind => 2.4,
            Pose::Nervous => 6.0,
            Pose::Happy => 8.0,
            Pose::Angry | Pose::Fury => 10.0,
        };
        self.wag = (self.wag + dt as f64 * speed) % (2.0 * PI);

        // One more frame after he stops, to wipe the last flames.
        self.on_floor = self.look.run > 0.0 || pose == Pose::Fury;
        self.lap = if self.look.run > 0.0 { (self.lap + dt as f64 * 2.9) % (2.0 * PI) } else { START };

        let mut target = Look::of(pose);
        self.look_moving = false;
        for (v, t) in self.look.parts().into_iter().zip(target.parts()) {
            self.look_moving |= ease(v, *t, dt, 7.0);
        }

        let places = layout(cards.len(), note.is_some());
        let visible = &cards[..cards.len().min(MAX_CARDS)];
        let more = cards.len() - visible.len();
        self.rows_moving = self.more != more;
        self.more = more;
        if let Some(note) = note.filter(|n| *n != self.note) {
            self.note = note.to_owned();
            self.rows_moving = true;
        }
        self.rows_moving |= ease(&mut self.note_shown, note.is_some() as u8 as f32, dt, 10.0);
        for row in &mut self.rows {
            row.leaving = !visible.iter().any(|c| c.key == row.card.key);
        }
        for (card, place) in visible.iter().zip(&places.cards) {
            match self.rows.iter_mut().find(|r| r.card.key == card.key) {
                Some(row) => {
                    self.rows_moving |= row.card.version != card.version;
                    row.card = card.clone();
                    self.rows_moving |= ease(&mut row.y, place.y, dt, 12.0);
                    self.rows_moving |= ease(&mut row.shown, 1.0, dt, 9.0);
                }
                None => {
                    self.rows.push(Row { card: card.clone(), y: place.y, shown: 0.0, leaving: false });
                    self.rows_moving = true;
                }
            }
        }
        let rows_moving = &mut self.rows_moving;
        self.rows.retain_mut(|row| {
            if !row.leaving {
                return true;
            }
            *rows_moving = true;
            ease(&mut row.shown, 0.0, dt, 14.0) && row.shown > 0.02
        });
    }

    /// Milliseconds until the next frame: smooth on the move, sparing at rest. Multiples of the
    /// 15.6 ms Windows timer step keep the rhythm even.
    ///
    /// Other moves are over in a moment, but he may run for hours: on a slow computer, where a frame
    /// takes long, the run gets half as many frames.
    pub fn pause(&self, frame_ms: f32) -> u32 {
        if self.rows_moving || self.look_moving || (self.look.run > 0.0 && frame_ms < CHEAP_MS) {
            15
        } else if self.look.awake > 0.0 {
            31
        } else {
            62
        }
    }

    /// The part of the window that changes when only the cat moves.
    pub fn cat_area(&self) -> Rect {
        if self.on_floor {
            FLOOR
        } else {
            CAT
        }
    }

    pub fn wave(&self, speed: f64) -> f32 {
        (self.time * speed).sin() as f32
    }

    /// How closed the eyes are.
    pub fn blink(&self) -> f32 {
        pulse(self.time, 4.7, 0.2).max(pulse(self.time + 3.0, 12.9, 0.2))
    }

    pub fn ear_twitch(&self) -> f32 {
        pulse(self.time, 8.3, 0.35)
    }

    /// One paw slides down to look whether the source is back.
    pub fn peek(&self) -> f32 {
        let t = (self.time % 5.0) as f32;
        smooth((t - 3.0) / 0.35) * (1.0 - smooth((t - 4.4) / 0.35))
    }

    /// Progress from 0 to 1 of one of several things that float up one after another.
    pub fn float(&self, index: usize, count: usize, speed: f64) -> f32 {
        ((self.time * speed + index as f64 / count as f64) % 1.0) as f32
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A short bump from 0 to 1 and back once in a period.
fn pulse(time: f64, period: f64, length: f64) -> f32 {
    let t = time % period / length;
    if t < 1.0 {
        (t * PI).sin() as f32
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::{Key, Source};
    use std::time::Instant;

    fn card(id: u64) -> Card {
        let key = Key { source: Source::Personal, id };
        Card { key, version: 0, title: String::new(), body: String::new(), at: Instant::now(), url: String::new(), by_hand: false }
    }

    fn play(s: &mut Stage, seconds: f32, fps: f32, cards: &[Card], pose: Pose) {
        for _ in 0..(seconds * fps) as u32 {
            s.advance(1.0 / fps, cards, None, pose);
        }
    }

    #[test]
    fn settles_where_the_layout_says() {
        let mut s = Stage::default();
        let cards = [card(1), card(2)];
        play(&mut s, 2.0, 60.0, &cards, Pose::Angry);
        assert_eq!(s.look, Look::of(Pose::Angry));
        assert!(!s.rows_moving);
        for (row, place) in s.rows.iter().zip(&layout(2, false).cards) {
            assert_eq!((row.y, row.shown), (place.y, 1.0));
        }
        play(&mut s, 2.0, 60.0, &cards[1..], Pose::Sleep);
        assert_eq!(s.rows.len(), 1, "an answered card leaves");
        assert_eq!(s.pause(0.5), 62, "a sleeping cat is cheap");
    }

    #[test]
    fn long_run_spares_a_slow_computer() {
        let mut s = Stage::default();
        play(&mut s, 2.0, 60.0, &[], Pose::Fury);
        assert_eq!((s.pause(0.5), s.pause(5.0)), (15, 31));
        play(&mut s, 2.0, 60.0, &[], Pose::Angry);
        assert_eq!(s.pause(0.5), 31);
    }

    #[test]
    fn nothing_jumps_between_frames() {
        let mut s = Stage::default();
        let all: Vec<Card> = (0..6).map(card).collect();
        let script = [
            (0, Pose::Sleep),
            (1, Pose::Awake),
            (6, Pose::Nervous),
            (5, Pose::Angry),
            (5, Pose::Fury),
            (0, Pose::Happy),
            (0, Pose::Blind),
            (0, Pose::Sleep),
        ];
        for (n, pose) in script {
            for _ in 0..90 {
                let before: Vec<_> = s.rows.iter().map(|r| (r.card.key, r.y, r.shown)).collect();
                let mut look = s.look;
                s.advance(1.0 / 60.0, &all[..n], None, pose);
                for (a, b) in look.parts().into_iter().zip(s.look.parts()) {
                    assert!((*a - *b).abs() < 0.13);
                }
                for (key, y, shown) in before {
                    if let Some(r) = s.rows.iter().find(|r| r.card.key == key) {
                        assert!((r.y - y).abs() < 60.0 && (r.shown - shown).abs() < 0.25);
                    }
                }
            }
        }
    }

    #[test]
    fn speed_does_not_depend_on_the_frame_rate() {
        let (mut slow, mut fast) = (Stage::default(), Stage::default());
        play(&mut slow, 0.2, 20.0, &[], Pose::Awake);
        play(&mut fast, 0.2, 100.0, &[], Pose::Awake);
        assert!((slow.look.awake - fast.look.awake).abs() < 0.01);
    }

    #[test]
    fn one_long_step_arrives_at_once() {
        let mut s = Stage::default();
        s.advance(5.0, &[card(1)], Some("нет связи"), Pose::Nervous);
        s.advance(5.0, &[card(1)], Some("нет связи"), Pose::Nervous);
        assert!(!s.rows_moving && !s.look_moving && s.note_shown == 1.0);
    }
}
