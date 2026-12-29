//! Shared by the fuzz targets that read a whole file.

use std::collections::BTreeSet;

use pawffice_core::{Chart, Graph, Limits};
use pawffice_pptx::{Options, read_bytes};

pub fn check(data: &[u8]) {
    let options = Options {
        limits: Limits {
            input_bytes: 1 << 20,
            zip_entries: 50,
            total_unzipped_bytes: 1 << 20,
            xml_part_bytes: 1 << 18,
            xml_depth: 32,
            group_depth: 4,
            shapes: 50,
            total_shapes: 80,
            comparisons: 500,
        },
        ..Options::default()
    };
    let Ok(graph) = read_bytes(data, &options) else {
        return;
    };

    assert!(graph.pages.is_sorted_by(|a, b| a.index < b.index));
    let nodes = || graph.pages.iter().flat_map(|page| &page.nodes);
    let ids: BTreeSet<_> = nodes().map(|node| &node.id).collect();
    assert_eq!(ids.len(), nodes().count());
    assert!(nodes().all(|node| {
        node.parent
            .as_ref()
            .is_none_or(|parent| ids.contains(parent))
    }));
    let charts = nodes().filter_map(|node| node.chart.as_ref());
    let size = |chart: &Chart| {
        let series = chart.series.iter().map(|series| {
            1 + series.categories.len() + series.x.len() + series.values.len() + series.sizes.len()
        });
        chart.categories.len() + series.sum::<usize>()
    };
    assert!(charts.map(size).sum::<usize>() <= options.limits.total_shapes);
    for page in &graph.pages {
        let edges: BTreeSet<_> = page.edges.iter().map(|edge| &edge.id).collect();
        assert_eq!(edges.len(), page.edges.len());
        let known = |id: &String| page.nodes.iter().any(|node| node.id == *id);
        for end in page.edges.iter().flat_map(|edge| [&edge.from, &edge.to]) {
            assert!(end.node.iter().chain(&end.candidates).all(known));
        }
    }
    for (page, diagram) in graph.pages.iter().zip(graph.to_mermaid()) {
        let count = |start| {
            let lines = diagram.text.lines().map(str::trim_start);
            lines.filter(|line| line.starts_with(start)).count()
        };
        let ends = count("end");
        assert_eq!(count("subgraph "), ends);
        let lines = page.edges.len() - diagram.edges_left_out;
        let nodes = page.nodes.len() - diagram.nodes_left_out;
        assert_eq!(diagram.text.lines().count(), 1 + nodes + ends + lines);
    }
    let json = graph.to_json().unwrap();
    assert_eq!(serde_json::from_str::<Graph>(&json).unwrap(), graph);
}
