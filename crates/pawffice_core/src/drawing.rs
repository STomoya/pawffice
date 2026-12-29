use quick_xml::events::BytesStart;

use crate::{
    Arrow, Cell, Limits, TextRange, Warning, WarningCode, XmlEvent, XmlReader, attribute,
    prefixed_attribute,
};

/// The shapes of one drawing, as they are written in the file.
#[derive(Debug, Default)]
pub struct Drawing {
    /// In drawing order, from back to front. A group comes before the shapes in it.
    pub shapes: Vec<Shape>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    /// As written in the file, so it can be empty or used twice.
    pub id: String,
    pub name: String,
    /// Only in the drawing of a SmartArt graphic: ID of the point that the shape stands for.
    pub model_id: Option<String>,
    pub kind: ShapeKind,
    /// Position of the group in `Drawing::shapes`, always before the shape itself.
    pub parent: Option<usize>,
    /// Set when the shape inherits what it does not say itself, such as its position.
    pub placeholder: Option<Placeholder>,
    pub transform: Option<Transform>,
    /// The preset name, unchanged. `None` for anything without a preset.
    pub geometry: Option<String>,
    /// Only for speech bubbles: where the pointer ends, from the center of the bubble and in
    /// 100,000ths of its size.
    pub pointer: Option<[i64; 2]>,
    /// With `\n` for each new paragraph or line break, but empty when there is nothing else.
    pub text: String,
    /// A range never contains a line break.
    pub struck: Vec<TextRange>,
    /// Only for tables.
    pub rows: Option<Vec<Vec<Cell>>>,
    /// Only for pictures: ID of the relationship to the image file.
    pub image: Option<String>,
    /// Only for charts and SmartArt: ID of the relationship to the part with the data.
    pub data: Option<String>,
    /// `None` when the shape does not say. A placeholder can then take it from its layout.
    pub fill: Option<Fill>,
    /// Also `None` when the shape does not say.
    pub border: Option<bool>,
    /// Lines that are not a connector can have arrowheads too.
    pub arrow: Arrow,
    /// ID of the shape that the start of a connector is attached to.
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShapeKind {
    /// Also a frame with content of an unknown type.
    #[default]
    Shape,
    Connector,
    Picture,
    Table,
    Chart,
    SmartArt,
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    None,
    Own,
    /// The same as the group around the shape.
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub kind: String,
    pub index: String,
}

/// Position in the coordinates of the parent, before rotation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transform {
    pub offset: [i64; 2],
    pub size: [i64; 2],
    /// Only for groups: offset and size of the coordinates that the shapes in it use.
    pub child: Option<([i64; 2], [i64; 2])>,
    /// Clockwise, in 60,000ths of a degree.
    pub rotation: i64,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

/// An element around the next shape.
enum Open {
    /// Position in `Drawing::shapes`.
    Group(usize),
    /// Several versions of the same content, with the number of shapes before it.
    Alternatives(usize),
    Alternative,
}

impl Drawing {
    /// Reads the content of the element that `reader` has just entered, up to its end.
    pub fn read(reader: &mut XmlReader, limits: &Limits) -> Result<Self, Warning> {
        let mut drawing = Self::default();
        let mut open: Vec<Open> = Vec::new();
        let mut left = limits.shapes;
        let too_many = |reader: &XmlReader| {
            let message = format!(
                "only the first {} shapes and cells were read",
                limits.shapes
            );
            reader.warning(WarningCode::TooManyShapes, message)
        };
        while let Some(event) = reader.next_event()? {
            let element = match event {
                XmlEvent::Start(element) => element,
                XmlEvent::End if open.pop().is_none() => break,
                XmlEvent::End | XmlEvent::Text(_) => continue,
            };
            let name = element.local_name();
            let kind = match (name.as_ref(), open.last()) {
                ("sp", _) => ShapeKind::Shape,
                ("cxnSp", _) => ShapeKind::Connector,
                ("pic", _) => ShapeKind::Picture,
                // The type of the content replaces this.
                ("graphicFrame", _) => ShapeKind::Shape,
                ("grpSp", _) => ShapeKind::Group,
                ("nvGrpSpPr" | "grpSpPr", Some(&Open::Group(index))) => {
                    match drawing.shapes.get_mut(index) {
                        Some(group) => {
                            group.read_content(reader, &mut left)?;
                        }
                        None => reader.skip_element()?,
                    }
                    continue;
                }
                ("AlternateContent", _) => {
                    open.push(Open::Alternatives(drawing.shapes.len()));
                    continue;
                }
                // The first version with a shape in it wins. The others show the same thing again.
                ("Choice" | "Fallback", Some(&Open::Alternatives(before)))
                    if drawing.shapes.len() == before =>
                {
                    open.push(Open::Alternative);
                    continue;
                }
                _ => {
                    reader.skip_element()?;
                    continue;
                }
            };
            if left == 0 {
                drawing.warn_once(too_many(reader));
                reader.skip_element()?;
                continue;
            }
            let groups = open.iter().filter_map(|open| match open {
                Open::Group(index) => Some(*index),
                _ => None,
            });
            let mut shape = Shape {
                kind,
                model_id: attribute(&element, "modelId"),
                parent: groups.clone().next_back(),
                ..Shape::default()
            };
            let is_group = kind == ShapeKind::Group;
            if is_group && groups.count() >= limits.group_depth {
                let message = format!("groups are nested deeper than {}", limits.group_depth);
                drawing.warn_once(reader.warning(WarningCode::GroupTooDeep, message));
                reader.skip_element()?;
                continue;
            }
            left -= 1;
            if is_group {
                open.push(Open::Group(drawing.shapes.len()));
            } else if !shape.read_content(reader, &mut left)? {
                drawing.warn_once(too_many(reader));
            }
            drawing.shapes.push(shape);
        }
        Ok(drawing)
    }

    /// Counts what `Limits::shapes` counts.
    pub fn size(&self) -> usize {
        let rows = self.shapes.iter().filter_map(|shape| shape.rows.as_ref());
        self.shapes.len() + rows.flatten().map(|row| 1 + row.len()).sum::<usize>()
    }

