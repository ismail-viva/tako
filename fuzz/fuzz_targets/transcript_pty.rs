//! Cutting the screen for CLIs with no transcript must never panic, whatever the screen holds
//! and wherever the prompt is said to start.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tako_adapters::transcript::Cutter;

fuzz_target!(|data: &[u8]| {
    let Some((&at, rest)) = data.split_first() else { return };
    let text = String::from_utf8_lossy(rest);
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut cutter = Cutter::new();
    // Twice: the second cut runs against the first one's anchor.
    for _ in 0..2 {
        if let Some(entry) = cutter.cut(&lines, Some(usize::from(at))) {
            assert!(!entry.summary.contains('\n'));
        }
    }
});
