//! Where everything is, in units of 1/96 inch. The window has a fixed size, the cat sits in its
//! bottom right corner and rows are stacked above him. Empty places let clicks through.
pub const WIDTH: f32 = 300.0;
pub const MAX_CARDS: usize = 4;
pub const CAT_W: f32 = 132.0;
pub const CAT_H: f32 = 120.0;
pub const CARD_H: f32 = 70.0;
const GAP: f32 = 7.0;
const MORE_H: f32 = 22.0;
const NOTE_H: f32 = 40.0;
/// The rows and the cat. Below him there is room for one button.
pub const ROWS: f32 = MAX_CARDS as f32 * (CARD_H + GAP) + MORE_H + GAP + NOTE_H + GAP + CAT_H;
pub const BELOW: f32 = 32.0;
pub const HEIGHT: f32 = ROWS + BELOW;

/// Where he is held when dragged, from the top left corner of his place.
const SCRUFF: (f32, f32) = (CAT_W / 2.0, 6.0);
/// How far the mouse goes until he hangs exactly under it.
const PULL: f32 = 40.0;

/// Sizes to choose from, in percent.
pub const SIZES: [u32; 6] = [75, 100, 125, 150, 175, 200];

/// The largest size up to the wanted one with which all rows fit the height of the screen. `scale`
/// is how many pixels a unit takes at 100%, and this size is always allowed.
pub fn fitting(wanted: u32, scale: f32, height: i32) -> u32 {
    let fits = |s: u32| s <= 100 || ROWS * scale * s as f32 / 100.0 <= height as f32;
    SIZES.into_iter().rev().find(|s| *s <= wanted && fits(*s)).unwrap_or(100)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Close(usize),
    Card(usize),
    Note,
    Cat,
    Update,
    Nothing,
}

pub const CAT: Rect = Rect { x: WIDTH - CAT_W, y: ROWS - CAT_H, w: CAT_W, h: CAT_H };

/// The button under the cat, there only when a new version is out.
pub const BUTTON: Rect = Rect { x: WIDTH - CAT_W + 1.0, y: ROWS + 4.0, w: CAT_W - 2.0, h: BELOW - 5.0 };

/// The whole floor: the furious cat runs all over it.
pub const FLOOR: Rect = Rect { x: 0.0, y: ROWS - CAT_H, w: WIDTH, h: CAT_H };

pub struct Layout {
    pub cards: Vec<Rect>,
    pub more: Option<Rect>,
    pub note: Option<Rect>,
}

pub fn close_button(card: &Rect) -> Rect {
    Rect { x: card.x + card.w - 28.0, y: card.y + 2.0, w: 26.0, h: 26.0 }
}

pub fn layout(cards: usize, note: bool) -> Layout {
    let mut y = CAT.y;
    let mut row = |h: f32| {
        y -= h + GAP;
        Rect { x: 1.0, y: y + 1.0, w: WIDTH - 2.0, h: h - 2.0 }
    };
    let note = note.then(|| row(NOTE_H));
    let more = (cards > MAX_CARDS).then(|| row(MORE_H));
    let mut rects: Vec<Rect> = (0..cards.min(MAX_CARDS)).map(|_| row(CARD_H)).collect();
    rects.reverse();
    Layout { cards: rects, more, note }
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        for (i, c) in self.cards.iter().enumerate() {
            if close_button(c).has(x, y) {
                return Hit::Close(i);
            }
            if c.has(x, y) {
                return Hit::Card(i);
            }
        }
        if self.note.is_some_and(|n| n.has(x, y)) {
            return Hit::Note;
        }
        if BUTTON.has(x, y) {
            return Hit::Update;
        }
        // Clicks reach the window only where something is drawn, and on the floor that is the cat.
        if FLOOR.has(x, y) {
            Hit::Cat
        } else {
            Hit::Nothing
        }
    }
}

/// Where the corner of the window goes when he is dragged: from wherever he was grabbed, the mouse
/// slides to his scruff. `far` is the longest way it has been from there, all in pixels.
pub fn carried(corner: (i32, i32), grabbed: (i32, i32), cursor: (i32, i32), far: i32, scale: f32) -> (i32, i32) {
    let scruff = (corner.0 as f32 - (CAT_W - SCRUFF.0) * scale, corner.1 as f32 - (CAT_H - SCRUFF.1) * scale);
    let part = (far as f32 / (PULL * scale)).min(1.0);
    let go = |corner: i32, grabbed: i32, cursor: i32, scruff: f32| corner + cursor - grabbed + ((grabbed as f32 - scruff) * part).round() as i32;
    (go(corner.0, grabbed.0, cursor.0, scruff.0), go(corner.1, grabbed.1, cursor.1, scruff.1))
}