    /// A hostile drawing can give millions of the same warning.
    fn warn_once(&mut self, warning: Warning) {
        if self.warnings.iter().all(|known| known.code != warning.code) {
            self.warnings.push(warning);
        }
    }
}

impl Shape {
    /// Reads up to the end of the element that `reader` has just entered. `left` is how many rows and
    /// cells may still be read. Returns `false` when a table has more.
    fn read_content(&mut self, reader: &mut XmlReader, left: &mut usize) -> Result<bool, Warning> {
        let mut is_complete = true;
        let mut depth = 0;
        while let Some(event) = reader.next_event()? {
            let element = match event {
                XmlEvent::Start(element) => element,
                XmlEvent::End if depth == 0 => break,
                XmlEvent::End => {
                    depth -= 1;
                    continue;
                }
                XmlEvent::Text(_) => continue,
            };
            match element.local_name().as_ref() {
                "nvSpPr" | "nvCxnSpPr" | "nvPicPr" | "nvGraphicFramePr" | "cNvCxnSpPr" | "nvPr"
                | "spPr" | "style" | "graphic" => {
                    depth += 1;
                    continue;
                }
                "xfrm" => {
                    self.transform = read_transform(reader, &element)?;
                    continue;
                }
                "ln" => {
                    self.read_line(reader)?;
                    continue;
                }
                "blipFill" if self.kind == ShapeKind::Picture && self.image.is_none() => {
                    self.image = read_image(reader)?;
                    continue;
                }
                "txBody" if self.text.is_empty() => {
                    (self.text, self.struck) = read_text(reader)?;
                    continue;
                }
                "cNvPr" => {
                    self.id = attribute(&element, "id").unwrap_or_default();
                    self.name = attribute(&element, "name").unwrap_or_default();
                }
                "ph" => {
                    self.placeholder = Some(Placeholder {
                        kind: attribute(&element, "type").unwrap_or_else(|| "obj".to_owned()),
                        index: attribute(&element, "idx").unwrap_or_else(|| "0".to_owned()),
                    });
                }
                "stCxn" => self.start = attribute(&element, "id"),
                "endCxn" => self.end = attribute(&element, "id"),
                "prstGeom" => {
                    self.geometry = attribute(&element, "prst");
                    if let Some(setting) = self.geometry.as_deref().and_then(PointerSetting::of) {
                        self.pointer = Some(setting.read(reader)?);
                        continue;
                    }
                }
                "noFill" => self.fill = Some(Fill::None),
                "solidFill" | "gradFill" | "blipFill" | "pattFill" => self.fill = Some(Fill::Own),
                "grpFill" => self.fill = Some(Fill::Group),
                // The style comes after the properties of the shape, which win.
                "lnRef" => {
                    self.border.get_or_insert(has_style(&element));
                }
                "fillRef" => {
                    self.fill.get_or_insert(match has_style(&element) {
                        true => Fill::Own,
                        false => Fill::None,
                    });
                }
                "graphicData" if self.kind == ShapeKind::Shape => {
                    let uri = attribute(&element, "uri").unwrap_or_default();
                    self.kind = match uri.rsplit('/').next() {
                        Some("table") => ShapeKind::Table,
                        Some("chart" | "chartex") => ShapeKind::Chart,
                        Some("diagram") => ShapeKind::SmartArt,
                        _ => {
                            // Such as an embedded object, which shows a preview.
                            self.fill = Some(Fill::Own);
                            ShapeKind::Shape
                        }
                    };
                    if self.kind == ShapeKind::Table {
                        let rows;
                        (rows, is_complete) = read_table(reader, left)?;
                        self.rows = Some(rows);
                        continue;
                    }
                    if self.kind == ShapeKind::Chart {
                        self.data = read_data_link(reader, "chart", "id")?;
                        continue;
                    }
                    if self.kind == ShapeKind::SmartArt {
                        self.data = read_data_link(reader, "relIds", "dm")?;
                        continue;
                    }
                }
                _ => {}
            }
            reader.skip_element()?;
        }
        if let (ShapeKind::SmartArt, Some(transform)) = (self.kind, &mut self.transform) {
            // The shapes of its own drawing start at its corner.
            transform.child = Some(([0, 0], transform.size));
        }
        Ok(is_complete)
    }

    fn read_line(&mut self, reader: &mut XmlReader) -> Result<(), Warning> {
        while let Some(event) = reader.next_event()? {
            let element = match event {
                XmlEvent::Start(element) => element,
                XmlEvent::End => break,
                XmlEvent::Text(_) => continue,
            };
            match element.local_name().as_ref() {
                "noFill" => self.border = Some(false),
                "solidFill" | "gradFill" | "pattFill" => self.border = Some(true),
                // The head is at the start of the line and the tail at its end.
                "headEnd" if has_arrowhead(&element) => {
                    self.arrow = match self.arrow {
                        Arrow::None | Arrow::Backward => Arrow::Backward,
                        Arrow::Forward | Arrow::Both => Arrow::Both,
                    };
                }
                "tailEnd" if has_arrowhead(&element) => {
                    self.arrow = match self.arrow {
                        Arrow::None | Arrow::Forward => Arrow::Forward,
                        Arrow::Backward | Arrow::Both => Arrow::Both,
                    };
                }
                _ => {}
            }
            reader.skip_element()?;
        }
        Ok(())
    }
}

/// How a kind of speech bubble says where its pointer ends.
struct PointerSetting {
    /// For x and y.
    names: [&'static str; 2],
    default: [i64; 2],
    center: i64,
}

impl PointerSetting {
    fn of(geometry: &str) -> Option<Self> {
        let (names, default, center) = match geometry {
            "wedgeRectCallout"
            | "wedgeRoundRectCallout"
            | "wedgeEllipseCallout"
            | "cloudCallout" => (["adj1", "adj2"], [-20_833, 62_500], 0),
            "callout1" | "borderCallout1" | "accentCallout1" | "accentBorderCallout1" => {
                (["adj4", "adj3"], [-38_333, 112_500], 50_000)
            }
            "callout2" | "borderCallout2" | "accentCallout2" | "accentBorderCallout2" => {
                (["adj6", "adj5"], [-46_667, 112_500], 50_000)
            }
            "callout3" | "borderCallout3" | "accentCallout3" | "accentBorderCallout3" => {
                (["adj8", "adj7"], [-8_333, 112_963], 50_000)
            }
            _ => return None,
        };
        Some(Self {
            names,
            default,
            center,
        })
    }

