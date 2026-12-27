use pawffice_core::{
    Drawing, Limits, Page, PageKind, Shape, Warning, WarningCode, XmlEvent, XmlReader, attribute,
};

pub(crate) fn read(index: usize, part: &str, xml: &str, limits: &Limits) -> Result<Page, Warning> {
    let mut reader = XmlReader::new(part, xml, limits);
    let hidden = match reader.next_event()? {
        Some(XmlEvent::Start(root)) if root.local_name().as_ref() == "sld" => {
            matches!(attribute(&root, "show").as_deref(), Some("0" | "false"))
        }
        _ => {
            return Err(Warning {
                code: WarningCode::XmlMalformed,
                message: "the part is not a slide".to_owned(),
                part: Some(part.to_owned()),
            });
        }
    };
    let mut drawing = Drawing::default();
    while let Some(event) = reader.next_event()? {
        let XmlEvent::Start(element) = event else {
            continue;
        };
        match element.local_name().as_ref() {
            "cSld" => {}
            "spTree" => drawing = Drawing::read(&mut reader, limits)?,
            _ => reader.skip_element()?,
        }
    }
    let mut warnings = drawing.warnings;
    warnings.extend(reader.into_warnings());
    Ok(Page {
        kind: PageKind::Slide,
        index,
        hidden,
        title: title(&drawing.shapes),
        notes: None,
        nodes: Vec::new(),
        edges: Vec::new(),
        warnings,
    })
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
