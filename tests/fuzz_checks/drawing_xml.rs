//! Shared by the fuzz target and the test that replays its past crashes.

use pawffice_core::{Drawing, Limits, ShapeKind, XmlReader};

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

    assert!(drawing.shapes.len() <= limits.shapes);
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
        let text: Vec<char> = shape.text.chars().collect();
        let mut previous_end = 0;
        for &[start, end] in &shape.struck {
            assert!(previous_end <= start && start < end);
            assert!(!text[start..end].contains(&'\n'));
            previous_end = end;
        }
    }

    let ids: Vec<_> = (0..drawing.shapes.len())
        .map(|index| index.to_string())
        .collect();
    let (nodes, edges) = drawing.connect("p.xml", &ids, &mut 500);
    assert_eq!(nodes.len() + edges.len(), ids.len());
    let known = |id: &String| nodes.iter().any(|node| node.id == *id);
    for end in edges.iter().flat_map(|edge| [&edge.from, &edge.to]) {
        assert!(end.node.iter().chain(&end.candidates).all(known));
    }
    assert!(
        nodes
            .iter()
            .filter_map(|node| node.label.as_ref())
            .all(|label| known(&label.node))
    );
}
