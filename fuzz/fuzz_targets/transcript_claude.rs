//! The claude transcript parser must never panic, consume past what it was given or write a
//! multi-line summary, however the file's bytes arrive.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tako_adapters::transcript::{Parser, SUMMARY_CHARS};
use tako_core::status::TranscriptFormat;

fuzz_target!(|data: &[u8]| {
    // The first byte picks how the rest is split into reads.
    let Some((&step, rest)) = data.split_first() else { return };
    let step = usize::from(step).max(1);
    let mut parser = Parser::new(TranscriptFormat::ClaudeJsonl);
    let mut pending: Vec<u8> = Vec::new();
    for chunk in rest.chunks(step) {
        pending.extend_from_slice(chunk);
        let fed = parser.feed(&pending);
        assert!(fed.consumed <= pending.len());
        for entry in &fed.entries {
            assert!(!entry.summary.contains('\n'));
            assert!(entry.summary.chars().count() <= SUMMARY_CHARS + 1);
        }
        pending.drain(..fed.consumed);
    }
});