/// The bottom of the cat when there is a button below him: he moves up to make room for it above the
/// taskbar, but not so far that the upper cards would leave the screen. `work` is its top and bottom.
pub fn lifted(bottom: i32, work: (i32, i32), scale: f32) -> i32 {
    let pixels = |v: f32| (v * scale).ceil() as i32;
    bottom.min((work.1 - pixels(BELOW)).max(work.0 + pixels(ROWS)))
}

/// Keeps the window's bottom right corner on the visible desktop.
pub fn clamp_corner((right, bottom): (i32, i32), (l, t, r, b): (i32, i32, i32, i32), cat: (i32, i32)) -> (i32, i32) {
    (right.min(r).max(l + cat.0), bottom.min(b).max(t + cat.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fit_the_window_and_do_not_overlap() {
        for n in 0..20 {
            for note in [false, true] {
                let l = layout(n, note);
                let mut rows: Vec<Rect> = l.cards.iter().copied().chain(l.more).chain(l.note).collect();
                rows.push(CAT);
                assert!(rows[0].y >= 0.0);
                assert!(rows.windows(2).all(|w| w[0].y + w[0].h < w[1].y));
            }
        }
    }

    #[test]
    fn clicks_land_where_drawn() {
        let l = layout(6, true);
        assert_eq!(l.cards.len(), MAX_CARDS);
        assert!(l.more.is_some());
        let c = l.cards[1];
        assert_eq!(l.hit(c.x + 20.0, c.y + 30.0), Hit::Card(1));
        assert_eq!(l.hit(c.x + c.w - 10.0, c.y + 10.0), Hit::Close(1));
        assert_eq!(l.hit(WIDTH - 60.0, ROWS - 40.0), Hit::Cat);
        assert_eq!(l.hit(WIDTH - 60.0, ROWS + 15.0), Hit::Update);
        assert_eq!(l.hit(10.0, ROWS + 15.0), Hit::Nothing);
        assert_eq!(l.hit(10.0, ROWS - 40.0), Hit::Cat, "he may be running there");
        assert_eq!(l.hit(10.0, c.y - 3.0), Hit::Nothing);
        assert_eq!(l.hit(100.0, ROWS - CAT_H - 20.0), Hit::Note);
        assert_eq!(layout(0, false).hit(100.0, ROWS - CAT_H - 20.0), Hit::Nothing);
    }

    #[test]
    fn makes_room_for_the_button() {
        assert_eq!(lifted(1036, (0, 1040), 1.0), 1008, "the button ends at the taskbar");
        assert_eq!(lifted(700, (0, 1040), 1.0), 700, "there is room already");
        assert_eq!(lifted(1036, (0, 1040), 2.0), 1008, "all cards stay on the screen, the button covers the taskbar");
        assert_eq!(lifted(-100, (-1080, -40), 1.0), -100, "a screen above the main one");
    }

    #[test]
    fn sizes_fit_the_screen() {
        assert_eq!(fitting(200, 1.0, 1040), 200);
        assert_eq!(fitting(200, 1.0, 728), 125, "a low screen of an old PC");
        assert_eq!(fitting(200, 1.5, 700), 100, "never smaller than it was before sizes came");
        assert_eq!((fitting(75, 1.0, 728), fitting(130, 1.0, 1040), fitting(3, 1.0, 1040)), (75, 125, 100));
    }

    #[test]
    fn hangs_by_the_scruff() {
        for scale in [0.75, 1.0, 2.0] {
            let scruff = |corner: (i32, i32)| (corner.0 as f32 - 66.0 * scale, corner.1 as f32 - 114.0 * scale);
            let (corner, grabbed) = ((1900, 1000), (1880, 990));
            assert_eq!(carried(corner, grabbed, grabbed, 0, scale), corner, "nothing jumps at first");
            let there = (grabbed.0 - 300, grabbed.1 - 200);
            let (x, y) = scruff(carried(corner, grabbed, there, 300, scale));
            assert!((x - there.0 as f32).abs() <= 1.0 && (y - there.1 as f32).abs() <= 1.0, "{x} {y}");
        }
    }

    #[test]
    fn cat_returns_from_a_disconnected_monitor() {
        let desk = (0, 0, 1920, 1080);
        assert_eq!(clamp_corner((3000, 500), desk, (132, 120)), (1920, 500));
        assert_eq!(clamp_corner((-500, -500), desk, (132, 120)), (132, 120));
        assert_eq!(clamp_corner((900, 700), desk, (132, 120)), (900, 700));
    }
}
