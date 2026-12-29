//! Packs the input into a valid ZIP. Random changes to a real file rarely get past its checksums.

#![no_main]

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[path = "../../tests/fuzz_checks/open_pptx.rs"]
mod open_pptx;

const MAIN: &str = r#"<Relationships><Relationship Id="r1" Type="/officeDocument" Target="ppt/p.xml"/></Relationships>"#;

/// The input holds these parts in this order, with a form feed between them, which XML never has.
const NAMES: [&str; 11] = [
    "ppt/p.xml",
    "ppt/_rels/p.xml.rels",
    "ppt/s.xml",
    "ppt/_rels/s.xml.rels",
    "ppt/l.xml",
    "ppt/_rels/l.xml.rels",
    "ppt/m.xml",
    "ppt/n.xml",
    "ppt/c.xml",
    "ppt/d.xml",
    "ppt/g.xml",
];

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let parts = NAMES.into_iter().zip(data.split(|&byte| byte == b'\x0c'));
    for (name, content) in std::iter::once(("_rels/.rels", MAIN.as_bytes())).chain(parts) {
        writer.start_file(name, options).unwrap();
        writer.write_all(content).unwrap();
    }
    open_pptx::check(writer.finish().unwrap().get_ref());
});