    /// Reads up to the end of the geometry that `reader` has just entered.
    fn read(&self, reader: &mut XmlReader) -> Result<[i64; 2], Warning> {
        let mut pointer = self.default;
        let mut depth = 0;
        while let Some(event) = reader.next_event()? {
            let element = match event {
                XmlEvent::Start(element) => element,
                XmlEvent::End if depth == 0 => break,
                XmlEvent::End => {
                    depth -= 1;
                    continue;
                }
                XmlEvent::Text(_) => continue,
            };
            if element.local_name().as_ref() == "avLst" {
                depth += 1;
                continue;
            }
            let name = attribute(&element, "name");
            let formula = attribute(&element, "fmla").unwrap_or_default();
            let value = formula.strip_prefix("val ").and_then(|it| it.parse().ok());
            for (known, end) in self.names.iter().zip(&mut pointer) {
                if let (true, Some(value)) = (name.as_deref() == Some(known), value) {
                    *end = value;
                }
            }
            reader.skip_element()?;
        }
        Ok(pointer.map(|value| value.saturating_sub(self.center)))
    }
}

/// Goes by local names only, so that it also finds the text of equations.
pub(crate) fn read_text(reader: &mut XmlReader) -> Result<(String, Vec<TextRange>), Warning> {
    let (mut text, mut ranges) = (String::new(), Vec::<TextRange>::new());
    let mut depth = 0;
    let mut length = 0;
    // Depth of each open element with alternatives, and the length of the text before it.
    let mut alternatives: Vec<(usize, usize)> = Vec::new();
    let mut has_paragraph = false;
    let mut in_text = false;
    let mut struck = false;
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(element) => {
                match element.local_name().as_ref() {
                    "AlternateContent" => alternatives.push((depth, length)),
                    // The first version with text wins, as it does for shapes.
                    "Choice" | "Fallback"
                        if alternatives
                            .last()
                            .is_some_and(|&(_, before)| length > before) =>
                    {
                        reader.skip_element()?;
                        continue;
                    }
                    "p" if !has_paragraph => has_paragraph = true,
                    "p" | "br" => {
                        text.push('\n');
                        length += 1;
                    }
                    "r" | "fld" => struck = false,
                    "rPr" => {
                        let strike = attribute(&element, "strike");
                        struck = matches!(strike.as_deref(), Some("sngStrike" | "dblStrike"));
                    }
                    "t" => in_text = true,
                    _ => {}
                }
                depth += 1;
            }
            XmlEvent::End if depth == 0 => break,
            XmlEvent::End => {
                depth -= 1;
                in_text = false;
                alternatives.pop_if(|(opened, _)| *opened == depth);
            }
            XmlEvent::Text(piece) if in_text => {
                text += &piece;
                for (index, line) in piece.split('\n').enumerate() {
                    if index > 0 {
                        length += 1;
                    }
                    let start = length;
                    length += line.chars().count();
                    if struck && length > start {
                        match ranges.last_mut() {
                            Some([_, end]) if *end == start => *end = length,
                            _ => ranges.push([start, length]),
                        }
                    }
                }
            }
            XmlEvent::Text(_) => {}
        }
    }
    if text.chars().all(|character| character == '\n') {
        text.clear();
    }
    Ok((text, ranges))
}

/// ID of the relationship to the data. `reader` is inside the element around the link.
fn read_data_link(reader: &mut XmlReader, name: &str, id: &str) -> Result<Option<String>, Warning> {
    let mut link = None;
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(element) => {
                if link.is_none() && element.local_name().as_ref() == name {
                    link = prefixed_attribute(&element, id);
                }
                reader.skip_element()?;
            }
            XmlEvent::End => break,
            XmlEvent::Text(_) => {}
        }
    }
    Ok(link)
}

/// The rows of a table, and whether all of them were read. `reader` is inside the element around it.
fn read_table(reader: &mut XmlReader, left: &mut usize) -> Result<(Vec<Vec<Cell>>, bool), Warning> {
    let mut rows = Vec::new();
    let mut is_complete = true;
    let mut depth = 0;
    while let Some(event) = reader.next_event()? {
        let element = match event {
            XmlEvent::Start(element) => element,
            XmlEvent::End if depth == 0 => break,
            XmlEvent::End => {
                depth -= 1;
                continue;
            }
            XmlEvent::Text(_) => continue,
        };
        match element.local_name().as_ref() {
            "tbl" => depth += 1,
            "tr" if *left > 0 => {
                *left -= 1;
                rows.push(read_row(reader, left, &mut is_complete)?);
            }
            name => {
                is_complete &= name != "tr";
                reader.skip_element()?;
            }
        }
    }
    for (rows_below, row) in (1..).zip(rows.iter_mut().rev()) {
        for cell in row {
            cell.row_span = cell.row_span.min(rows_below);
        }
    }
    Ok((rows, is_complete))
}

fn read_row(
    reader: &mut XmlReader,
    left: &mut usize,
    is_complete: &mut bool,
) -> Result<Vec<Cell>, Warning> {
    let mut cells: Vec<(u32, Cell)> = Vec::new();
    let mut columns = 0_u32;
    while let Some(event) = reader.next_event()? {
        let element = match event {
            XmlEvent::Start(element) => element,
            XmlEvent::End => break,
            XmlEvent::Text(_) => continue,
        };
        if element.local_name().as_ref() != "tc" {
            reader.skip_element()?;
            continue;
        }
        let column = columns;
        columns = columns.saturating_add(1);
        // Another cell covers this one.
        if is_true(&element, "hMerge") || is_true(&element, "vMerge") {
            reader.skip_element()?;
            continue;
        }
        if *left == 0 {
            *is_complete = false;
            reader.skip_element()?;
            continue;
        }
        *left -= 1;
        let span = |name| {
            let span = attribute(&element, name).and_then(|span| span.parse().ok());
            span.unwrap_or(1).max(1)
        };
        let (row_span, col_span) = (span("rowSpan"), span("gridSpan"));
        let (text, struck) = read_cell_text(reader)?;
        let cell = Cell {
            text,
            struck,
            row_span,
            col_span,
        };
        cells.push((column, cell));
    }
    let cells = cells.into_iter().map(|(column, mut cell)| {
        cell.col_span = cell.col_span.min(columns - column);
        cell
    });
    Ok(cells.collect())
}

fn read_cell_text(reader: &mut XmlReader) -> Result<(String, Vec<TextRange>), Warning> {
    let mut found = Default::default();
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(element) if element.local_name().as_ref() == "txBody" => {
                found = read_text(reader)?;
            }
            XmlEvent::Start(_) => reader.skip_element()?,
            XmlEvent::End => break,
            XmlEvent::Text(_) => {}
        }
    }
    Ok(found)
}

/// ID of the relationship to the image. PowerPoint can store an SVG image without a copy in an older
/// format.
fn read_image(reader: &mut XmlReader) -> Result<Option<String>, Warning> {
    let id =
        |element: &BytesStart| prefixed_attribute(element, "embed").filter(|id| !id.is_empty());
    let (mut image, mut svg) = (None, None);
    let mut depth = 0;
    while let Some(event) = reader.next_event()? {
        match event {
            XmlEvent::Start(element) => {
                match element.local_name().as_ref() {
                    // An effect can lay another image over the picture.
                    "blipFill" => {
                        reader.skip_element()?;
                        continue;
                    }
                    "blip" => image = id(&element),
                    "svgBlip" => svg = id(&element),
                    _ => {}
                }
                depth += 1;
            }
            XmlEvent::End if depth == 0 => break,
            XmlEvent::End => depth -= 1,
            XmlEvent::Text(_) => {}
        }
    }
    Ok(image.or(svg))
}

