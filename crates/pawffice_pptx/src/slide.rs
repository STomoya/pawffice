use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek};

use pawffice_core::{
    Chart, Drawing, NodeKind, Page, PageKind, Relationships, Shape, ShapeKind, Warning, WarningCode,
};

use crate::layout::{Part, Parts, exceeds_total_size};

pub(crate) struct Slide {
    pub(crate) page: Page,
    pub(crate) images: Images,
}

#[derive(Default)]
pub(crate) struct Images {
    pub(crate) parts: Vec<String>,
    /// For each picture on the page, the position of its image in `parts`.
    pub(crate) of_pictures: Vec<Option<usize>>,
}

pub(crate) fn read<R: Read + Seek>(
    parts: &mut Parts<R>,
    index: usize,
    part: &str,
) -> Result<Slide, Warning> {
    let Part {
        hidden,
        mut drawing,
    } = parts.read(part, "sld")?;
    let needs_layout = drawing.shapes.iter().any(|shape| {
        let is_complete =
            shape.transform.is_some() && shape.fill.is_some() && shape.border.is_some();
        shape.placeholder.is_some() && !is_complete
    });
    let mut images = Images::default();
    let mut notes = None;
    let mut charts = Vec::new();
    match parts.relationships(part) {
        Ok(links) => {
            if needs_layout
                && let Some(layout) = links.part_of_kind("slideLayout")
                && let Some(layout) = parts.layout(layout)
            {
                for shape in &mut drawing.shapes {
                    layout.complete(shape);
                }
            }
            images = find_images(&mut drawing, &links, part);
            if let Some(part) = links.part_of_kind("notesSlide")
                && !exceeds_total_size(&parts.warnings)
            {
                notes = read_notes(parts, part, &mut drawing.warnings);
            }
            charts = read_charts(parts, &mut drawing, &links, part);
        }
        // A slide that links to nothing needs no such part.
        Err(warning) => {
            let has_links = drawing
                .shapes
                .iter()
                .any(|shape| shape.image.is_some() || shape.chart.is_some());
            if needs_layout || has_links || warning.code != WarningCode::PartMissing {
                drawing.warnings.push(warning);
            }
        }
    }
    let ids = ids(index, &drawing.shapes);
    let (mut nodes, edges) = drawing.connect(part, &ids, &mut parts.comparisons_left);
    let chart_nodes = nodes.iter_mut().filter(|node| node.kind == NodeKind::Chart);
    for (node, chart) in chart_nodes.zip(charts) {
        node.chart = chart;
    }
    let page = Page {
        kind: PageKind::Slide,
        index,
        hidden,
        title: title(&drawing.shapes),
        notes,
        nodes,
        edges,
        warnings: drawing.warnings,
    };
    Ok(Slide { page, images })
}

fn find_images(drawing: &mut Drawing, links: &Relationships, part: &str) -> Images {
    let mut images = Images::default();
    // Many pictures can share an image, and a hostile file can give it a very long name.
    let mut known: BTreeMap<&str, Option<usize>> = BTreeMap::new();
    let mut positions: BTreeMap<&str, usize> = BTreeMap::new();
    let mut missing = 0;
    let pictures = drawing
        .shapes
        .iter()
        .filter(|shape| shape.kind == ShapeKind::Picture);
    for picture in pictures {
        let image = picture.image.as_ref().and_then(|id| {
            *known.entry(id).or_insert_with(|| {
                let Some(link) = links.get(id) else {
                    missing += 1;
                    return None;
                };
                // Images outside the file are never opened.
                let part = link.part.as_deref()?;
                let position = *positions.entry(part).or_insert(images.parts.len());
                if position == images.parts.len() {
                    images.parts.push(part.to_owned());
                }
                Some(position)
            })
        });
        images.of_pictures.push(image);
    }
    if missing > 0 {
        drawing.warnings.push(Warning {
            code: WarningCode::PartMissing,
            message: format!("{missing} images of pictures are not linked to a file"),
            part: Some(part.to_owned()),
        });
    }
    images
}

/// The data of each chart on the page.
fn read_charts<R: Read + Seek>(
    parts: &mut Parts<R>,
    drawing: &mut Drawing,
    links: &Relationships,
    part: &str,
) -> Vec<Option<Chart>> {
    let mut charts = Vec::new();
    let mut warnings = Vec::new();
    let mut stop = exceeds_total_size(parts.warnings.iter().chain(&drawing.warnings));
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut missing: BTreeSet<&str> = BTreeSet::new();
    let shapes = drawing
        .shapes
        .iter()
        .filter(|shape| shape.kind == ShapeKind::Chart);
    for shape in shapes {
        charts.push(None);
        let Some(id) = &shape.chart else {
            continue;
        };
        let Some(link) = links.get(id) else {
            missing.insert(id);
            continue;
        };
        // Newer types, such as waterfall charts, have another format and another kind of link.
        // Parts outside the file are never opened.
        let (Some(part), "chart", false) = (link.part.as_deref(), &*link.kind, stop) else {
            continue;
        };
        let known = warnings.len();
        let chart = parts.chart(part, &mut warnings);
        stop = exceeds_total_size(warnings.iter().skip(known));
        // Many charts can share a part, which should not give the same warning each time.
        if !seen.insert(part) && !stop {
            warnings.truncate(known);
        }
        if let Some(last) = charts.last_mut() {
            *last = chart;
        }
    }
    drawing.warnings.append(&mut warnings);
    if !missing.is_empty() {
        drawing.warnings.push(Warning {
            code: WarningCode::PartMissing,
            message: format!("{} charts are not linked to a file", missing.len()),
            part: Some(part.to_owned()),
        });
    }
    charts
}

/// The page of the notes also has other shapes, such as a small picture of the slide.
fn read_notes<R: Read + Seek>(
    parts: &mut Parts<R>,
    part: &str,
    warnings: &mut Vec<Warning>,
) -> Option<String> {
    let mut drawing = match parts.read(part, "notes") {
        Ok(notes) => notes.drawing,
        Err(warning) => {
            warnings.push(warning);
            return None;
        }
    };
    warnings.append(&mut drawing.warnings);
    let is_body = |shape: &Shape| {
        shape
            .placeholder
            .as_ref()
            .is_some_and(|it| it.kind == "body")
    };
    let mut texts = drawing
        .shapes
        .into_iter()
        .filter(is_body)
        .map(|shape| shape.text);
    texts.find(|text| !text.trim().is_empty())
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
