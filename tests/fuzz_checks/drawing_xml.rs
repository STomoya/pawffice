//! Shared by the fuzz target and the test that replays its past crashes.

use pawffice_core::{Drawing, Edge, EdgeOrigin, Limits, ShapeKind, TextRange, XmlReader};

pub fn check(data: &[u8]) {
    let Ok(xml) = str::from_utf8(data) else {
        return;
    };
    let limits = Limits {
        xml_depth: 32,
        group_depth: 4,
        shapes: 50,
        ..Limits::default()
    };
    let mut reader = XmlReader::new("p.xml", xml, &limits);
    let Ok(Some(_)) = reader.next_event() else {
        return;
    };
    let Ok(mut drawing) = Drawing::read(&mut reader, &limits) else {
        return;
    };

    assert!(drawing.size() <= limits.shapes);
    for (index, shape) in drawing.shapes.iter().enumerate() {
        if let Some(parent) = shape.parent {
            assert!(parent < index);
            assert_eq!(drawing.shapes[parent].kind, ShapeKind::Group);
        }
        if let Some(position) = drawing.position(shape) {
            let [_, _, width, height] = position.bbox;
            assert!(width >= 0 && height >= 0);
            assert!((0.0..360.0).contains(&position.rotation));
        }
        check_struck(&shape.text, &shape.struck);
        assert_eq!(shape.rows.is_some(), shape.kind == ShapeKind::Table);
        let rows = shape.rows.as_deref().unwrap_or_default();
        for (index, row) in rows.iter().enumerate() {
            for cell in row {
                check_struck(&cell.text, &cell.struck);
                assert!((1..=rows.len() - index).contains(&(cell.row_span as usize)));
                assert!(cell.col_span >= 1);
            }
        }
    }

    let ids: Vec<_> = (0..drawing.shapes.len())
        .map(|index| index.to_string())
        .collect();
    let (nodes, edges) = drawing.connect("p.xml", &ids, &mut 500);
    // Block arrows and speech bubbles are nodes and edges.
    let is_line =
        |edge: &&Edge| matches!(edge.origin, EdgeOrigin::Connector | EdgeOrigin::LineShape);
    assert_eq!(
        nodes.len() + edges.iter().filter(is_line).count(),
        ids.len()
    );
    let known = |id: &String| nodes.iter().any(|node| node.id == *id);
    for end in edges.iter().flat_map(|edge| [&edge.from, &edge.to]) {
        assert!(end.node.iter().chain(&end.candidates).all(known));
    }
    assert!(
        nodes
            .iter()
            .filter_map(|node| node.label.as_ref())
            .chain(edges.iter().filter_map(|edge| edge.label.as_ref()))
            .all(|label| known(&label.node))
    );
}

fn check_struck(text: &str, struck: &[TextRange]) {
    let text: Vec<char> = text.chars().collect();
    let mut previous_end = 0;
    for &[start, end] in struck {
        assert!(previous_end <= start && start < end);
        assert!(!text[start..end].contains(&'\n'));
        previous_end = end;
    }
}