/// `None` unless the element has both an offset and a size.
fn read_transform(
    reader: &mut XmlReader,
    element: &BytesStart,
) -> Result<Option<Transform>, Warning> {
    let (mut offset, mut size, mut child_offset, mut child_size) = (None, None, None, None);
    while let Some(event) = reader.next_event()? {
        let element = match event {
            XmlEvent::Start(element) => element,
            XmlEvent::End => break,
            XmlEvent::Text(_) => continue,
        };
        match element.local_name().as_ref() {
            "off" => offset = pair(&element, "x", "y"),
            "ext" => size = pair(&element, "cx", "cy"),
            "chOff" => child_offset = pair(&element, "x", "y"),
            "chExt" => child_size = pair(&element, "cx", "cy"),
            _ => {}
        }
        reader.skip_element()?;
    }
    let (Some(offset), Some(size)) = (offset, size) else {
        return Ok(None);
    };
    Ok(Some(Transform {
        offset,
        size,
        child: child_offset.zip(child_size),
        rotation: number(element, "rot").unwrap_or_default(),
        flip_horizontal: is_true(element, "flipH"),
        flip_vertical: is_true(element, "flipV"),
    }))
}

fn pair(element: &BytesStart, first: &str, second: &str) -> Option<[i64; 2]> {
    Some([number(element, first)?, number(element, second)?])
}

fn number(element: &BytesStart, name: &str) -> Option<i64> {
    attribute(element, name)?.parse().ok()
}

fn is_true(element: &BytesStart, name: &str) -> bool {
    matches!(attribute(element, name).as_deref(), Some("1" | "true"))
}

/// 0 and 1000 stand for no line or no fill.
fn has_style(element: &BytesStart) -> bool {
    attribute(element, "idx").is_some_and(|index| !matches!(&*index, "0" | "1000"))
}

