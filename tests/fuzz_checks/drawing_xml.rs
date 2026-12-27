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
    let Ok(drawing) = Drawing::read(&mut reader, &limits) else {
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
}
