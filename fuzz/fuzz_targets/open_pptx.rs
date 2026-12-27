#![no_main]

#[path = "../../tests/fuzz_checks/open_pptx.rs"]
mod open_pptx;

libfuzzer_sys::fuzz_target!(|data: &[u8]| open_pptx::check(data));
