//! Compares the output for the sample deck with what a person read from its slides.

// clippy only exempts functions marked #[test], not the helpers they share.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use pawffice_core::{Arrow, Edge, EdgeOrigin, End, EndVia, Graph, NodeKind};
use pawffice_pptx::{Options, read_path};

/// Checked by a person against the slides, so never change it to match the output.
const ANSWER_KEY: [(usize, &[&str]); 3] = [
    (
        8,
        &[
            "46: 35 attached -> 36 attached",
            "47: 35 attached -> 49 attached",
            "48: 35 attached -> 50 attached",
            "53: 36 attached -> 38 attached",
            "54: 49 attached -> 40 attached",
            "55: 50 attached -> 41 attached",
            "42: 38 attached <-> 40 attached",
            "45: 40 attached -> 41 attached",
        ],
    ),
    (
        11,
        &[
            "19: 11 snapped <-> 12 snapped",
            "22: 11 snapped <-> 16 snapped",
            "25: 12 snapped <-> 17 snapped",
            "28: 16 snapped <-> 17 snapped",
            "32: unresolved <-> unresolved",
            "36: unresolved <-> 16 snapped",
            "75: 72 attached <-> 71 attached",
            "81: 68 attached <-> 72 attached",
            "85: 69 attached <-> 72 attached",
            "89: 72 attached <-> 70 attached",
            "18: 15 snapped -> 72 snapped",
            "133: 131 snapped -> 59 snapped",
            "135: 131 snapped -> 58 attached",
            "93: 58 attached <-> 7 snapped",
            "100: 7 snapped <-> 57 attached",
            "111: 59 attached <-> 7 snapped",
            "129: 7 snapped <-> 13 attached",
            "10: 9 snapped -> 7 snapped",
        ],
    ),
    (
        45,
        &[
            "18: 2 snapped -> 6 snapped",
            "21: 6 snapped -> 4 snapped",
            "35: 39 snapped -> 23 snapped",
            "72: 41 snapped -> 44 snapped",
        ],
    ),
];

/// Lines without arrowheads in the drawing of a map on slide 45. They are not edges.
const ROADS: [&str; 14] = [
    "46", "48", "49", "50", "51", "52", "53", "54", "56", "57", "58", "59", "60", "61",
];

fn sample(pages: &[usize]) -> Graph {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/411_GIF説明資料.pptx");
    let options = Options {
        pages: Some(pages.to_vec()),
        ..Options::default()
    };
    read_path(path, &options).unwrap()
}

fn shape_id(id: &str) -> &str {
    id.split_once('/').unwrap().1
}

/// The edge as a line of the answer key, read from either end.
fn lines(edge: &Edge) -> [String; 2] {
    let end = |end: &End| {
        let via = match end.via {
            EndVia::Attached => "attached",
            EndVia::Snapped => "snapped",
            EndVia::Unresolved => return "unresolved".to_owned(),
        };
        format!("{} {via}", shape_id(end.node.as_ref().unwrap()))
    };
    let (there, back) = match edge.arrow {
        Arrow::Forward => ("->", "<-"),
        Arrow::Backward => ("<-", "->"),
        Arrow::Both => ("<->", "<->"),
        Arrow::None => ("--", "--"),
    };
    let (id, from, to) = (shape_id(&edge.id), end(&edge.from), end(&edge.to));
    [
        format!("{id}: {from} {there} {to}"),
        format!("{id}: {to} {back} {from}"),
    ]
}

#[test]
fn edges_match_the_answer_key() {
    for (page, key) in ANSWER_KEY {
        let edges: Vec<_> = sample(&[page]).pages.remove(0).edges;
        // The key only has arrows drawn on the slide itself.
        let is_drawn = |edge: &&Edge| edge.origin != EdgeOrigin::SmartArt;
        let found: Vec<_> = edges.iter().filter(is_drawn).map(lines).collect();
        let missing: Vec<_> = key
            .iter()
            .filter(|line| !found.iter().flatten().any(|found| found == *line))
            .collect();
        assert!(
            missing.is_empty(),
            "slide {page}: {missing:#?} not in {found:#?}"
        );
        assert_eq!(found.len(), key.len(), "slide {page}: {found:#?}");
    }
}

#[test]
fn roads_of_a_map_are_dividers() {
    let nodes = sample(&[45]).pages.remove(0).nodes;
    let dividers: Vec<_> = nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Divider)
        .map(|node| shape_id(&node.id))
        .collect();
    assert_eq!(dividers, ROADS);
}

/// Each label was checked in a sketch of its slide.
#[test]
fn labels_of_arrows() {
    let labels: Vec<_> = sample(&[8, 11, 19, 33, 45])
        .pages
        .into_iter()
        .flat_map(|page| page.edges)
        .filter_map(|edge| Some((edge.id, edge.label?.text)))
        .collect();
    let labels: Vec<_> = labels.iter().map(|(id, text)| (&**id, &**text)).collect();
    assert_eq!(
        labels,
        [
            ("s8/46", "部分利用\n拡張"),
            ("s11/93", "参照"),
            ("s19/21", "1    N"),
            ("s19/28", "N    N"),
            ("s33/18", "必要なものを選択し\nさらに追加"),
            ("s45/18", "住所文字列"),
            ("s45/21", "突合"),
        ]
    );
}

