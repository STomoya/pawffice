use std::collections::BTreeMap;
use std::io::{Read, Seek};

use pawffice_core::{
    Drawing, Node, NodeKind, Page, PageKind, Position, Shape, ShapeKind, Warning, WarningCode,
};

use crate::layout::{Part, Parts};

pub(crate) fn read<R: Read + Seek>(
    parts: &mut Parts<R>,
    index: usize,
    part: &str,
) -> Result<Page, Warning> {
    let Part {
        hidden,
        mut drawing,
    } = parts.read(part, "sld")?;
    let inherits = |shape: &Shape| shape.transform.is_none() && shape.placeholder.is_some();
    if drawing.shapes.iter().any(inherits) {
        match parts.layout_of(part) {
            Ok(Some(layout)) => {
                for shape in &mut drawing.shapes {
                    if let (None, Some(placeholder)) = (shape.transform, &shape.placeholder) {
                        shape.transform = layout.transform(placeholder);
                    }
                }
            }
            Ok(None) => {}
            Err(warning) => drawing.warnings.push(warning),
        }
    }
    let nodes = nodes(index, part, &mut drawing);
    Ok(Page {
        kind: PageKind::Slide,
        index,
        hidden,
        title: title(&drawing.shapes),
        notes: None,
        nodes,
        edges: Vec::new(),
        warnings: drawing.warnings,
    })
}

fn nodes(slide: usize, part: &str, drawing: &mut Drawing) -> Vec<Node> {
    let ids = ids(slide, &drawing.shapes);
    let mut without_position = 0;
    let mut nodes = Vec::new();
    for (shape, id) in drawing.shapes.iter().zip(&ids) {
        let kind = match shape.kind {
            ShapeKind::Shape => NodeKind::Shape,
            ShapeKind::Picture => NodeKind::Picture,
            ShapeKind::Table => NodeKind::Table,
            ShapeKind::Chart => NodeKind::Chart,
            ShapeKind::SmartArt => NodeKind::SmartArt,
            ShapeKind::Group => NodeKind::Group,
            ShapeKind::Connector => continue,
        };
        let position = drawing.position(shape).unwrap_or_else(|| {
            without_position += 1;
            Position::default()
        });
        nodes.push(Node {
            id: id.clone(),
            kind,
            geometry: shape.geometry.clone(),
            text: shape.text.clone(),
            struck: shape.struck.clone(),
            parent: shape.parent.and_then(|parent| ids.get(parent)).cloned(),
            bbox: position.bbox,
            rotation: position.rotation,
            label: None,
            rows: None,
            image_hash: None,
        });
    }
    if without_position > 0 {
        drawing.warnings.push(Warning {
            code: WarningCode::PositionMissing,
            message: format!("{without_position} shapes do not say where they are"),
            part: Some(part.to_owned()),
        });
    }
    nodes
}

/// A file can use an ID twice. All but the first then get a number at the end, such as `s3/14-2`.
fn ids(slide: usize, shapes: &[Shape]) -> Vec<String> {
    let mut seen: BTreeMap<u32, usize> = BTreeMap::new();
    let id = |shape: &Shape| {
        // Only numbers are valid. Copying any other text into each shape of a group could take
        // unlimited memory.
        let id = shape.id.parse().unwrap_or(0);
        let count = seen.entry(id).or_default();
        *count += 1;
        match count {
            1 => format!("s{slide}/{id}"),
            _ => format!("s{slide}/{id}-{count}"),
        }
    };
    shapes.iter().map(id).collect()
}

fn title(shapes: &[Shape]) -> Option<String> {
    let first = |is_title: fn(&Shape) -> bool| {
        shapes
            .iter()
            .find(|shape| is_title(shape) && !shape.text.trim().is_empty())
    };
    let linked = first(|shape| {
        let placeholder = shape.placeholder.as_ref();
        placeholder.is_some_and(|it| matches!(&*it.kind, "title" | "ctrTitle"))
    });
    // A shape can lose its link to the title of the layout, but keep its default name. In the sample
    // deck, most titles are like that.
    linked
        .or_else(|| {
            first(|shape| shape.placeholder.is_none() && is_default_title_name(&shape.name))
        })
        .map(|shape| shape.text.clone())
}

/// PowerPoint names a new title `タイトル 1` or `Title 1`, depending on its language.
fn is_default_title_name(name: &str) -> bool {
    name.strip_prefix("タイトル ")
        .or_else(|| name.strip_prefix("Title "))
        .is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}
