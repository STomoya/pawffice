use std::collections::{BTreeMap, BTreeSet};

use quick_xml::events::BytesStart;

use crate::drawing::read_text;
use crate::{
    Arrow, Drawing, Edge, EdgeKind, EdgeOrigin, End, EndVia, Label, LabelVia, Node, NodeKind,
    Position, Shape, TextRange, Warning, XmlEvent, XmlReader, attribute,
};

/// The texts of a SmartArt graphic as a tree, and which shapes of its drawing show what.
#[derive(Debug, Default)]
pub struct SmartArt {
    /// Name of the layout, such as `radial1`.
    pub layout: Option<String>,
    /// ID of the relationship from the page to the drawing.
    pub drawing: Option<String>,
    points: Vec<Point>,
    links: Vec<Link>,
}

#[derive(Debug, Default)]
struct Point {
    id: String,
    kind: PointKind,
    text: String,
    struck: Vec<TextRange>,
    /// Only for the point of a shape: ID of the point that the shape belongs to.
    owner: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum PointKind {
    /// The root of the tree.
    Document,
    Text,
    /// A shape, or the transition to a child or to the next sibling.
    #[default]
    Other,
}

#[derive(Debug)]
struct Link {
    /// From a point to a shape that shows it, instead of from a parent to a child.
    is_shown_by: bool,
    from: String,
    to: String,
    order: i64,
    to_child: Option<String>,
    to_next: Option<String>,
}

/// The texts in reading order, by their positions in `SmartArt::points`.
#[derive(Default)]
struct Tree {
    texts: Vec<usize>,
    /// Always before the text itself.
    parents: BTreeMap<usize, usize>,
    children: BTreeMap<usize, Vec<usize>>,
}

impl SmartArt {
    /// Reads the content of the element that `reader` has just entered, up to its end. `left` is how
    /// many points and links may still be read. Also returns whether all of them were read.
    pub fn read(reader: &mut XmlReader, left: &mut usize) -> Result<(Self, bool), Warning> {
        let mut smartart = Self::default();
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
                "ptLst" | "cxnLst" | "extLst" | "ext" => {
                    depth += 1;
                    continue;
                }
                "pt" | "cxn" if *left == 0 => is_complete = false,
                "pt" => {
                    *left -= 1;
                    smartart.read_point(reader, &element)?;
                    continue;
                }
                "cxn" => {
                    *left -= 1;
                    smartart.links.extend(Link::of(&element));
                }
                "dataModelExt" => smartart.drawing = attribute(&element, "relId"),
                _ => {}
            }
            reader.skip_element()?;
        }
        Ok((smartart, is_complete))
    }

    fn read_point(&mut self, reader: &mut XmlReader, element: &BytesStart) -> Result<(), Warning> {
        let mut point = Point {
            id: attribute(element, "modelId").unwrap_or_default(),
            kind: match attribute(element, "type").as_deref() {
                None | Some("node" | "asst") => PointKind::Text,
                Some("doc") => PointKind::Document,
                _ => PointKind::Other,
            },
            ..Point::default()
        };
        while let Some(event) = reader.next_event()? {
            let element = match event {
                XmlEvent::Start(element) => element,
                XmlEvent::End => break,
                XmlEvent::Text(_) => continue,
            };
            match element.local_name().as_ref() {
                "prSet" => {
                    point.owner = attribute(&element, "presAssocID");
                    if point.kind == PointKind::Document {
                        self.layout = attribute(&element, "loTypeId").and_then(layout_name);
                    }
                }
                "t" => {
                    (point.text, point.struck) = read_text(reader)?;
                    continue;
                }
                _ => {}
            }
            reader.skip_element()?;
        }
        self.points.push(point);
        Ok(())
    }

    /// The texts as nodes, and the drawn lines between them as edges. `id` is the output ID of the
    /// graphic, `index` its position in `page` and `drawing` has its shapes.
    pub fn connect(
        &self,
        id: &str,
        index: usize,
        page: &Drawing,
        drawing: &Drawing,
    ) -> (Vec<Node>, Vec<Edge>) {
        let mut points = BTreeMap::new();
        for (index, point) in self.points.iter().enumerate() {
            points.entry(&*point.id).or_insert(index);
        }
        let tree = self.tree(&points);
        let ids: BTreeMap<usize, String> = (1..)
            .zip(&tree.texts)
            .map(|(number, &text)| (text, format!("{id}/t{number}")))
            .collect();

        let mut shapes = BTreeMap::new();
        for shape in &drawing.shapes {
            if let Some(model_id) = &shape.model_id {
                shapes.entry(&**model_id).or_insert(shape);
            }
        }
        let mut shown_by: BTreeMap<&str, &Shape> = BTreeMap::new();
        for link in self.links.iter().filter(|link| link.is_shown_by) {
            if let Some(shape) = shapes.get(&*link.to) {
                shown_by.entry(&link.from).or_insert(shape);
            }
        }
        let whole = page.shapes.get(index).and_then(|it| page.position(it));
        let position = |shape: Option<&&Shape>| -> Position {
            let own = || {
                whole?;
                let frame = drawing.frame(shape?)?;
                Some(page.in_groups(frame, Some(index)).position())
            };
            own().or(whole).unwrap_or_default()
        };

        let mut nodes = Vec::new();
        let mut centers = BTreeMap::new();
        for (&text, text_id) in tree.texts.iter().filter_map(|text| ids.get_key_value(text)) {
            let Some(point) = self.points.get(text) else {
                continue;
            };
            let shape = shown_by.get(&*point.id);
            let Position { bbox, rotation } = position(shape);
            let [x, y, width, height] = bbox;
            let center = [x.saturating_add(width / 2), y.saturating_add(height / 2)];
            centers.insert(text, center);
            let parent = tree.parents.get(&text).and_then(|parent| ids.get(parent));
            nodes.push(Node {
                id: text_id.clone(),
                kind: NodeKind::Shape,
                geometry: shape.and_then(|shape| shape.geometry.clone()),
                text: point.text.clone(),
                struck: point.struck.clone(),
                parent: Some(parent.map_or(id, |parent| parent).to_owned()),
                bbox,
                rotation,
                label: None,
                rows: None,
                image_hash: None,
                chart: None,
            });
        }

        let transitions = self.transitions(&points, &tree);
        let mut drawn = BTreeSet::new();
        let mut edges = Vec::new();
        let end = |text: &usize| {
            Some(End {
                node: Some(ids.get(text)?.clone()),
                via: EndVia::Attached,
                point: *centers.get(text)?,
                candidates: Vec::new(),
            })
        };
        for shape in &drawing.shapes {
            let transition = || {
                let shape_point = self.points.get(*points.get(shape.model_id.as_deref()?)?)?;
                let transition = shape_point.owner.as_deref()?;
                let [from, to] = transitions.get(transition)?;
                Some((transition, end(from)?, end(to)?))
            };
            let (Some(arrow), true) = (arrow(shape), drawing.is_visible(shape)) else {
                continue;
            };
            let Some((transition, from, to)) = transition() else {
                continue;
            };
            if !drawn.insert(transition) {
                continue;
            }
            let point = points.get(transition).and_then(|&it| self.points.get(it));
            let text = point.map(|point| &point.text);
            edges.push(Edge {
                id: format!("{id}/e{}", drawn.len()),
                kind: EdgeKind::Connects,
                origin: EdgeOrigin::SmartArt,
                arrow,
                label: text
                    .filter(|text| !text.trim().is_empty())
                    .map(|text| Label {
                        text: text.clone(),
                        node: id.to_owned(),
                        via: LabelVia::Own,
                    }),
                from,
                to,
            });
        }
        (nodes, edges)
    }

    fn tree(&self, points: &BTreeMap<&str, usize>) -> Tree {
        let kind = |index: usize| self.points.get(index).map(|point| point.kind);
        let mut tree = Tree::default();
        let mut parents = BTreeMap::new();
        let mut links: Vec<_> = self.links.iter().filter(|link| !link.is_shown_by).collect();
        links.sort_by_key(|link| link.order);
        for link in links {
            let (Some(&from), Some(&to)) = (points.get(&*link.from), points.get(&*link.to)) else {
                continue;
            };
            if kind(to) == Some(PointKind::Text) && !parents.contains_key(&to) {
                parents.insert(to, from);
                tree.children.entry(from).or_default().push(to);
            }
        }
        let all = |wanted| (0..self.points.len()).filter(move |&index| kind(index) == Some(wanted));
        let mut seen = BTreeSet::new();
        // Texts that hang on nothing come last.
        for start in all(PointKind::Document).chain(all(PointKind::Text)) {
            let mut open = vec![start];
            while let Some(index) = open.pop() {
                if !seen.insert(index) {
                    continue;
                }
                if kind(index) == Some(PointKind::Text) {
                    tree.texts.push(index);
                    // In a damaged file, a text can be above itself.
                    let is_before = |parent: &&usize| **parent != index && seen.contains(parent);
                    if let Some(&parent) = parents.get(&index).filter(is_before) {
                        tree.parents.insert(index, parent);
                    }
                }
                open.extend(tree.children.get(&index).into_iter().flatten().rev());
            }
        }
        tree
    }

    /// The two texts that each transition is between.
    fn transitions(
        &self,
        points: &BTreeMap<&str, usize>,
        tree: &Tree,
    ) -> BTreeMap<&str, [usize; 2]> {
        let mut next = BTreeMap::new();
        for siblings in tree.children.values() {
            // In a cycle, the last one leads back to the first.
            let after = siblings.iter().skip(1).chain(siblings.first());
            next.extend(siblings.iter().copied().zip(after.copied()));
        }
        let mut transitions = BTreeMap::new();
        for link in self.links.iter().filter(|link| !link.is_shown_by) {
            let (Some(&from), Some(&to)) = (points.get(&*link.from), points.get(&*link.to)) else {
                continue;
            };
            if let Some(transition) = &link.to_child {
                transitions.entry(&**transition).or_insert([from, to]);
            }
            if let (Some(transition), Some(&next)) = (&link.to_next, next.get(&to))
                && next != to
            {
                transitions.entry(&**transition).or_insert([to, next]);
            }
        }
        transitions
    }
}

