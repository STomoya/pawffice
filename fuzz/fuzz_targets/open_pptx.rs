#![no_main]

use libfuzzer_sys::fuzz_target;
use pawffice_core::{Graph, Limits};
use pawffice_pptx::{Options, read_bytes};

fuzz_target!(|data: &[u8]| {
    let options = Options {
        limits: Limits {
            input_bytes: 1 << 20,
            zip_entries: 50,
            total_unzipped_bytes: 1 << 20,
            xml_part_bytes: 1 << 18,
            xml_depth: 32,
            group_depth: 4,
            shapes: 50,
        },
        ..Options::default()
    };
    let Ok(graph) = read_bytes(data, &options) else {
        return;
    };

    assert!(graph.pages.is_sorted_by(|a, b| a.index < b.index));
    let json = graph.to_json().unwrap();
    assert_eq!(serde_json::from_str::<Graph>(&json).unwrap(), graph);
});
