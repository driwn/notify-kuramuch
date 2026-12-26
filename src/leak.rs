//! Test helper: repeats an action and reports how much private memory it leaves behind.
use std::mem::size_of;
use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};

fn private_bytes() -> i64 {
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, size) }.unwrap();
    c.PrivateUsage as i64
}

/// Windows caches grow and shrink in a saw-tooth, so the lowest points of two halves are compared.
pub fn check(name: &str, times: u32, mut action: impl FnMut()) {
    let mut round = || {
        (0..times).for_each(|_| action());
        private_bytes() / 1024
    };
    round();
    let used: Vec<i64> = (0..10).map(|_| round()).collect();
    println!("{name}: {times} times per round, private KB {used:?}");
    let low = |half: &[i64]| half.iter().copied().min().unwrap_or(0);
    let grown = low(&used[5..]) - low(&used[..5]);
    assert!(grown < 200, "{name} leaks {grown} KB in {} calls", times * 5);
}
