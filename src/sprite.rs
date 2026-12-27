//! Frames of Mister Kuramych, baked by `tools/sprites.js` from the pictures of the owner.
use crate::{inbox::Pose, layout::*};
use std::cell::RefCell;

static FILE: &[u8] = include_bytes!("../assets/cat.bin");
/// Frames are twice as large as his place on the screen.
pub const W: usize = CAT_W as usize * 2;
pub const H: usize = CAT_H as usize * 2;
/// In the order of the file.
const POSES: [Pose; 8] = [Pose::Sleep, Pose::Awake, Pose::Nervous, Pose::Angry, Pose::Fury, Pose::Blind, Pose::Happy, Pose::Held];

/// All frames of one pose. Only the current pose is kept unpacked, that is half a megabyte to 1.3 MB.
struct Reel {
    pose: Pose,
    colors: &'static [u8],
    frames: Vec<u8>,
}

thread_local! {
    static REEL: RefCell<Option<Reel>> = const { RefCell::new(None) };
}

fn unpack(mut b: &[u8], size: usize) -> Vec<u8> {
    fn number(b: &mut &[u8]) -> usize {
        let mut n = 0;
        while let Some((v, rest)) = b.split_first() {
            *b = rest;
            n += *v as usize;
            if *v < 255 {
                break;
            }
        }
        n
    }
    let mut out = Vec::with_capacity(size);
    while !b.is_empty() {
        let plain = number(&mut b);
        out.extend(&b[..plain]);
        b = &b[plain..];
        let copy = number(&mut b);
        let from = out.len() - (b[0] as usize | (b[1] as usize) << 8);
        b = &b[2..];
        // The copy may run into bytes it has just written, then it goes in pieces.
        let mut left = copy;
        while left > 0 {
            let piece = left.min(out.len() - from);
            out.extend_from_within(from..from + piece);
            left -= piece;
        }
    }
    out
}

fn load(pose: Pose) -> Reel {
    let mut b = FILE;
    let mut place = POSES.iter().position(|p| *p == pose).unwrap_or(0);
    loop {
        let (count, colors) = (b[0] as usize, b[1] as usize * 3);
        let packed = u32::from_le_bytes([b[2], b[3], b[4], b[5]]) as usize;
        let body = &b[6..];
        if place == 0 {
            return Reel { pose, colors: &body[..colors], frames: unpack(&body[colors..colors + packed], count * W * H) };
        }
        place -= 1;
        b = &body[colors + packed..];
    }
}

/// A part of a frame in another size: premultiplied BGRA, every pixel is the average of what it covers.
/// `part` is x, y, width and height in pixels of the frame, it may stick out.
pub fn picture(pose: Pose, frame: usize, part: [f32; 4], (w, h): (usize, usize)) -> Vec<u8> {
    REEL.with(|r| {
        let mut r = r.borrow_mut();
        if r.as_ref().is_none_or(|r| r.pose != pose) {
            *r = None; // the old one goes before the new one comes
        }
        let reel = r.get_or_insert_with(|| load(pose));
        let start = frame % (reel.frames.len() / (W * H)) * W * H;
        let pixels = &reel.frames[start..start + W * H];
        // For every pixel of the result: what it covers and how much of each.
        let spans = |from: f32, size: f32, n: usize, limit: usize| -> Vec<Vec<(usize, u32)>> {
            let step = size / n as f32;
            let one = |i: usize| {
                let (a, b) = (from + i as f32 * step, from + (i + 1) as f32 * step);
                let cells = a.floor() as i32..b.ceil() as i32;
                let share = |c: i32| ((b.min(c as f32 + 1.0) - a.max(c as f32)) / step * 256.0).round() as u32;
                cells.filter(|c| *c >= 0 && *c < limit as i32).map(|c| (c as usize, share(c))).collect()
            };
            (0..n).map(one).collect()
        };
        let (columns, rows) = (spans(part[0], part[2], w, W), spans(part[1], part[3], h, H));
        let mut out = Vec::with_capacity(w * h * 4);
        for row in &rows {
            for column in &columns {
                let mut sum = [0u32; 4];
                for (y, ky) in row {
                    for (x, kx) in column {
                        let c = pixels[y * W + x] as usize;
                        if c > 0 {
                            let (k, rgb) = (kx * ky, &reel.colors[c * 3 - 3..c * 3]);
                            for (s, v) in sum.iter_mut().zip([rgb[2], rgb[1], rgb[0], 255]) {
                                *s += v as u32 * k;
                            }
                        }
                    }
                }
                out.extend(sum.map(|s| (s >> 16).min(255) as u8));
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pose_unpacks_and_moves() {
        for pose in POSES {
            let r = load(pose);
            let count = r.frames.len() / (W * H);
            assert!(r.frames.len().is_multiple_of(W * H) && count >= 8, "{pose:?}");
            assert!(r.frames.iter().all(|c| *c as usize <= r.colors.len() / 3), "{pose:?}");
            let frames: Vec<&[u8]> = r.frames.chunks(W * H).collect();
            let still = frames.windows(2).filter(|f| f[0] == f[1]).count();
            assert!(still * 4 <= count, "{pose:?} stands still in {still} of {count}");
        }
    }

    #[test]
    fn every_lean_has_its_frames() {
        use crate::stage::{LEANS, PAWS};
        let frames = load(Pose::Held).frames;
        assert_eq!(frames.len(), LEANS * PAWS * W * H);
        // His feet are where the frame says: from the left to the right.
        let feet = |lean: usize| {
            let rows = &frames[lean * PAWS * W * H..][W * H * 3 / 4..W * H];
            let filled: Vec<usize> = rows.iter().enumerate().filter(|(_, c)| **c > 0).map(|(i, _)| i % W).collect();
            filled.iter().sum::<usize>() / filled.len()
        };
        assert!((1..LEANS).all(|l| feet(l) > feet(l - 1)));
    }

    #[test]
    fn a_smaller_picture_is_as_solid_as_the_frame() {
        let share = |p: &[u8]| p.chunks(4).map(|p| p[3] as f32 / 255.0).sum::<f32>() / (p.len() / 4) as f32;
        let whole = [0.0, 0.0, W as f32, H as f32];
        let full = share(&picture(Pose::Awake, 0, whole, (W, H)));
        for k in [0.62, 1.0, 1.25, 1.5] {
            let size = ((CAT_W * k) as usize, (CAT_H * k) as usize);
            let small = picture(Pose::Awake, 0, whole, size);
            assert!((share(&small) - full).abs() < 0.01 && small.chunks(4).all(|p| p[..3].iter().all(|c| *c <= p[3])));
        }
    }
}
