//! Motion: what is drawn right now on the way to what should be drawn. No Windows calls here.
use crate::{
    inbox::{Card, Pose},
    layout::{layout, Rect, CAT, FLOOR, MAX_CARDS},
};

pub struct Row {
    pub card: Card,
    pub y: f32,
    pub shown: f32,
    pub leaving: bool,
}

/// Frames of the cat in a second.
const FPS: f64 = 5.0;

/// Frames of the hanging cat: how far he has swung, and two positions of the paws for each.
pub const LEANS: usize = 7;
pub const PAWS: usize = 2;
/// Radians between two leans.
const LEAN: f32 = 0.08;
/// Milliseconds between frames while he hangs: he must follow the hand.
pub const HANGING: u32 = 30;

#[derive(Default)]
pub struct Stage {
    pub rows: Vec<Row>,
    pub note: String,
    pub note_shown: f32,
    pub more: usize,
    /// What is written on the button under the cat.
    pub button: Option<String>,
    pub pose: Pose,
    /// When the pose began, in seconds since the start.
    since: f64,
    /// Seconds since the start.
    pub time: f64,
    /// Where on the circle he is, in radians.
    pub lap: f64,
    /// The whole floor has to be redrawn, not only his usual place.
    pub on_floor: bool,
    /// Rows are on the move and must be redrawn.
    pub rows_moving: bool,
    /// How far the hand that holds him has moved to the right since the last frame.
    pub hand: f32,
    /// How far he has swung to the right, in radians, and how fast he does.
    lean: f32,
    swing: f32,
}

/// The point of the circle nearest to his usual place, and how far he gets in one frame.
pub const START: f64 = 0.5;
const STRIDE: f64 = 0.24;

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
        // One more frame after he stops, to wipe the last flames.
        self.on_floor = pose == Pose::Fury || self.pose == Pose::Fury;
        if self.pose != pose {
            (self.pose, self.since) = (pose, self.time);
        }
        self.lap = START + self.beat() as f64 * STRIDE;
        self.hang(dt);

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

    /// Swings like a weight on a rope: stays behind the hand and goes on when it stops.
    fn hang(&mut self, dt: f32) {
        let speed = std::mem::take(&mut self.hand) / dt.max(0.001);
        // Without smooth motion there are no frames to swing in.
        if self.pose != Pose::Held || dt > 0.5 {
            (self.lean, self.swing) = (0.0, 0.0);
            return;
        }
        let limit = LEAN * (LEANS / 2) as f32;
        let sway = 0.06 * (self.time * 2.5).sin() as f32;
        let target = (-speed * 0.0005).clamp(-limit, limit) + sway;
        let steps = (dt / 0.01).ceil();
        for _ in 0..steps as u32 {
            self.swing += ((target - self.lean) * 90.0 - self.swing * 3.0) * dt / steps;
            self.lean += self.swing * dt / steps;
        }
    }

    /// Milliseconds until the next frame: cards slide smoothly, the cat has five frames a second.
    pub fn pause(&self) -> u32 {
        if self.rows_moving {
            15
        } else if self.pose == Pose::Held {
            HANGING
        } else {
            let next = (self.beat() + 1) as f64 / FPS - (self.time - self.since);
            ((next * 1000.0).ceil() as u32).clamp(15, 200)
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

    /// The number of the frame to show.
    pub fn frame(&self) -> usize {
        if self.pose != Pose::Held {
            return self.beat();
        }
        let middle = (LEANS / 2) as f32;
        let lean = (self.lean / LEAN).round().clamp(-middle, middle) + middle;
        lean as usize * PAWS + self.beat() / 2 % PAWS
    }

    /// Fifths of a second since the pose began.
    fn beat(&self) -> usize {
        ((self.time - self.since) * FPS + 0.01) as usize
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
        assert_eq!(s.pose, Pose::Angry);
        assert!(!s.rows_moving);
        for (row, place) in s.rows.iter().zip(&layout(2, false).cards) {
            assert_eq!((row.y, row.shown), (place.y, 1.0));
        }
        play(&mut s, 2.0, 60.0, &cards[1..], Pose::Sleep);
        assert_eq!(s.rows.len(), 1, "an answered card leaves");
        assert!(s.pause() > 15, "a sleeping cat is cheap");
    }

    #[test]
    fn the_cat_has_five_frames_a_second() {
        let mut s = Stage::default();
        s.advance(0.03, &[], None, Pose::Fury);
        assert_eq!(s.frame(), 0, "a new pose starts from its first frame");
        let (mut frames, mut time) = (Vec::new(), 0);
        while time < 2000 {
            let pause = s.pause();
            time += pause;
            s.advance(pause as f32 / 1000.0, &[], None, Pose::Fury);
            frames.push(s.frame());
        }
        assert_eq!(frames, (1..=10).collect::<Vec<_>>(), "every frame once");
        s.advance(0.2, &[], None, Pose::Angry);
        assert!(s.on_floor, "the last flames are wiped");
        s.advance(0.2, &[], None, Pose::Angry);
        assert!(!s.on_floor);
    }

    #[test]
    fn he_swings_behind_the_hand() {
        let mut s = Stage::default();
        let mut carry = |speed: f32, seconds: f32| -> Vec<usize> {
            let frame = |_| {
                s.hand = speed * 0.03;
                s.advance(0.03, &[], None, Pose::Held);
                assert_eq!(s.pause(), HANGING);
                s.frame() / PAWS
            };
            (0..(seconds / 0.03) as u32).map(frame).collect()
        };
        let middle = LEANS / 2;
        assert!(carry(0.0, 5.0).iter().all(|l| l.abs_diff(middle) <= 1), "he hangs almost still");
        assert_eq!(carry(900.0, 1.0).last(), Some(&0), "moved to the right, his feet stay on the left");
        assert!(carry(0.0, 0.6).iter().any(|l| *l > middle + 1), "and fly to the right when the hand stops");
        assert!(carry(0.0, 5.0)[100..].iter().all(|l| l.abs_diff(middle) <= 1), "then he calms down");
        assert_eq!(carry(-900.0, 1.0).last(), Some(&(LEANS - 1)));
        assert!(carry(1e9, 1.0).iter().all(|l| *l < LEANS), "whatever the mouse does");
        // Without smooth motion.
        s.hand = 500.0;
        s.advance(5.0, &[], None, Pose::Held);
        assert_eq!(s.frame() / PAWS, middle);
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
                s.advance(1.0 / 60.0, &all[..n], None, pose);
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
        // The card appears in both at the same moment.
        slow.advance(0.0, &[card(1)], None, Pose::Awake);
        fast.advance(0.0, &[card(1)], None, Pose::Awake);
        play(&mut slow, 0.2, 20.0, &[card(1)], Pose::Awake);
        play(&mut fast, 0.2, 100.0, &[card(1)], Pose::Awake);
        assert!((slow.rows[0].shown - fast.rows[0].shown).abs() < 0.01);
    }

    #[test]
    fn one_long_step_arrives_at_once() {
        let mut s = Stage::default();
        s.advance(5.0, &[card(1)], Some("нет связи"), Pose::Nervous);
        s.advance(5.0, &[card(1)], Some("нет связи"), Pose::Nervous);
        assert!(!s.rows_moving && s.note_shown == 1.0);
    }
}