impl Link {
    /// `None` for a kind of link that says nothing about the texts.
    fn of(element: &BytesStart) -> Option<Self> {
        let is_shown_by = match attribute(element, "type").as_deref() {
            None | Some("parOf") => false,
            Some("presOf") => true,
            _ => return None,
        };
        let order = attribute(element, "srcOrd").and_then(|order| order.parse().ok());
        Some(Self {
            is_shown_by,
            from: attribute(element, "srcId")?,
            to: attribute(element, "destId")?,
            order: order.unwrap_or_default(),
            to_child: attribute(element, "parTransId"),
            to_next: attribute(element, "sibTransId"),
        })
    }
}

/// Such as `radial1` from `urn:microsoft.com/office/officeart/2005/8/layout/radial1#2`.
fn layout_name(id: String) -> Option<String> {
    let name = id.rsplit('/').next()?.split('#').next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// `None` when the shape does not look like a connection, such as a plus sign between two texts.
fn arrow(shape: &Shape) -> Option<Arrow> {
    match shape.geometry.as_deref() {
        // Lines have a geometry of their own.
        None | Some("line" | "arc" | "blockArc") => Some(shape.arrow),
        Some("leftRightArrow" | "upDownArrow" | "leftRightCircularArrow") => Some(Arrow::Both),
        Some("triangle" | "flowChartExtract" | "flowChartMerge" | "chevron") => {
            Some(Arrow::Forward)
        }
        Some(name) if name.contains("Arrow") => Some(Arrow::Forward),
        Some(name) if name.contains("Connector") && !name.starts_with("flowChart") => {
            Some(shape.arrow)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, ShapeKind, Transform};

    fn read(xml: &str, left: &mut usize) -> (SmartArt, bool) {
        let mut reader = XmlReader::new("p.xml", xml, &Limits::default());
        reader.next_event().unwrap();
        SmartArt::read(&mut reader, left).unwrap()
    }

    /// Texts by ID, and links as `parent child`. The shape of text `a` is `Sa`, the one from a parent
    /// to `a` is `Pa` and the one from `a` to the next is `Na`.
    fn model(texts: &[&str], links: &[&str]) -> String {
        let mut points = String::from(
            "<d:pt modelId='doc' type='doc'><d:prSet loTypeId='urn:x/layout/radial1#2'/></d:pt>",
        );
        let mut cxns = String::new();
        for text in texts {
            points += &format!(
                "<d:pt modelId='{text}'><d:prSet/><d:t><a:p><a:r><a:t>text {text}</a:t></a:r></a:p></d:t></d:pt>\
                 <d:pt modelId='p{text}' type='parTrans'/><d:pt modelId='n{text}' type='sibTrans'/>\
                 <d:pt modelId='S{text}' type='pres'><d:prSet presAssocID='{text}'/></d:pt>\
                 <d:pt modelId='P{text}' type='pres'><d:prSet presAssocID='p{text}'/></d:pt>\
                 <d:pt modelId='N{text}' type='pres'><d:prSet presAssocID='n{text}'/></d:pt>"
            );
            cxns += &format!("<d:cxn type='presOf' srcId='{text}' destId='S{text}'/>");
        }
        for (order, link) in links.iter().enumerate() {
            let (from, to) = link.split_once(' ').unwrap();
            // The file does not have them in order.
            let link = format!(
                "<d:cxn srcId='{from}' destId='{to}' srcOrd='{order}' parTransId='p{to}' sibTransId='n{to}'/>"
            );
            cxns = link + &cxns;
        }
        format!(
            "<d:dataModel><d:ptLst>{points}</d:ptLst><d:cxnLst>{cxns}</d:cxnLst><d:bg/>\
             <d:extLst><a:ext><dsp:dataModelExt relId='rId6'/></a:ext></d:extLst></d:dataModel>"
        )
    }

    fn at(place: [i64; 4]) -> Option<Transform> {
        let [x, y, width, height] = place;
        Some(Transform {
            offset: [x, y],
            size: [width, height],
            ..Transform::default()
        })
    }

    fn shape(model_id: &str, geometry: Option<&str>) -> Shape {
        Shape {
            model_id: Some(model_id.into()),
            geometry: geometry.map(Into::into),
            transform: at([10, 20, 30, 40]),
            fill: Some(crate::Fill::Own),
            ..Shape::default()
        }
    }

    fn drawing(shapes: Vec<Shape>) -> Drawing {
        Drawing {
            shapes,
            ..Drawing::default()
        }
    }

    fn page() -> Drawing {
        drawing(vec![Shape {
            kind: ShapeKind::SmartArt,
            transform: at([1000, 2000, 300, 400]).map(|it| Transform {
                child: Some(([0, 0], it.size)),
                ..it
            }),
            ..Shape::default()
        }])
    }

    fn connect(xml: &str, shapes: Vec<Shape>) -> (Vec<Node>, Vec<Edge>) {
        let (smartart, is_complete) = read(xml, &mut 1_000);
        assert!(is_complete);
        smartart.connect("s1/5", 0, &page(), &drawing(shapes))
    }

    /// ID, text and parent of each node.
    fn tree(xml: &str) -> Vec<String> {
        let (nodes, _) = connect(xml, vec![]);
        let line = |node: Node| {
            let parent = node.parent.unwrap();
            format!("{} {} in {parent}", node.id, node.text).replace("s1/5", "x")
        };
        nodes.into_iter().map(line).collect()
    }

    fn links(xml: &str, shapes: Vec<Shape>) -> Vec<String> {
        let (nodes, edges) = connect(xml, shapes);
        let text = |end: &End| {
            assert_eq!(end.via, EndVia::Attached);
            let id = end.node.as_ref().unwrap();
            nodes.iter().find(|node| node.id == *id).unwrap().text[5..].to_owned()
        };
        let line = |edge: &Edge| {
            assert_eq!(edge.origin, EdgeOrigin::SmartArt);
            let sign = match edge.arrow {
                Arrow::None => "-",
                Arrow::Forward => ">",
                Arrow::Backward => "<",
                Arrow::Both => "<>",
            };
            format!("{} {sign} {}", text(&edge.from), text(&edge.to))
        };
        edges.iter().map(line).collect()
    }

    #[test]
    fn texts_are_a_tree_in_reading_order() {
        let xml = model(&["c", "b", "a", "d"], &["doc a", "a b", "a d", "doc c"]);
        let (smartart, _) = read(&xml, &mut 1_000);
        assert_eq!(smartart.layout.as_deref(), Some("radial1"));
        assert_eq!(smartart.drawing.as_deref(), Some("rId6"));
        assert_eq!(
            tree(&xml),
            [
                "x/t1 text a in x",
                "x/t2 text b in x/t1",
                "x/t3 text d in x/t1",
                "x/t4 text c in x",
            ]
        );
    }

    #[test]
    fn damaged_trees_keep_every_text_once() {
        // Above each other, above itself, with two parents, and without any.
        let texts = ["a", "b", "c", "d", "e"];
        let links = ["a b", "b a", "c c", "doc d", "c d", "none e", "d none"];
        assert_eq!(
            tree(&model(&texts, &links)),
            [
                "x/t1 text d in x",
                "x/t2 text a in x",
                "x/t3 text b in x/t2",
                "x/t4 text c in x",
                "x/t5 text e in x",
            ]
        );
        let xml = model(&["a", "b", "c"], &["doc a", "doc b", "a c", "b c"]);
        assert_eq!(
            tree(&xml),
            [
                "x/t1 text a in x",
                "x/t2 text c in x/t1",
                "x/t3 text b in x"
            ]
        );
        assert_eq!(tree("<d:dataModel/>"), [""; 0]);
        let twice = "<d><ptLst><pt modelId='1'><t><a:t>a</a:t></t></pt><pt modelId='1'/><pt type='asst'/><pt modelId='0' type='doc'/></ptLst>\
                     <cxnLst><cxn srcId='0' destId='1'/></cxnLst></d>";
        assert_eq!(tree(twice), ["x/t1 a in x", "x/t2  in x", "x/t3  in x"]);
    }

    #[test]
    fn texts_are_where_their_shape_is() {
        let xml = model(&["a", "b"], &["doc a", "a b"]);
        let turned = Shape {
            transform: at([10, 20, 30, 40]).map(|it| Transform {
                rotation: 90 * 60_000,
                ..it
            }),
            ..shape("Sa", Some("ellipse"))
        };
        let (nodes, edges) = connect(&xml, vec![turned, shape("Pb", None)]);
        let [a, b] = &nodes[..] else { panic!() };
        assert_eq!((a.bbox, a.rotation), ([1010, 2020, 30, 40], 90.0));
        assert_eq!(a.geometry.as_deref(), Some("ellipse"));
        assert_eq!(a.kind, NodeKind::Shape);
        // Without a shape, it is somewhere in the graphic.
        assert_eq!((b.bbox, b.rotation), ([1000, 2000, 300, 400], 0.0));
        assert_eq!(b.geometry, None);
        assert_eq!(edges[0].id, "s1/5/e1");
        assert_eq!(edges[0].from.point, [1025, 2040]);
        assert_eq!(edges[0].to.point, [1150, 2200]);

        let (smartart, _) = read(&xml, &mut 1_000);
        let nowhere = drawing(vec![Shape::default()]);
        let shapes = drawing(vec![shape("Sa", None)]);
        let (nodes, _) = smartart.connect("s1/5", 0, &nowhere, &shapes);
        assert_eq!(nodes[0].bbox, [0; 4]);
    }

    #[test]
    fn lines_to_children() {
        let xml = model(&["a", "b", "c"], &["doc a", "a b", "a c"]);
        let all = vec![shape("Pa", None), shape("Pb", None), shape("Pc", None)];
        // Nothing leads from the graphic itself to its first text.
        assert_eq!(links(&xml, all), ["a - b", "a - c"]);
        assert_eq!(links(&xml, vec![shape("Sb", None)]), [""; 0]);
        // An arrow can have a shape for its text too.
        let twice = vec![shape("Pb", None), shape("Pb", None)];
        assert_eq!(links(&xml, twice), ["a - b"]);
        let hidden = Shape {
            fill: Some(crate::Fill::None),
            ..shape("Pb", None)
        };
        assert_eq!(links(&xml, vec![hidden.clone()]), [""; 0]);
        let line = Shape {
            border: Some(true),
            arrow: Arrow::Forward,
            ..hidden
        };
        assert_eq!(links(&xml, vec![line]), ["a > b"]);
    }

    #[test]
    fn arrows_to_the_next_text() {
        let xml = model(&["a", "b", "c", "d"], &["doc a", "doc b", "doc c", "a d"]);
        let arrow = |id| shape(id, Some("rightArrow"));
        // The last one closes a cycle, and an only child has no next one.
        let all = ["Na", "Nb", "Nc", "Nd"].map(arrow).to_vec();
        assert_eq!(links(&xml, all), ["a > b", "b > c", "c > a"]);
        for (geometry, expected) in [
            ("rightArrow", Some("a > b")),
            ("leftCircularArrow", Some("a > b")),
            ("flowChartExtract", Some("a > b")),
            ("leftRightArrow", Some("a <> b")),
            ("arc", Some("a - b")),
            ("straightConnector1", Some("a - b")),
            ("flowChartConnector", None),
            ("hexagon", None),
            ("mathPlus", None),
        ] {
            let found = links(&xml, vec![shape("Na", Some(geometry))]);
            assert_eq!(found, Vec::from_iter(expected), "{geometry}");
        }
    }

    #[test]
    fn the_text_of_an_arrow_is_its_label() {
        let xml = model(&["a", "b"], &["doc a", "doc b"]).replace(
            "<d:pt modelId='na' type='sibTrans'/>",
            "<d:pt modelId='na' type='sibTrans'><d:t><a:p><a:r><a:t>then</a:t></a:r></a:p></d:t></d:pt>",
        );
        let arrows = ["Na", "Nb"]
            .map(|id| shape(id, Some("rightArrow")))
            .to_vec();
        let (_, edges) = connect(&xml, arrows);
        let label = Label {
            text: "then".into(),
            node: "s1/5".into(),
            via: LabelVia::Own,
        };
        assert_eq!(edges[0].label, Some(label));
        assert_eq!(edges[1].label, None);
    }

    #[test]
    fn stops_at_the_limit() {
        let xml = "<d><ptLst><pt modelId='a'/><pt modelId='b'/></ptLst>\
                   <cxnLst><cxn srcId='a' destId='b'/></cxnLst></d>";
        let mut left = 4;
        assert!(read(xml, &mut left).1);
        assert_eq!(left, 1);
        let (smartart, is_complete) = read(xml, &mut 2);
        assert!(!is_complete);
        assert_eq!((smartart.points.len(), smartart.links.len()), (2, 0));
        let (smartart, is_complete) = read(xml, &mut 1);
        assert!(!is_complete);
        assert_eq!(smartart.points.len(), 1);
    }
}
