//! Merged cells, speaker notes and charts in files that PowerPoint saved. Where the files come from is in
//! `tests/fixtures/SOURCES.md`.

// clippy only exempts functions marked #[test], not the helpers they share.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use pawffice_core::{Category, Chart, Graph, Page, SeriesKind};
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

/// The chart of each slide. All slides here have one.
fn charts(name: &str) -> Vec<Chart> {
    let nodes = read(name).pages.into_iter().map(|page| page.nodes);
    nodes
        .map(|nodes| nodes.into_iter().find_map(|node| node.chart).unwrap())
        .collect()
}

fn texts<const N: usize>(texts: [&str; N]) -> [Option<Category>; N] {
    texts.map(|text| Some(Category::Text(text.into())))
}

fn some<const N: usize>(values: [f64; N]) -> [Option<f64>; N] {
    values.map(Some)
}

#[test]
fn charts_with_and_without_a_title() {
    let [ducks, quarters] = &*charts("pptx_chart.pptx") else {
        panic!("the deck has two slides");
    };
    assert_eq!(
        ducks.title.as_deref(),
        Some("Wild Duck Observations by Year")
    );
    assert_eq!(ducks.categories, texts(["2019", "2020", "2021", "2022"]));
    let [first, second] = &*ducks.series else {
        panic!("{ducks:?}");
    };
    assert_eq!(first.kind, SeriesKind::Column);
    assert_eq!(first.name.as_deref(), Some("Freshwater Ducks"));
    assert_eq!(first.values, some([120.0, 130.0, 150.0, 175.0]));
    assert!(second.categories.is_empty());
    assert_eq!(
        (quarters.title.as_deref(), quarters.series.len()),
        (None, 1)
    );
}

#[test]
fn charts_with_gaps_and_nested_categories() {
    let charts = charts("cht-category-access.pptx");
    let [gap, three_levels, none, two_levels] = &*charts else {
        panic!("the deck has four slides");
    };
    let [foo, baz] = texts(["Foo", "Baz"]);
    assert_eq!(gap.categories, [foo, None, baz]);
    let paths = |chart: &Chart| -> Vec<String> {
        let levels = chart.categories.iter().map(|category| match category {
            Some(Category::Levels(levels)) => levels.iter().flatten().cloned().collect::<Vec<_>>(),
            _ => panic!("{category:?}"),
        });
        levels.map(|levels| levels.join("/")).collect()
    };
    assert_eq!(
        paths(three_levels),
        [
            "US/CA/SF",
            "US/CA/LA",
            "US/NY/NY",
            "US/NY/Albany",
            "UK/GB/London",
            "UK/GB/Surrey",
            "UK/Scotland/Glasgow",
            "UK/Scotland/Edinburgh",
        ]
    );
    assert!(none.categories.is_empty());
    assert_eq!(paths(two_levels), ["CA/SF", "CA/LA", "NY/NY", "NY/Albany"]);
}

#[test]
fn charts_of_each_kind() {
    let charts = charts("cht-series.pptx");
    let kinds: Vec<Vec<SeriesKind>> = charts
        .iter()
        .map(|chart| chart.series.iter().map(|series| series.kind).collect())
        .collect();
    use SeriesKind::*;
    assert_eq!(
        kinds,
        [
            vec![Column; 3],
            vec![Column, Column, Column, Line, Line],
            vec![Column; 4],
            vec![Bar; 3],
            vec![Scatter],
            vec![Bubble],
            vec![Line; 3],
            vec![Radar; 2],
            vec![Area; 2],
            vec![Doughnut],
            vec![Pie],
        ]
    );
    let [_, _, _, gap, _, bubble, _, radar, ..] = &*charts else {
        panic!("the deck has eleven slides");
    };
    let mut values = gap.series.iter().map(|series| &*series.values);
    assert!(values.any(|values| values == [Some(4.5), None, Some(6.7)]));
    let [bubble] = &*bubble.series else {
        panic!("{bubble:?}");
    };
    assert_eq!(bubble.x, [0.7, 1.8, 2.6].map(|x| Some(Category::Number(x))));
    assert_eq!(bubble.values, some([2.7, 3.2, 0.8]));
    assert_eq!(bubble.sizes, some([10.0, 4.0, 8.0]));
    assert_eq!(radar.category_format.as_deref(), Some("m/d/yy"));
    let days = [37261.0, 37262.0, 37263.0, 37264.0, 37265.0];
    assert_eq!(
        radar.categories,
        days.map(|day| Some(Category::Number(day)))
    );
}
