use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::rc::Rc;

use pawffice_core::{
    Chart, Drawing, Limits, Package, Placeholder, Relationships, Shape, SmartArt, Warning,
    WarningCode, XmlEvent, XmlReader, attribute,
};

/// Reads the parts that hold a drawing, and remembers the layouts and masters.
pub(crate) struct Parts<R> {
    package: Package<R>,
    limits: Limits,
    shapes_left: usize,
    pub(crate) comparisons_left: usize,
    layouts: BTreeMap<String, Layout>,
    masters: BTreeMap<String, Rc<Master>>,
    /// Problems with a layout or master, which several slides can share.
    pub(crate) warnings: Vec<Warning>,
}

pub(crate) struct Part {
    /// Only slides can be hidden.
    pub(crate) hidden: bool,
    pub(crate) drawing: Drawing,
}

/// The placeholders of a master, by role.
type Master = BTreeMap<&'static str, Shape>;

/// The placeholders of a layout and its master, by role.
#[derive(Default)]
pub(crate) struct Layout {
    /// Several bodies in one layout differ by their index.
    own: BTreeMap<(&'static str, String), Shape>,
    master: Rc<Master>,
}

impl<R: Read + Seek> Parts<R> {
    pub(crate) fn new(package: Package<R>, limits: &Limits) -> Self {
        Self {
            package,
            limits: limits.clone(),
            shapes_left: limits.total_shapes,
            comparisons_left: limits.comparisons,
            layouts: BTreeMap::new(),
            masters: BTreeMap::new(),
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
            _ => return Err(wrong_root(part, root)),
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
        self.shapes_left = self.shapes_left.saturating_sub(drawing.size());
        Ok(Part { hidden, drawing })
    }

    pub(crate) fn chart(
        &mut self,
        part: &str,
        warnings: &mut Vec<Warning>,
    ) -> Result<Chart, Warning> {
        self.read_data(
            part,
            "chartSpace",
            "values and categories",
            warnings,
            Chart::read,
        )
    }

    pub(crate) fn smartart(
        &mut self,
        part: &str,
        warnings: &mut Vec<Warning>,
    ) -> Result<SmartArt, Warning> {
        self.read_data(
            part,
            "dataModel",
            "texts, shapes and links",
            warnings,
            SmartArt::read,
        )
    }

    /// `read` gets how much it may still read, and also returns whether that was enough.
    fn read_data<T>(
        &mut self,
        part: &str,
        root_name: &str,
        content: &str,
        warnings: &mut Vec<Warning>,
        read: impl FnOnce(&mut XmlReader, &mut usize) -> Result<(T, bool), Warning>,
    ) -> Result<T, Warning> {
        let xml = self.package.read_xml(part)?;
        let mut reader = XmlReader::new(part, &xml, &self.limits);
        let root = reader.next_event()?;
        if !matches!(&root, Some(XmlEvent::Start(root)) if root.local_name().as_ref() == root_name)
        {
            return Err(wrong_root(part, root_name));
        }
        let limit = self.limits.shapes.min(self.shapes_left);
        let mut left = limit;
        let (data, is_complete) = read(&mut reader, &mut left)?;
        self.shapes_left -= limit - left;
        if !is_complete {
            warnings.push(Warning {
                code: WarningCode::TooManyShapes,
                message: format!("only the first {limit} {content} were read"),
                part: Some(part.to_owned()),
            });
        }
        warnings.extend(reader.into_warnings());
        Ok(data)
    }

    pub(crate) fn relationships(&mut self, source: &str) -> Result<Relationships, Warning> {
        Relationships::read(&mut self.package, source, &self.limits)
    }

    pub(crate) fn hash(&mut self, part: &str) -> Result<String, Warning> {
        self.package.hash(part)
    }

    pub(crate) fn layout(&mut self, part: &str) -> Option<&Layout> {
        if !self.layouts.contains_key(part) {
            let layout = self.read_layout(part);
            self.layouts.insert(part.to_owned(), layout);
        }
        self.layouts.get(part)
    }

    fn read_layout(&mut self, part: &str) -> Layout {
        let mut layout = Layout::default();
        for (placeholder, shape) in self.placeholders(part, "sldLayout") {
            let role = role(&placeholder);
            let index = index(role, &placeholder);
            layout.own.entry((role, index)).or_insert(shape);
        }
        if exceeds_total_size(&self.warnings) {
            return layout;
        }
        match self.relationships(part) {
            Ok(links) => {
                if let Some(master) = links.part_of_kind("slideMaster") {
                    layout.master = self.master(master);
                }
            }
            Err(warning) => self.warnings.push(warning),
        }
        layout
    }

    fn master(&mut self, part: &str) -> Rc<Master> {
        if let Some(master) = self.masters.get(part) {
            return Rc::clone(master);
        }
        let mut master = Master::new();
        for (placeholder, shape) in self.placeholders(part, "sldMaster") {
            master.entry(role(&placeholder)).or_insert(shape);
        }
        let master = Rc::new(master);
        self.masters.insert(part.to_owned(), Rc::clone(&master));
        master
    }

    fn placeholders(&mut self, part: &str, root: &str) -> Vec<(Placeholder, Shape)> {
        match self.read(part, root) {
            Ok(Part { drawing, .. }) => {
                self.warnings.extend(drawing.warnings);
                let shapes = drawing.shapes.into_iter();
                shapes
                    .filter_map(|mut shape| Some((shape.placeholder.take()?, shape)))
                    .collect()
            }
            Err(warning) => {
                self.warnings.push(warning);
                Vec::new()
            }
        }
    }
}

impl Layout {
    /// Fills in what the shape does not say itself, when it is a placeholder.
    pub(crate) fn complete(&self, shape: &mut Shape) {
        let Some(placeholder) = &shape.placeholder else {
            return;
        };
        let role = role(placeholder);
        let own = self.own.get(&(role, index(role, placeholder)));
        for source in own.into_iter().chain(self.master.get(role)) {
            shape.transform = shape.transform.or(source.transform);
            shape.fill = shape.fill.or(source.fill);
            shape.border = shape.border.or(source.border);
        }
    }
}

fn wrong_root(part: &str, root: &str) -> Warning {
    Warning {
        code: WarningCode::XmlMalformed,
        message: format!("the part is not a {root}"),
        part: Some(part.to_owned()),
    }
}

/// Nothing more can be read after this.
pub(crate) fn exceeds_total_size<'a>(warnings: impl IntoIterator<Item = &'a Warning>) -> bool {
    let mut warnings = warnings.into_iter();
    warnings.any(|warning| warning.code == WarningCode::TotalSizeExceeded)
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
