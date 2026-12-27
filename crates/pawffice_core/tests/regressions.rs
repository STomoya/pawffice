//! Replays every input that has crashed a fuzz target.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

#[path = "../../../tests/fuzz_checks/drawing_xml.rs"]
mod drawing_xml;

#[test]
fn drawing_xml_crashes() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/regressions/drawing_xml"
    );
    let mut count = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        drawing_xml::check(&std::fs::read(entry.unwrap().path()).unwrap());
        count += 1;
    }
    assert!(count > 0);
}
