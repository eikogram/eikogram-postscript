#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../exercise.rs"]
mod exercise;

fuzz_target!(|bytes: &[u8]| exercise::exercise(bytes, |result| {
    if let Ok(tokens) = result {
        let _ = eikogram_postscript_core::dsc::Header::from_tokens(&tokens);
    }
}));
