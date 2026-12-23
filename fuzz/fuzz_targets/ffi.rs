#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../ffi_exercise.rs"]
mod ffi_exercise;

fuzz_target!(|bytes: &[u8]| ffi_exercise::exercise_ffi(bytes));