/// Each edge was checked in a sketch of its slide.
#[test]
fn edges_of_block_arrows_and_speech_bubbles() {
    let pages = sample(&[11, 17, 18, 20, 27, 30, 37]).pages;
    let edges = pages.iter().flat_map(|page| &page.edges);
    let is_line =
        |edge: &&Edge| matches!(edge.origin, EdgeOrigin::Connector | EdgeOrigin::LineShape);
    let found: Vec<_> = edges
        .filter(|edge| !is_line(edge))
        .map(|edge| {
            let [from, to] = [&edge.from, &edge.to].map(|end| shape_id(end.node.as_ref().unwrap()));
            format!("{}: {from} -> {to}", edge.id)
        })
        .collect();
    assert_eq!(
        found,
        [
            "s17/17: 2 -> 14",
            "s17/20: 14 -> 4",
            "s17/21: 14 -> 4",
            "s18/131: 131 -> 114",
            "s18/136: 136 -> 130",
            "s20/54: 54 -> 53",
            "s20/55: 55 -> 40",
            "s27/156: 144 -> 2",
            "s30/10: 4 -> 2",
            "s37/10: 10 -> 9",
        ]
    );
}

/// Read from the text pane of each graphic, where a text is indented below its parent.
#[test]
fn texts_of_smartart() {
    let outline = |page| {
        let nodes = sample(&[page]).pages.remove(0).nodes;
        let graphic = nodes.iter().find(|node| node.kind == NodeKind::SmartArt);
        let graphic = graphic.unwrap();
        let mut lines = vec![graphic.geometry.clone().unwrap()];
        for node in &nodes {
            let Some(parent) = &node.parent else { continue };
            if node.id.starts_with(&format!("{}/", graphic.id)) {
                let indent = if *parent == graphic.id { "" } else { "- " };
                lines.push(format!("{indent}{}", node.text.replace('\n', "/")));
            }
        }
        lines
    };
    assert_eq!(
        outline(13),
        [
            "vList2",
            "１．ひな形となる標準化されたデータの活用と普及（データモデル）",
            "- 標準化されたデータモデルの活用による設計＋均質化された高品質なデータの整備",
            "２．見つけやすくつなげやすいデータ連携の仕組み（プラットフォーム）",
            "- カタログ、コネクタ、取引市場、プラットフォーム利用",
            "３．品質が確保された、多様かつ十分な量のデータの供給（オープン化）",
            "- 品質が確保されたデータの流用性確保",
        ]
    );
    assert_eq!(
        outline(41),
        [
            "StepUpProcess",
            "見つけられること",
            "使えること",
            "自動処理できること",
            "ＡＩ等で解析ができること",
        ]
    );
}

#[test]
fn lines_of_smartart() {
    let pages = sample(&[8, 13, 14, 16, 41]).pages;
    let edges = |index: usize| {
        let edges = pages.get(index).unwrap().edges.iter();
        let smartart = edges.filter(|edge| edge.origin == EdgeOrigin::SmartArt);
        smartart
            .map(|edge| {
                assert_eq!(
                    (edge.from.via, edge.to.via),
                    (EndVia::Attached, EndVia::Attached)
                );
                assert_eq!(edge.arrow, Arrow::None);
                [&edge.from, &edge.to].map(|end| shape_id(end.node.as_ref().unwrap()).to_owned())
            })
            .collect::<Vec<_>>()
    };
    let spokes: Vec<_> = (2..=13)
        .map(|spoke| ["63/t1".to_owned(), format!("63/t{spoke}")])
        .collect();
    assert_eq!(edges(0), spokes);
    // A ring around the empty text in the middle.
    assert_eq!(
        edges(2),
        [["4/t4", "4/t2"], ["4/t3", "4/t4"], ["4/t2", "4/t3"]]
    );
    for list in [1, 3, 4] {
        assert_eq!(edges(list), [[""; 2]; 0]);
    }
}

/// Check a changed snapshot against the slide before accepting it.
#[test]
fn slides_match_their_snapshots() {
    for page in &sample(&[8, 11, 45]).pages {
        insta::assert_json_snapshot!(format!("slide_{}", page.index), page);
    }
}

/// The snapshots above are formatted for reading, so they cannot show a change in single bytes.
#[test]
fn output_is_the_same_on_every_platform() {
    let json = sample(&[8, 11, 45]).to_json().unwrap();
    insta::assert_binary_snapshot!("slides.json", json.into_bytes());
}

/// Render a changed diagram and check it against the slide before accepting it.
#[test]
fn diagrams_match_their_snapshots() {
    for diagram in sample(&[8, 11, 45]).to_mermaid() {
        insta::assert_snapshot!(format!("mermaid_{}", diagram.page), diagram.text);
    }
}

#[test]
fn diagrams_say_what_they_leave_out() {
    let left_out: Vec<_> = sample(&[8, 11, 45])
        .to_mermaid()
        .iter()
        .map(|diagram| (diagram.page, diagram.nodes_left_out, diagram.edges_left_out))
        .collect();
    assert_eq!(left_out, [(8, 19, 0), (11, 15, 2), (45, 62, 0)]);
}
