//! Merged cells and speaker notes in files that PowerPoint saved. Where the files come from is in
//! `tests/fixtures/SOURCES.md`.

// clippy only exempts functions marked #[test], not the helpers they share.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use pawffice_core::{Graph, Page};
use pawffice_pptx::{Options, read_path};

/// Fails on any warning, because these files are not damaged.
fn read(name: &str) -> Graph {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    let graph = read_path(path, &Options::default()).unwrap();
    assert_eq!(graph.warnings, []);
    for page in &graph.pages {
        assert_eq!(page.warnings, [], "slide {}", page.index);
    }
    graph
}

/// One line for each row of each table. Merged cells end with their height and width.
fn tables(page: &Page) -> Vec<Vec<String>> {
    page.nodes
        .iter()
        .filter_map(|node| node.rows.as_ref())
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    let cells: Vec<_> = row
                        .iter()
                        .map(|cell| match (cell.row_span, cell.col_span) {
                            (1, 1) => cell.text.clone(),
                            (height, width) => format!("{} {height}x{width}", cell.text),
                        })
                        .collect();
                    cells.join("|")
                })
                .collect()
        })
        .collect()
}

/// The cells under a merge have a merge size of their own in this file.
#[test]
fn cells_merged_in_both_directions() {
    let graph = read("tbl-cell.pptx");
    let [_, page, _] = &*graph.pages else {
        panic!("the deck has three slides");
    };
    assert_eq!(
        tables(page),
        [
            vec!["merged cell 2x2|", "", "||"],
            vec!["merged cell 2x3||", "|", "||||", "||||"],
        ]
    );
}

#[test]
fn cells_merged_in_one_direction() {
    let graph = read("powerpoint_sample.pptx");
    assert_eq!(
        tables(graph.pages.first().unwrap()),
        [[
            "|Class1 1x3|Class2 1x3",
            "|A merged with B 1x2|C|A|B|C",
            "R1|True|False||False|True|True",
            "R2|||True|False||",
            "R3 2x1|False||||False|",
            "|True||True||",
            "R4 3x1|||False||False|",
            "|True||True|False|False",
            "True|False|True|False|True|False",
        ]]
    );
}

#[test]
fn speaker_notes() {
    let notes = |name| -> Vec<Option<String>> {
        let pages = read(name).pages;
        pages.into_iter().map(|page| page.notes).collect()
    };
    assert_eq!(
        notes("powerpoint_sample.pptx"),
        [
            None,
            Some("Some notes on the second slide.".into()),
            Some("Final notes on the third slide.\nSecond line of notes.".into()),
        ]
    );
    assert_eq!(
        notes("SampleShow.pptx"),
        [
            Some("I am the notes of the first slide".into()),
            Some("These are the notes of the 2nd slide\nTHIS LINE IS BOLD".to_owned()),
        ]
    );
}
