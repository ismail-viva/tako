//! The gemini document reader must never panic or write a multi-line summary.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tako_adapters::transcript::gemini;

fuzz_target!(|data: &[u8]| {
    for message in gemini(data).unwrap_or_default() {
        assert!(message.iter().all(|e| !e.summary.contains('\n')));
    }
});