fn has_arrowhead(element: &BytesStart) -> bool {
    attribute(element, "type").is_some_and(|kind| kind != "none")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_with(content: &str, limits: &Limits) -> Drawing {
        let xml = format!("<p:x><p:spTree>{content}</p:spTree><p:after/></p:x>");
        let mut reader = XmlReader::new("p.xml", &xml, limits);
        reader.next_event().unwrap();
        reader.next_event().unwrap();
        let drawing = Drawing::read(&mut reader, limits).unwrap();
        let next = reader.next_event().unwrap();
        assert!(
            matches!(&next, Some(XmlEvent::Start(start)) if start.name().as_ref() == "p:after"),
            "{next:?}"
        );
        drawing
    }

    fn read(content: &str) -> Vec<Shape> {
        let drawing = read_with(content, &Limits::default());
        assert_eq!(drawing.warnings, []);
        drawing.shapes
    }

    fn one(content: &str) -> Shape {
        let [shape] = read(content).try_into().unwrap();
        shape
    }

    fn sp(id: &str, rest: &str) -> String {
        format!("<p:sp><p:nvSpPr><p:cNvPr id='{id}' name='n{id}'/></p:nvSpPr>{rest}</p:sp>")
    }

    fn group(id: &str, content: &str) -> String {
        format!(
            "<p:grpSp><p:nvGrpSpPr><p:cNvPr id='{id}'/></p:nvGrpSpPr><p:grpSpPr/>{content}</p:grpSp>"
        )
    }

    fn text(paragraphs: &str) -> (String, Vec<TextRange>) {
        let shape = one(&sp(
            "1",
            &format!("<p:txBody><a:bodyPr/>{paragraphs}</p:txBody>"),
        ));
        (shape.text, shape.struck)
    }

    /// ID and position of the group of each shape.
    fn parents(shapes: &[Shape]) -> Vec<(&str, Option<usize>)> {
        shapes
            .iter()
            .map(|shape| (&*shape.id, shape.parent))
            .collect()
    }

    #[test]
    fn pointers_of_speech_bubbles() {
        let pointer = |preset: &str, settings: &str| {
            let shape = one(&format!(
                "<p:sp><p:spPr><a:prstGeom prst='{preset}'><a:avLst>{settings}</a:avLst></a:prstGeom>\
                 <a:solidFill/></p:spPr></p:sp>"
            ));
            assert_eq!(shape.geometry.as_deref(), Some(preset));
            assert_eq!(shape.fill, Some(Fill::Own));
            shape.pointer
        };
        let set = "<a:gd name='adj1' fmla='val 1'/><a:gd name='adj2' fmla='val -2'/>\
                   <a:gd name='adj3' fmla='val 3'/><a:gd name='adj4' fmla='val 4'/>\
                   <a:gd name='adj5' fmla='val 5'/><a:gd name='adj6' fmla='val 6'/>\
                   <a:gd name='adj7' fmla='val 7'/><a:gd name='adj8' fmla='val 8'/>";
        for preset in [
            "wedgeRectCallout",
            "wedgeRoundRectCallout",
            "wedgeEllipseCallout",
            "cloudCallout",
        ] {
            assert_eq!(pointer(preset, ""), Some([-20_833, 62_500]), "{preset}");
            assert_eq!(pointer(preset, set), Some([1, -2]), "{preset}");
        }
        // These count from the top left corner, and give y before x.
        for (lines, default, own) in [
            ("1", [-88_333, 62_500], [4, 3]),
            ("2", [-96_667, 62_500], [6, 5]),
            ("3", [-58_333, 62_963], [8, 7]),
        ] {
            for style in [
                "callout",
                "borderCallout",
                "accentCallout",
                "accentBorderCallout",
            ] {
                let preset = format!("{style}{lines}");
                assert_eq!(pointer(&preset, ""), Some(default), "{preset}");
                let own = own.map(|value| value - 50_000);
                assert_eq!(pointer(&preset, set), Some(own), "{preset}");
            }
        }
        for preset in [
            "rect",
            "rightArrow",
            "rightArrowCallout",
            "callout4",
            "callout",
        ] {
            assert_eq!(pointer(preset, set), None, "{preset}");
        }
        let broken = "<a:gd name='adj1' fmla='*/ w 1 2'/><a:gd fmla='val 9'/>\
                      <a:gd name='adj2' fmla='val 99999999999999999999'/>";
        assert_eq!(pointer("cloudCallout", broken), Some([-20_833, 62_500]));
        let lowest = "<a:gd name='adj4' fmla='val -9223372036854775808'/>";
        assert_eq!(pointer("callout1", lowest), Some([i64::MIN, 62_500]));
    }

    #[test]
    fn a_shape() {
        let shape = one(
            "<p:sp><p:nvSpPr><p:cNvPr id='14' name='箱 &amp; 1'><a:hlinkClick r:id=''/></p:cNvPr>\
             <p:cNvSpPr txBox='1'/><p:nvPr><p:ph type='body' idx='3'/></p:nvPr></p:nvSpPr>\
             <p:spPr><a:xfrm rot='-5400000' flipV='true'><a:off x='-1' y='2'/><a:ext cx='3' cy='4'/></a:xfrm>\
             <a:prstGeom prst='flowChartDecision'><a:avLst/></a:prstGeom></p:spPr>\
             <p:txBody><a:p><a:r><a:t>図</a:t></a:r></a:p></p:txBody></p:sp>",
        );
        let expected = Shape {
            id: "14".into(),
            name: "箱 & 1".into(),
            placeholder: Some(Placeholder {
                kind: "body".into(),
                index: "3".into(),
            }),
            transform: Some(Transform {
                offset: [-1, 2],
                size: [3, 4],
                rotation: -5_400_000,
                flip_vertical: true,
                ..Transform::default()
            }),
            geometry: Some("flowChartDecision".into()),
            text: "図".into(),
            ..Shape::default()
        };
        assert_eq!(shape, expected);
    }

    #[test]
    fn a_shape_that_says_nothing_about_itself() {
        assert_eq!(one("<p:sp/>"), Shape::default());
        let shape = one(
            "<p:sp><p:nvSpPr><p:nvPr><p:ph/></p:nvPr></p:nvSpPr><p:spPr><a:custGeom/></p:spPr></p:sp>",
        );
        let placeholder = Placeholder {
            kind: "obj".into(),
            index: "0".into(),
        };
        assert_eq!(
            shape,
            Shape {
                placeholder: Some(placeholder),
                ..Shape::default()
            }
        );
    }

    #[test]
    fn a_position_that_is_not_complete_or_not_a_number_is_none() {
        for xfrm in [
            "<a:xfrm/>",
            "<a:xfrm><a:off x='1' y='2'/></a:xfrm>",
            "<a:xfrm><a:off x='1'/><a:ext cx='3' cy='4'/></a:xfrm>",
            "<a:xfrm><a:off x='1' y='9223372036854775808'/><a:ext cx='3' cy='4'/></a:xfrm>",
        ] {
            assert_eq!(
                one(&sp("1", &format!("<p:spPr>{xfrm}</p:spPr>"))).transform,
                None,
                "{xfrm}"
            );
        }
    }

    #[test]
    fn a_connector() {
        let shape = one(
            "<p:cxnSp><p:nvCxnSpPr><p:cNvPr id='5' name='c'/><p:cNvCxnSpPr><a:stCxn id='14' idx='2'/>\
             <a:endCxn id='7' idx='0'/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr>\
             <p:spPr><a:prstGeom prst='line'/><a:ln><a:tailEnd type='triangle'/></a:ln></p:spPr></p:cxnSp>",
        );
        assert_eq!(shape.kind, ShapeKind::Connector);
        assert_eq!(shape.start.as_deref(), Some("14"));
        assert_eq!(shape.end.as_deref(), Some("7"));
        assert_eq!(shape.arrow, Arrow::Forward);
    }

    #[test]
    fn arrowheads() {
        for (ends, arrow) in [
            ("<a:headEnd type='oval'/>", Arrow::Backward),
            ("<a:tailEnd type='arrow'/>", Arrow::Forward),
            (
                "<a:headEnd type='arrow'/><a:tailEnd type='arrow'/>",
                Arrow::Both,
            ),
            (
                "<a:tailEnd type='arrow'/><a:headEnd type='arrow'/>",
                Arrow::Both,
            ),
            ("<a:headEnd type='none'/><a:tailEnd/>", Arrow::None),
            ("<a:solidFill/>", Arrow::None),
        ] {
            let shape = one(&sp("1", &format!("<p:spPr><a:ln>{ends}</a:ln></p:spPr>")));
            assert_eq!(shape.arrow, arrow, "{ends}");
        }
    }

    #[test]
    fn fill_and_border() {
        let style = |line, fill| {
            format!("<p:style><a:lnRef idx='{line}'/><a:fillRef idx='{fill}'/></p:style>")
        };
        for (properties, style, fill, border) in [
            ("", String::new(), None, None),
            ("<a:ln/>", String::new(), None, None),
            ("<a:solidFill/>", String::new(), Some(Fill::Own), None),
            (
                "<a:gradFill/><a:ln><a:gradFill/></a:ln>",
                String::new(),
                Some(Fill::Own),
                Some(true),
            ),
            ("<a:blipFill/>", String::new(), Some(Fill::Own), None),
            (
                "<a:pattFill/><a:ln><a:pattFill/></a:ln>",
                String::new(),
                Some(Fill::Own),
                Some(true),
            ),
            ("<a:grpFill/>", String::new(), Some(Fill::Group), None),
            (
                "<a:noFill/><a:ln><a:solidFill/></a:ln>",
                String::new(),
                Some(Fill::None),
                Some(true),
            ),
            ("<a:ln><a:noFill/></a:ln>", String::new(), None, Some(false)),
            (
                "<a:extLst><a:ext><x:hiddenFill><a:solidFill/></x:hiddenFill></a:ext></a:extLst>",
                String::new(),
                None,
                None,
            ),
            ("", style(2, 1), Some(Fill::Own), Some(true)),
            ("", style(0, 0), Some(Fill::None), Some(false)),
            ("", style(0, 1000), Some(Fill::None), Some(false)),
            (
                "<a:noFill/><a:ln><a:noFill/></a:ln>",
                style(1, 1),
                Some(Fill::None),
                Some(false),
            ),
            (
                "<a:solidFill/><a:ln><a:solidFill/></a:ln>",
                style(0, 0),
                Some(Fill::Own),
                Some(true),
            ),
        ] {
            let shape = one(&sp("1", &format!("<p:spPr>{properties}</p:spPr>{style}")));
            assert_eq!(
                (shape.fill, shape.border),
                (fill, border),
                "{properties} {style}"
            );
        }
        let group = one("<p:grpSp><p:grpSpPr><a:solidFill/></p:grpSpPr></p:grpSp>");
        assert_eq!(group.fill, Some(Fill::Own));
        let object = one(
            "<p:graphicFrame><a:graphic><a:graphicData uri='x/ole'/></a:graphic></p:graphicFrame>",
        );
        assert_eq!(object.fill, Some(Fill::Own));
    }

    #[test]
    fn a_chart_has_a_link_to_its_data() {
        let frame = |content: &str| {
            one(&format!(
                "<p:graphicFrame><a:graphic><a:graphicData uri='x/chart'>{content}</a:graphicData>\
                 </a:graphic></p:graphicFrame>"
            ))
        };
        let chart = frame("<c:chart id='no' r:id='rId3'/><c:chart r:id='rId4'/>");
        assert_eq!(
            (chart.kind, chart.data.as_deref()),
            (ShapeKind::Chart, Some("rId3"))
        );
        assert_eq!(
            frame("<x:other><c:chart r:id='rId3'/></x:other>").data,
            None
        );
        let shape = one(&sp("1", "<p:spPr><c:chart r:id='rId3'/></p:spPr>"));
        assert_eq!(shape.data, None);
    }

    #[test]
    fn pictures_and_frames() {
        assert_eq!(
            one("<p:pic><p:nvPicPr><p:cNvPr id='1'/></p:nvPicPr><p:blipFill/></p:pic>").kind,
            ShapeKind::Picture
        );
        for (uri, kind) in [
            (
                "http://schemas.openxmlformats.org/drawingml/2006/table",
                ShapeKind::Table,
            ),
            (
                "http://purl.oclc.org/ooxml/drawingml/table",
                ShapeKind::Table,
            ),
            (
                "http://schemas.openxmlformats.org/drawingml/2006/chart",
                ShapeKind::Chart,
            ),
            (
                "http://schemas.microsoft.com/office/drawing/2014/chartex",
                ShapeKind::Chart,
            ),
            (
                "http://schemas.openxmlformats.org/drawingml/2006/diagram",
                ShapeKind::SmartArt,
            ),
            (
                "http://schemas.openxmlformats.org/presentationml/2006/ole",
                ShapeKind::Shape,
            ),
        ] {
            // An embedded object holds a preview picture with an ID and a position of its own.
            let shape = one(&format!(
                "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id='9'/></p:nvGraphicFramePr>\
                 <p:xfrm><a:off x='1' y='2'/><a:ext cx='3' cy='4'/></p:xfrm>\
                 <a:graphic><a:graphicData uri='{uri}'><p:pic><p:nvPicPr><p:cNvPr id='0'/></p:nvPicPr>\
                 <p:spPr><a:xfrm><a:off x='5' y='5'/><a:ext cx='5' cy='5'/></a:xfrm></p:spPr></p:pic>\
                 <a:txBody><a:p><a:r><a:t>cell</a:t></a:r></a:p></a:txBody></a:graphicData></a:graphic></p:graphicFrame>"
            ));
            assert_eq!(
                (shape.kind, &*shape.id, &*shape.text),
                (kind, "9", ""),
                "{uri}"
            );
            assert_eq!(shape.transform.unwrap().offset, [1, 2]);
        }
    }

    fn table_with(content: &str, limits: &Limits) -> Drawing {
        let content = format!(
            "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id='9'/></p:nvGraphicFramePr><a:graphic>\
             <a:graphicData uri='x/table'><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w='1'/></a:tblGrid>{content}</a:tbl>\
             </a:graphicData></a:graphic></p:graphicFrame>"
        );
        read_with(&(content + &sp("10", "")), limits)
    }

    fn tc(attributes: &str, text: &str) -> String {
        format!(
            "<a:tc {attributes}><a:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></a:txBody><a:tcPr><a:solidFill/></a:tcPr></a:tc>"
        )
    }

    fn tr(cells: &[String]) -> String {
        format!("<a:tr h='1'>{}<a:extLst/></a:tr>", cells.concat())
    }

    /// Text, row span and column span.
    fn cells(drawing: &Drawing) -> Vec<Vec<(&str, u32, u32)>> {
        let rows = drawing.shapes[0].rows.as_ref().unwrap().iter();
        rows.map(|row| {
            row.iter()
                .map(|cell| (&*cell.text, cell.row_span, cell.col_span))
                .collect()
        })
        .collect()
    }

    #[test]
    fn a_table_with_merged_cells() {
        let content = tr(&[
            tc("rowSpan='2'", "a"),
            tc("gridSpan='2'", "b"),
            tc("hMerge='1'", "x"),
        ]) + &tr(&[tc("vMerge='true'", "x"), tc("", "c"), tc("hMerge='0'", "d")])
            + &tr(&[tc("", "e"), tc("rowSpan='1' gridSpan='1'", "f"), tc("", "")]);
        let drawing = table_with(&content, &Limits::default());
        assert_eq!(drawing.warnings, []);
        assert_eq!(
            cells(&drawing),
            [
                vec![("a", 2, 1), ("b", 1, 2)],
                vec![("c", 1, 1), ("d", 1, 1)],
                vec![("e", 1, 1), ("f", 1, 1), ("", 1, 1)],
            ]
        );
        assert_eq!(
            (drawing.shapes[0].kind, &*drawing.shapes[0].text),
            (ShapeKind::Table, "")
        );
        assert_eq!(drawing.shapes[1].rows, None);
    }

    #[test]
    fn a_cell_spans_no_more_than_the_table_has() {
        let content = tr(&[
            tc("", "a"),
            tc("gridSpan='4294967295' rowSpan='99'", "b"),
            tc("hMerge='1'", ""),
        ]) + &tr(&[
            tc("gridSpan='0' rowSpan='0'", "c"),
            tc("gridSpan='-1' rowSpan='x'", "d"),
            tc("gridSpan='9'", "e"),
        ]);
        let drawing = table_with(&content, &Limits::default());
        assert_eq!(
            cells(&drawing),
            [
                vec![("a", 1, 1), ("b", 2, 2)],
                vec![("c", 1, 1), ("d", 1, 1), ("e", 1, 1)]
            ]
        );
    }

    #[test]
    fn the_text_of_a_cell() {
        let cell = "<a:tc><a:txBody><a:p><a:r><a:rPr strike='sngStrike'/><a:t>旧</a:t></a:r><a:r><a:t>新</a:t></a:r></a:p>\
                    <a:p><a:r><a:t>b</a:t></a:r></a:p></a:txBody></a:tc><a:tc/>";
        let drawing = table_with(&tr(&[cell.into()]), &Limits::default());
        let cell = |text: &str, struck| Cell {
            text: text.into(),
            struck,
            row_span: 1,
            col_span: 1,
        };
        let expected = vec![vec![cell("旧新\nb", vec![[0, 1]]), cell("", vec![])]];
        assert_eq!(drawing.shapes[0].rows, Some(expected));
        assert_eq!(
            table_with("", &Limits::default()).shapes[0].rows,
            Some(vec![])
        );
    }

    #[test]
    fn rows_and_cells_count_as_shapes() {
        let row = || tr(&[tc("", "a"), tc("", "b")]);
        let content = row() + &row();
        for (shapes, sizes, is_complete) in [
            (8, vec![2, 2], true),
            (7, vec![2, 2], false),
            (6, vec![2, 1], false),
            (5, vec![2, 0], false),
            (4, vec![2], false),
            (1, vec![], false),
        ] {
            let limits = Limits {
                shapes,
                ..Limits::default()
            };
            let drawing = table_with(&content, &limits);
            let found: Vec<_> = cells(&drawing).iter().map(Vec::len).collect();
            assert_eq!(found, sizes, "{shapes}");
            assert_eq!(drawing.size(), shapes);
            assert_eq!(drawing.shapes.len(), if is_complete { 2 } else { 1 });
            assert_eq!(drawing.warnings.len(), usize::from(!is_complete));
            assert!(
                drawing
                    .warnings
                    .iter()
                    .all(|it| it.code == WarningCode::TooManyShapes)
            );
        }
    }

    #[test]
    fn a_cut_off_table_warns_without_another_shape() {
        let row = tr(&[tc("", "a"), tc("", "b")]);
        let xml = |rows: &str| {
            format!(
                "<p:graphicFrame><a:graphic><a:graphicData uri='x/table'><a:tbl>{rows}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"
            )
        };
        for (shapes, expected) in [(7, 0), (6, 1), (4, 1), (3, 1)] {
            let limits = Limits {
                shapes,
                ..Limits::default()
            };
            let drawing = read_with(&xml(&row.repeat(2)), &limits);
            assert_eq!(drawing.warnings.len(), expected, "{shapes}");
        }
    }

    #[test]
    fn the_image_of_a_picture() {
        let svg = "<a:extLst><a:ext uri='other'><x:y r:embed='rId8'/></a:ext><a:ext uri='u'><asvg:svgBlip r:embed='rId9'/></a:ext></a:extLst>";
        for (blip, expected) in [
            ("<a:blip r:embed='rId1'/>".to_owned(), Some("rId1")),
            (
                format!("<a:blip r:embed='rId1'>{svg}</a:blip>"),
                Some("rId1"),
            ),
            (format!("<a:blip r:embed=''>{svg}</a:blip>"), Some("rId9")),
            (format!("<a:blip>{svg}</a:blip>"), Some("rId9")),
            ("<a:blip r:link='rId1'/>".to_owned(), None),
            ("<a:blip r:embed=''/>".to_owned(), None),
            ("<a:stretch/>".to_owned(), None),
        ] {
            let shape = one(&format!(
                "<p:pic><p:nvPicPr><p:cNvPr id='1'/></p:nvPicPr><p:blipFill>{blip}<a:srcRect/></p:blipFill>\
                 <p:spPr><a:prstGeom prst='rect'/><a:blipFill><a:blip r:embed='rId7'/></a:blipFill></p:spPr></p:pic>"
            ));
            assert_eq!(shape.image.as_deref(), expected.or(Some("rId7")), "{blip}");
            assert_eq!(shape.geometry.as_deref(), Some("rect"));
        }
        let filled = one(&sp(
            "1",
            "<p:spPr><a:blipFill><a:blip r:embed='rId1'/></a:blipFill></p:spPr>",
        ));
        assert_eq!(filled.image, None);
    }

    #[test]
    fn an_image_laid_over_a_picture_is_not_its_image() {
        let svg = |id: &str| {
            format!("<a:extLst><a:ext uri='u'><asvg:svgBlip r:embed='{id}'/></a:ext></a:extLst>")
        };
        for (own, extension, overlay, expected) in [
            (
                "r:embed='rId1'",
                String::new(),
                "r:embed='rId2'",
                Some("rId1"),
            ),
            (
                "r:embed='rId1'",
                String::new(),
                "r:link='rId2'",
                Some("rId1"),
            ),
            ("r:link='rId1'", String::new(), "r:embed='rId2'", None),
            ("", svg("rId3"), "r:embed='rId2'", Some("rId3")),
        ] {
            let overlay_svg = svg("rId4");
            let shape = one(&format!(
                "<p:pic><p:blipFill><a:blip {own}><a:fillOverlay><a:blipFill><a:blip {overlay}>{overlay_svg}</a:blip></a:blipFill></a:fillOverlay>\
                 {extension}</a:blip></p:blipFill></p:pic>"
            ));
            assert_eq!(shape.image.as_deref(), expected, "{own} {overlay}");
        }
    }

    #[test]
    fn only_a_frame_can_be_a_table() {
        let graphic = "<a:graphic><a:graphicData uri='x/table'/></a:graphic>";
        let group = one(&format!(
            "<p:grpSp><p:grpSpPr>{graphic}</p:grpSpPr></p:grpSp>"
        ));
        assert_eq!((group.kind, group.rows), (ShapeKind::Group, None));
        assert_eq!(
            one(&format!("<p:pic>{graphic}</p:pic>")).kind,
            ShapeKind::Picture
        );
    }

    #[test]
    fn groups() {
        let shapes = read(
            &(sp("1", "")
                + &group(
                    "2",
                    &(sp("3", "") + &group("4", &sp("5", "")) + &sp("6", "")),
                )
                + &sp("7", "")),
        );
        assert_eq!(
            parents(&shapes),
            [
                ("1", None),
                ("2", None),
                ("3", Some(1)),
                ("4", Some(1)),
                ("5", Some(3)),
                ("6", Some(1)),
                ("7", None)
            ]
        );
        let kinds: Vec<_> = shapes
            .iter()
            .filter(|shape| shape.kind == ShapeKind::Group)
            .map(|shape| &*shape.id)
            .collect();
        assert_eq!(kinds, ["2", "4"]);
    }

    #[test]
    fn the_coordinates_of_a_group() {
        let shape = one(
            "<p:nvGrpSpPr><p:cNvPr id='1'/></p:nvGrpSpPr><p:grpSpPr><a:xfrm/></p:grpSpPr>\
             <p:grpSp><p:nvGrpSpPr><p:cNvPr id='2'/></p:nvGrpSpPr><p:grpSpPr><a:xfrm flipH='1'><a:off x='1' y='2'/>\
             <a:ext cx='3' cy='4'/><a:chOff x='5' y='6'/><a:chExt cx='7' cy='8'/></a:xfrm></p:grpSpPr></p:grpSp>",
        );
        assert_eq!(shape.id, "2");
        let transform = Transform {
            offset: [1, 2],
            size: [3, 4],
            child: Some(([5, 6], [7, 8])),
            flip_horizontal: true,
            ..Transform::default()
        };
        assert_eq!(shape.transform, Some(transform));
    }

    #[test]
    fn groups_nested_too_deep_are_skipped() {
        let limits = Limits {
            group_depth: 2,
            ..Limits::default()
        };
        let deep = |id: &str| group(id, &sp("x", ""));
        let content = group(
            "1",
            &(group("2", &(deep("a") + &sp("3", "") + &deep("b"))) + &sp("4", "")),
        );
        let drawing = read_with(&content, &limits);
        assert_eq!(
            parents(&drawing.shapes),
            [("1", None), ("2", Some(0)), ("3", Some(1)), ("4", Some(0))]
        );
        let [warning] = &*drawing.warnings else {
            panic!("{:?}", drawing.warnings);
        };
        assert_eq!(warning.code, WarningCode::GroupTooDeep);
        assert_eq!(warning.part.as_deref(), Some("p.xml"));
    }

    #[test]
    fn only_the_first_shapes_are_read_when_there_are_too_many() {
        let limits = Limits {
            shapes: 3,
            group_depth: 1,
            ..Limits::default()
        };
        let start = sp("1", "") + &group("2", &(group("deep", "") + &sp("3", "")));
        let drawing = read_with(&start, &limits);
        assert_eq!(drawing.shapes.len(), 3);
        assert_eq!(drawing.warnings.len(), 1);

        let drawing = read_with(
            &(start + &sp("4", "") + &group("5", "") + &sp("6", "")),
            &limits,
        );
        assert_eq!(
            parents(&drawing.shapes),
            [("1", None), ("2", None), ("3", Some(1))]
        );
        let codes: Vec<_> = drawing
            .warnings
            .iter()
            .map(|warning| warning.code)
            .collect();
        assert_eq!(
            codes,
            [WarningCode::GroupTooDeep, WarningCode::TooManyShapes]
        );
    }

    #[test]
    fn default_group_depth() {
        let nested =
            |depth: usize| (0..depth).fold(String::new(), |content, _| group("1", &content));
        assert_eq!(read(&nested(64)).len(), 64);
        let drawing = read_with(&nested(65), &Limits::default());
        assert_eq!((drawing.shapes.len(), drawing.warnings.len()), (64, 1));
    }

    #[test]
    fn reads_one_of_several_alternatives() {
        let alternatives = |choice: &str, fallback: &str| {
            format!(
                "<mc:AlternateContent><mc:Choice Requires='z'>{choice}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"
            )
        };
        let (a, b) = (sp("a", ""), sp("b", ""));
        let ink = "<p:contentPart r:id='rId1'/>";
        let content = alternatives(&a, &b)
            + &alternatives(ink, &b)
            + &group("g", &alternatives(&group("h", &a), &b));
        assert_eq!(
            parents(&read(&content)),
            [
                ("a", None),
                ("b", None),
                ("g", None),
                ("h", Some(2)),
                ("a", Some(3))
            ]
        );
    }

    #[test]
    fn paragraphs_and_line_breaks() {
        let content = "<a:p><a:pPr/><a:r><a:rPr/><a:t>P&amp;</a:t></a:r><a:r><a:t>L</a:t></a:r><a:br/><a:fld><a:t>2</a:t></a:fld></a:p>\n\
                       <a:p><a:endParaRPr/></a:p><a:p><a:r><a:t> x </a:t></a:r></a:p>";
        assert_eq!(text(content), ("P&L\n2\n\n x ".into(), vec![]));
    }

    #[test]
    fn a_text_of_only_line_breaks_is_empty() {
        assert_eq!(text("<a:p/><a:p><a:br/></a:p>"), (String::new(), vec![]));
        assert_eq!(text("<a:p/><a:p><a:r><a:t> </a:t></a:r></a:p>").0, "\n ");
    }

    #[test]
    fn text_of_an_equation() {
        let run = |text: &str| format!("<m:r><m:rPr/><a:rPr/><m:t>{text}</m:t></m:r>");
        let content = format!(
            "<a:p><mc:AlternateContent><mc:Choice><a14:m><m:oMath>{}{}</m:oMath></a14:m></mc:Choice>\
             <mc:Fallback><a:r><a:t>no</a:t></a:r></mc:Fallback></mc:AlternateContent></a:p>",
            run("a="),
            run("b")
        );
        assert_eq!(text(&content).0, "a=b");
    }

    #[test]
    fn struck_ranges_count_code_points() {
        let run = |strike: &str, text: &str| {
            format!("<a:r><a:rPr strike='{strike}'/><a:t>{text}</a:t></a:r>")
        };
        let line = run("noStrike", "旧𠮷")
            + &run("sngStrike", "システム")
            + &run("dblStrike", "A")
            + "<a:r><a:t>新</a:t></a:r>";
        assert_eq!(
            text(&format!("<a:p>{line}</a:p>")),
            ("旧𠮷システムA新".into(), vec![[2, 7]])
        );

        let struck = run("sngStrike", "ab");
        let broken = format!(
            "<a:p>{struck}<a:br><a:rPr strike='sngStrike'/></a:br>{struck}</a:p><a:p>{struck}</a:p>"
        );
        assert_eq!(
            text(&broken),
            ("ab\nab\nab".into(), vec![[0, 2], [3, 5], [6, 8]])
        );
        assert_eq!(
            text(&format!("<a:p>{}</a:p>", run("sngStrike", ""))),
            (String::new(), vec![])
        );
    }

    #[test]
    fn struck_ranges_stop_at_a_line_break_inside_a_run() {
        for line_break in ["\n", "&#10;"] {
            let content = format!(
                "<a:p><a:r><a:rPr strike='sngStrike'/><a:t>{line_break}ab{line_break}{line_break}図d{line_break}</a:t></a:r></a:p>"
            );
            assert_eq!(
                text(&content),
                ("\nab\n\n図d\n".into(), vec![[1, 3], [5, 7]])
            );
        }
    }

    #[test]
    fn reads_one_of_several_alternatives_in_a_text() {
        let run = |text: &str| format!("<a:r><a:t>{text}</a:t></a:r>");
        let alternatives = |choices: &[&str], fallback: &str| {
            let choices: String = choices
                .iter()
                .map(|choice| format!("<mc:Choice>{choice}</mc:Choice>"))
                .collect();
            format!(
                "<mc:AlternateContent>{choices}<mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"
            )
        };
        let (a, b, c) = (run("a"), run("b"), run("c"));
        for (content, expected) in [
            (alternatives(&[&a, &b], &c), "a"),
            (alternatives(&["<x:y/>", &b], &c), "b"),
            (alternatives(&["<x:y/>"], &c), "c"),
            (alternatives(&[&alternatives(&[&a], &b)], &c), "a"),
            (alternatives(&[&alternatives(&["<x:y/>"], "")], &c), "c"),
            (
                alternatives(&[&a], &b) + &alternatives(&["<x:y/>"], &c) + &b,
                "acb",
            ),
            (
                alternatives(&[&(run("a") + &alternatives(&["<x:y/>"], ""))], &c),
                "a",
            ),
        ] {
            assert_eq!(
                text(&format!("<a:p>{content}</a:p>")).0,
                expected,
                "{content}"
            );
        }
    }

    #[test]
    fn only_the_first_text_of_a_shape_counts() {
        let body = |text: &str| {
            format!(
                "<p:txBody><a:p><a:r><a:rPr strike='sngStrike'/><a:t>{text}</a:t></a:r></a:p></p:txBody>"
            )
        };
        let shape = one(&sp("1", &(body("") + &body("ab") + &body("cde"))));
        assert_eq!((&*shape.text, shape.struck), ("ab", vec![[0, 2]]));
    }

    #[test]
    fn a_broken_drawing_is_an_error() {
        let mut reader = XmlReader::new("p.xml", "<a><p:sp><p:spPr>", &Limits::default());
        reader.next_event().unwrap();
        let warning = Drawing::read(&mut reader, &Limits::default()).unwrap_err();
        assert_eq!(warning.code, WarningCode::XmlMalformed);
    }
}
