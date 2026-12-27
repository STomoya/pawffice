use std::collections::BTreeMap;
use std::io::{Read, Seek};

use pawffice_core::{Page, PageKind, Shape, Warning};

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
    // Fill and border only matter for matching arrows.
    let has_lines = drawing.shapes.iter().any(Shape::is_line);
    let inherits = |shape: &Shape| {
        let looks = shape.fill.is_some() && shape.border.is_some();
        shape.placeholder.is_some() && (shape.transform.is_none() || has_lines && !looks)
    };
    if drawing.shapes.iter().any(inherits) {
        match parts.layout_of(part) {
            Ok(Some(layout)) => {
                for shape in &mut drawing.shapes {
                    layout.complete(shape);
                }
            }
            Ok(None) => {}
            Err(warning) => drawing.warnings.push(warning),
        }
    }
    let ids = ids(index, &drawing.shapes);
    let (nodes, edges) = drawing.connect(part, &ids, &mut parts.comparisons_left);
    Ok(Page {
        kind: PageKind::Slide,
        index,
        hidden,
        title: title(&drawing.shapes),
        notes: None,
        nodes,
        edges,
        warnings: drawing.warnings,
    })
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
