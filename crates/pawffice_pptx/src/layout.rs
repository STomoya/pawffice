use std::collections::BTreeMap;
use std::io::{Read, Seek};

use pawffice_core::{
    Drawing, Limits, Package, Placeholder, Relationships, Transform, Warning, WarningCode,
    XmlEvent, XmlReader, attribute,
};

/// Reads the parts that hold a drawing, and remembers the layouts.
pub(crate) struct Parts<R> {
    package: Package<R>,
    limits: Limits,
    shapes_left: usize,
    layouts: BTreeMap<String, Layout>,
    /// Problems with a layout or master, which several slides can share.
    pub(crate) warnings: Vec<Warning>,
}

pub(crate) struct Part {
    /// Only slides can be hidden.
    pub(crate) hidden: bool,
    pub(crate) drawing: Drawing,
}

/// Where the placeholders of a layout and its master are, by role.
#[derive(Default)]
pub(crate) struct Layout {
    /// Several bodies in one layout differ by their index.
    own: BTreeMap<(&'static str, String), Transform>,
    master: BTreeMap<&'static str, Transform>,
}

impl<R: Read + Seek> Parts<R> {
    pub(crate) fn new(package: Package<R>, limits: &Limits) -> Self {
        Self {
            package,
            limits: limits.clone(),
            shapes_left: limits.total_shapes,
            layouts: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    pub(crate) fn read(&mut self, part: &str, root: &str) -> Result<Part, Warning> {
        let xml = self.package.read_xml(part)?;
        let limits = Limits {
            shapes: self.limits.shapes.min(self.shapes_left),
            ..self.limits.clone()
        };
        let mut reader = XmlReader::new(part, &xml, &limits);
        let hidden = match reader.next_event()? {
            Some(XmlEvent::Start(element)) if element.local_name().as_ref() == root => {
                matches!(attribute(&element, "show").as_deref(), Some("0" | "false"))
            }
            _ => {
                return Err(Warning {
                    code: WarningCode::XmlMalformed,
                    message: format!("the part is not a {root}"),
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
                "spTree" => drawing = Drawing::read(&mut reader, &limits)?,
                _ => reader.skip_element()?,
            }
        }
        drawing.warnings.extend(reader.into_warnings());
        self.shapes_left = self.shapes_left.saturating_sub(drawing.shapes.len());
        Ok(Part { hidden, drawing })
    }

    pub(crate) fn layout_of(&mut self, slide: &str) -> Result<Option<&Layout>, Warning> {
        let Some(part) = self.linked(slide, "slideLayout")? else {
            return Ok(None);
        };
        if !self.layouts.contains_key(&part) {
            let layout = self.read_layout(&part);
            self.layouts.insert(part.clone(), layout);
        }
        Ok(self.layouts.get(&part))
    }

    fn read_layout(&mut self, part: &str) -> Layout {
        let mut layout = Layout::default();
        for (placeholder, transform) in self.placeholders(part, "sldLayout") {
            let role = role(&placeholder);
            let index = index(role, &placeholder);
            layout.own.entry((role, index)).or_insert(transform);
        }
        match self.linked(part, "slideMaster") {
            Ok(Some(master)) => {
                for (placeholder, transform) in self.placeholders(&master, "sldMaster") {
                    let role = role(&placeholder);
                    layout.master.entry(role).or_insert(transform);
                }
            }
            Ok(None) => {}
            Err(warning) => self.warnings.push(warning),
        }
        layout
    }

    fn placeholders(&mut self, part: &str, root: &str) -> Vec<(Placeholder, Transform)> {
        match self.read(part, root) {
            Ok(Part { drawing, .. }) => {
                self.warnings.extend(drawing.warnings);
                let shapes = drawing.shapes.into_iter();
                shapes
                    .filter_map(|shape| Some((shape.placeholder?, shape.transform?)))
                    .collect()
            }
            Err(warning) => {
                self.warnings.push(warning);
                Vec::new()
            }
        }
    }

    /// The part that `source` has a relationship of this kind to.
    fn linked(&mut self, source: &str, kind: &str) -> Result<Option<String>, Warning> {
        let relationships = Relationships::read(&mut self.package, source, &self.limits)?;
        Ok(relationships.of_kind(kind).and_then(|it| it.part.clone()))
    }
}

impl Layout {
    pub(crate) fn transform(&self, placeholder: &Placeholder) -> Option<Transform> {
        let role = role(placeholder);
        let own = self.own.get(&(role, index(role, placeholder)));
        own.or_else(|| self.master.get(role)).copied()
    }
}

/// A layout can have one of each role, except for bodies. A master has one body for all of them.
fn role(placeholder: &Placeholder) -> &'static str {
    match &*placeholder.kind {
        "title" | "ctrTitle" => "title",
        "dt" => "dt",
        "ftr" => "ftr",
        "sldNum" => "sldNum",
        _ => "body",
    }
}

fn index(role: &str, placeholder: &Placeholder) -> String {
    match role {
        "body" => placeholder.index.clone(),
        _ => String::new(),
    }
}
