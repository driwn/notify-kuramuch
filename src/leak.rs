//! Test helper: repeats an action and reports how much private memory it leaves behind.
use std::mem::size_of;
use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};

fn private_bytes() -> i64 {
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, size) }.unwrap();
    c.PrivateUsage as i64
}

const ROUNDS: usize = 30;

/// Direct2D keeps up to about 4 MB for itself. It takes them in steps at random moments and then
/// stays under that ceiling: measured on 150 thousand frames.
pub const DRAWING_CACHE: i64 = 4500;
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
