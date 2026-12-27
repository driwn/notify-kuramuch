//! Test helper: repeats an action and reports how much private memory it leaves behind.
use crate::report::private_bytes;

const ROUNDS: usize = 30;

/// Direct2D keeps up to about 4 MB for itself. It takes them in steps at random moments and then
/// stays under that ceiling: measured on 150 thousand frames.
pub const DRAWING_CACHE: i64 = 4500;
/// Opening windows again and again moves the memory between two flat levels, about 10 and 19 MB. In
/// 600 openings it never passed 21 MB (2026-12-27, the same in 1.1.0). With 150 openings this limit
/// notices 100 KB lost per opening.
pub const WINDOW_CACHE: i64 = 14500;
/// A new size is a new drawing surface. The memory climbs from 9 to 12-17 MB and stays there: the same
/// after 600 and after 3000 changes (2026-12-27). With 3000 changes this limit notices 4 KB per change.
pub const SIZE_CACHE: i64 = 10000;
pub const NO_CACHE: i64 = 200;

/// Fails when memory grows by more KB than the cache may take. One forgotten object per call is much
/// more than that. LEAK_LONGER=5 makes the check five times longer and as much sharper.
pub fn check(name: &str, times: u32, cache: i64, mut action: impl FnMut()) {
    let times = times * std::env::var("LEAK_LONGER").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let used: Vec<i64> = (0..ROUNDS)
        .map(|_| {
            (0..times).for_each(|_| action());
            private_bytes() / 1024
        })
        .collect();
    println!("{name}: {times} times per round, private KB {used:?}");
    let grown = used[ROUNDS * 2 / 3..].iter().copied().max().unwrap_or(0) - used[0];
    assert!(grown < cache, "{name} leaks {grown} KB in {} calls", times * ROUNDS as u32);
}

#[cfg(test)]
mod tests {
    #[test]
    #[should_panic(expected = "leaks")]
    fn a_real_leak_is_noticed() {
        super::check("32 bytes per call", 1000, super::NO_CACHE, || {
            std::hint::black_box(Box::leak(Box::new([1u8; 32])));
        });
    }
}
