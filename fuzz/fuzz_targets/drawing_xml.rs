#![no_main]

#[path = "../../tests/fuzz_checks/drawing_xml.rs"]
mod drawing_xml;

libfuzzer_sys::fuzz_target!(|data: &[u8]| drawing_xml::check(data));
