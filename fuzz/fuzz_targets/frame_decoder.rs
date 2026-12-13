//! The frame decoder must never panic or buffer past its limit, however bytes arrive.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tako_proto::frame::{Decoder, HEADER, MAX_FRAME};

fuzz_target!(|data: &[u8]| {
    // The first byte picks how the rest is split into reads.
    let Some((&step, rest)) = data.split_first() else { return };
    let step = usize::from(step).max(1);
    let mut decoder = Decoder::new();
    for chunk in rest.chunks(step) {
        decoder.push(chunk);
        loop {
            match decoder.next_frame() {
                Ok(Some(frame)) => assert!(!frame.is_empty() && frame.len() <= MAX_FRAME),
                Ok(None) => break,
                Err(_) => return,
            }
        }
        assert!(decoder.pending() <= MAX_FRAME + HEADER);
    }
});
