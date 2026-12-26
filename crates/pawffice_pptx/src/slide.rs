use pawffice_core::{Limits, Page, PageKind, Warning, WarningCode, XmlEvent, XmlReader, attribute};

pub(crate) fn read(index: usize, part: &str, xml: &str, limits: &Limits) -> Result<Page, Warning> {
    let mut reader = XmlReader::new(part, xml, limits);
    let mut hidden = false;
    let mut titles = Titles::default();
    let mut shape: Option<Shape> = None;
    let mut depth = 0;
    let mut in_text = false;
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(element) => {
                depth += 1;
                let name = element.local_name();
                match (name.as_ref(), &mut shape) {
                    ("sld", _) if depth == 1 => {
                        let show = attribute(&element, "show");
                        hidden = matches!(show.as_deref(), Some("0" | "false"));
                    }
                    (other, _) if depth == 1 => {
                        return Err(Warning {
                            code: WarningCode::XmlMalformed,
                            message: format!("expected a slide, but found {other}"),
                            part: Some(part.to_owned()),
                        });
                    }
                    ("sp", None) => {
                        shape = Some(Shape {
                            depth,
                            ..Shape::default()
                        });
                    }
                    ("cNvPr", Some(shape)) => {
                        shape.name = attribute(&element, "name").unwrap_or_default();
                    }
                    ("ph", Some(shape)) => {
                        shape.placeholder = Some(attribute(&element, "type").unwrap_or_default());
                    }
                    ("p", Some(shape)) => {
                        if shape.has_paragraph {
                            shape.text.push('\n');
                        }
                        shape.has_paragraph = true;
                    }
                    ("br", Some(shape)) => shape.text.push('\n'),
                    ("t", Some(_)) => in_text = true,
                    _ => {}
                }
            }
            XmlEvent::End => {
                in_text = false;
                if let Some(ended) = shape.take_if(|shape| shape.depth == depth) {
                    titles.add(ended);
                }
                depth -= 1;
            }
            XmlEvent::Text(text) => {
                if in_text && let Some(shape) = &mut shape {
                    shape.text += &text;
                }
            }
        }
    }
    Ok(Page {
        kind: PageKind::Slide,
        index,
        hidden,
        title: titles.placeholder.or(titles.unlinked),
        notes: None,
        nodes: Vec::new(),
        edges: Vec::new(),
        warnings: reader.into_warnings(),
    })
}

#[derive(Default)]
struct Shape {
    depth: usize,
    name: String,
    placeholder: Option<String>,
    has_paragraph: bool,
    text: String,
}

#[derive(Default)]
struct Titles {
    placeholder: Option<String>,
    /// From a shape that has lost its link to the title of the layout, but kept its default name.
    /// In the sample deck, most titles are like that.
    unlinked: Option<String>,
}

impl Titles {
    fn add(&mut self, shape: Shape) {
        if shape.text.trim().is_empty() {
            return;
        }
        match shape.placeholder.as_deref() {
            Some("title" | "ctrTitle") => {
                self.placeholder.get_or_insert(shape.text);
            }
            None if is_default_title_name(&shape.name) => {
                self.unlinked.get_or_insert(shape.text);
            }
            _ => {}
        }
    }
}

/// PowerPoint names a new title `タイトル 1` or `Title 1`, depending on its language.
fn is_default_title_name(name: &str) -> bool {
    name.strip_prefix("タイトル ")
        .or_else(|| name.strip_prefix("Title "))
        .is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}
