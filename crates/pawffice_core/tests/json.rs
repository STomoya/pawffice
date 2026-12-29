// clippy only exempts functions marked #[test], not the helpers they share.
#![allow(clippy::unwrap_used)]

use pawffice_core::{
    Arrow, EdgeKind, EdgeOrigin, EndVia, FORMAT_VERSION, Graph, LabelVia, NodeKind, SeriesKind,
    WarningCode,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The example in the graph format draft, copied without changes.
const DRAFT_EXAMPLE: &str = r#"{
  "format_version": "0.1",
  "source": { "file": "411_GIF説明資料.pptx", "unit": "emu" },
  "pages": [{
    "kind": "slide",
    "index": 11,
    "hidden": false,
    "title": "2.2 相互運用性とは",
    "nodes": [
      { "id": "s11/58", "kind": "shape", "geometry": "can",
        "text": "参照可能な定義に紐づけられたデータ", "parent": null,
        "bbox": [7707520, 4050778, 1077447, 666268] },
      { "id": "s11/7", "kind": "shape", "geometry": "ellipse",
        "text": "", "parent": null,
        "bbox": [8940800, 4211320, 1397000, 365760],
        "label": { "text": "プラットフォーム", "node": "s11/14", "via": "overlap" } },
      { "id": "s11/14", "kind": "shape", "geometry": "flowChartProcess",
        "text": "プラットフォーム", "parent": null,
        "bbox": [9037486, 4141206, 1281875, 479764] },
      { "id": "s11/145", "kind": "shape", "geometry": "rect",
        "text": "参照", "parent": null,
        "bbox": [8741739, 4034629, 437890, 261818] }
    ],
    "edges": [
      { "id": "s11/93", "kind": "connects", "origin": "connector",
        "arrow": "both",
        "label": { "text": "参照", "node": "s11/145", "via": "nearby" },
        "from": { "node": "s11/58", "via": "attached", "point": [8784967, 4383912] },
        "to":   { "node": "s11/7", "via": "snapped", "point": [9561268, 4392783],
                  "candidates": ["s11/7"] } }
    ],
    "warnings": []
  }],
  "warnings": []
}"#;

fn value(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

#[test]
fn the_draft_example_round_trips() {
    let graph: Graph = serde_json::from_str(DRAFT_EXAMPLE).unwrap();
    let written = graph.to_json().unwrap();
    assert_eq!(value(&written), value(DRAFT_EXAMPLE));
    assert_eq!(serde_json::from_str::<Graph>(&written).unwrap(), graph);
    assert_eq!(graph.format_version, FORMAT_VERSION);
}

/// Compares bytes, so that a different field order or spacing fails on every platform.
#[test]
fn the_json_text_never_changes() {
    let graph: Graph = serde_json::from_str(DRAFT_EXAMPLE).unwrap();
    let expected = include_str!("draft_example.json").trim_end_matches('\n');
    assert_eq!(graph.to_json().unwrap(), expected);
}

#[test]
fn fields_that_are_only_written_when_needed() {
    let json = json!({
        "format_version": "0.1",
        "source": { "file": null, "unit": "emu" },
        "pages": [{
            "kind": "slide", "index": 1, "hidden": true, "title": null, "notes": "メモ",
            "nodes": [
                { "id": "s1/2", "kind": "table", "geometry": null, "text": "", "parent": "s1/9",
                  "bbox": [0, -5, 10, 20],
                  "rows": [
                      [{ "text": "分類", "row_span": 2 }, { "text": "費用", "col_span": 2 }],
                      [{ "text": "初期" }, { "text": "月額", "struck": [[0, 2]] }]
                  ] },
                { "id": "s1/3", "kind": "shape", "geometry": "rect", "parent": null,
                  "text": "旧システム\n新システム", "struck": [[0, 5]],
                  "bbox": [0, 0, 1, 1], "rotation": 22.5 },
                { "id": "s1/4", "kind": "picture", "geometry": "rect", "text": "", "parent": null,
                  "bbox": [0, 0, 1, 1], "image_hash": "e3b0c442" },
                { "id": "s1/6", "kind": "chart", "geometry": null, "text": "", "parent": null,
                  "bbox": [0, 0, 1, 1],
                  "chart": {
                      "title": "売上と前年比",
                      "categories": [37261, "5月", null, ["2025年", null]], "category_format": "m/d/yy",
                      "series": [
                          { "type": "column", "name": "売上", "values": [1200, null, -0.1, 1e300],
                            "format": "#,##0" },
                          { "type": "bubble", "categories": ["a"], "category_format": "0", "x": [0.5, "b"],
                            "x_format": "0.0", "values": [], "sizes": [3, null] }
                      ] } },
                { "id": "s1/7", "kind": "chart", "geometry": null, "text": "", "parent": null,
                  "bbox": [0, 0, 1, 1], "chart": { "series": [] } }
            ],
            "edges": [
                { "id": "s1/5", "kind": "connects", "origin": "connector", "arrow": "none",
                  "label": { "text": "承認", "node": "s1/3", "via": "overlap" },
                  "from": { "node": null, "via": "unresolved", "point": [1, 2] },
                  "to": { "node": "s1/3", "via": "snapped", "point": [3, 4],
                          "candidates": ["s1/3", "s1/4"] } }
            ],
            "warnings": [
                { "code": "xml_unknown_entity", "message": "m", "part": "ppt/slides/slide1.xml" }
            ]
        }],
        "warnings": [{ "code": "part_missing", "message": "m", "part": null }]
    });
    let graph: Graph = serde_json::from_value(json.clone()).unwrap();
    let text = graph.to_json().unwrap();
    assert_eq!(value(&text), json);
    assert!(text.contains(r#""values":[1200,null,-0.1,"#));
}

fn assert_names<T: Serialize + DeserializeOwned>(names: &[&str]) {
    for name in names {
        let parsed: T = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), json!(name));
    }
}

#[test]
fn names_of_all_values() {
    assert_names::<NodeKind>(&[
        "shape", "picture", "table", "chart", "smartart", "group", "divider",
    ]);
    assert_names::<EdgeKind>(&["connects", "points_at"]);
    assert_names::<EdgeOrigin>(&[
        "connector",
        "line_shape",
        "block_arrow",
        "callout",
        "smartart",
    ]);
    assert_names::<Arrow>(&["none", "forward", "backward", "both"]);
    assert_names::<EndVia>(&["attached", "snapped", "unresolved"]);
    assert_names::<SeriesKind>(&[
        "column", "bar", "line", "area", "pie", "doughnut", "scatter", "bubble", "radar", "stock",
        "surface",
    ]);
    assert_names::<LabelVia>(&["overlap", "nearby", "own"]);
    assert_names::<WarningCode>(&[
        "part_missing",
        "part_unreadable",
        "part_too_large",
        "total_size_exceeded",
        "xml_malformed",
        "xml_has_dtd",
        "xml_too_deep",
        "xml_unknown_entity",
        "group_too_deep",
        "too_many_shapes",
        "position_missing",
        "connector_target_missing",
        "too_many_comparisons",
        "smartart_shapes_missing",
    ]);
    assert_eq!(WarningCode::PartMissing.to_string(), "part_missing");
}
