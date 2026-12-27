use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_1_SQRT_2;

use crate::position::Frame;
use crate::{
    Arrow, Drawing, Edge, EdgeKind, EdgeOrigin, End, EndVia, Fill, Label, LabelVia, Node, NodeKind,
    Shape, ShapeKind, Warning, WarningCode,
};

/// How far a loose end can be from a shape: 0.1 inch.
const NEAR: f64 = 91_440.0;
/// Keeps the output of a hostile drawing small, where every end is near every shape.
const MAX_CANDIDATES: usize = 5;

impl Drawing {
    /// Turns the shapes into nodes and edges, both in drawing order. `ids` has the output ID of each
    /// shape. `comparisons` is how many pairs of shapes may still be compared, and goes down.
    pub fn connect(
        &mut self,
        part: &str,
        ids: &[String],
        comparisons: &mut usize,
    ) -> (Vec<Node>, Vec<Edge>) {
        let frames: Vec<_> = self.shapes.iter().map(|shape| self.frame(shape)).collect();
        let mut matcher = Matcher {
            drawing: self,
            targets: self.targets(&frames),
            comparisons,
            is_complete: true,
        };
        let names = matcher.names(&frames);
        let mut by_id = BTreeMap::new();
        for (index, shape) in self.shapes.iter().enumerate() {
            if let (false, Ok(id)) = (shape.is_line(), shape.id.parse::<u32>()) {
                by_id.entry(id).or_insert(index);
            }
        }
        // The shape itself, or the one it names.
        let stored = |id: &String| {
            let index = by_id.get(&id.parse::<u32>().ok()?)?;
            Some(*names.get(index).unwrap_or(index))
        };

        let mut edges = Vec::new();
        let mut dividers = BTreeSet::new();
        let mut missing = 0;
        for (index, ((shape, id), frame)) in self.shapes.iter().zip(ids).zip(&frames).enumerate() {
            if !shape.is_line() {
                continue;
            }
            let attached = [&shape.start, &shape.end].map(|end| {
                let end = end.as_ref()?;
                let found = stored(end);
                missing += usize::from(found.is_none());
                found
            });
            let points = frame.as_ref().map(|frame| {
                let line = Outline::new(frame, None);
                [line.point([-1.0, -1.0]), line.point([1.0, 1.0])]
            });
            let near = match points {
                Some(points) if attached.contains(&None) => matcher.near(points),
                _ => Default::default(),
            };
            let [from, to] =
                zip3(attached, near, points.unwrap_or_default()).map(|(attached, near, point)| {
                    let id_of = |index: usize| ids.get(index).cloned();
                    let candidates: Vec<_> = match attached {
                        Some(_) => Vec::new(),
                        None => near.into_iter().filter_map(id_of).collect(),
                    };
                    let node = attached.and_then(id_of);
                    let via = match (&node, candidates.is_empty()) {
                        (Some(_), _) => EndVia::Attached,
                        (None, false) => EndVia::Snapped,
                        (None, true) => EndVia::Unresolved,
                    };
                    End {
                        node: node.or_else(|| candidates.first().cloned()),
                        via,
                        point: point.map(|value| value.round() as i64),
                        candidates,
                    }
                });
            if shape.arrow == Arrow::None && from.node.is_none() && to.node.is_none() {
                dividers.insert(index);
                continue;
            }
            edges.push(Edge {
                id: id.clone(),
                kind: EdgeKind::Connects,
                origin: match shape.kind {
                    ShapeKind::Connector => EdgeOrigin::Connector,
                    _ => EdgeOrigin::LineShape,
                },
                arrow: shape.arrow,
                label: None,
                from,
                to,
            });
        }

        let labels: BTreeMap<_, _> = names.iter().map(|(name, shape)| (shape, name)).collect();
        let mut nodes = Vec::new();
        for (index, ((shape, id), frame)) in self.shapes.iter().zip(ids).zip(&frames).enumerate() {
            let kind = match shape.kind {
                _ if dividers.contains(&index) => NodeKind::Divider,
                _ if shape.is_line() => continue,
                ShapeKind::Shape | ShapeKind::Connector => NodeKind::Shape,
                ShapeKind::Picture => NodeKind::Picture,
                ShapeKind::Table => NodeKind::Table,
                ShapeKind::Chart => NodeKind::Chart,
                ShapeKind::SmartArt => NodeKind::SmartArt,
                ShapeKind::Group => NodeKind::Group,
            };
            let position = frame.as_ref().map(Frame::position).unwrap_or_default();
            let label = labels.get(&index).and_then(|&&name| {
                Some(Label {
                    text: self.shapes.get(name)?.text.clone(),
                    node: ids.get(name)?.clone(),
                    via: LabelVia::Overlap,
                })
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
                label,
                rows: None,
                image_hash: None,
            });
        }

        let is_complete = matcher.is_complete;
        let mut warn = |code, message| {
            self.warnings.push(Warning {
                code,
                message,
                part: Some(part.to_owned()),
            });
        };
        let without_position = frames.iter().filter(|frame| frame.is_none()).count();
        if without_position > 0 {
            let message = format!("{without_position} shapes do not say where they are");
            warn(WarningCode::PositionMissing, message);
        }
        if missing > 0 {
            let message = format!("{missing} ends of connectors point at a shape that is missing");
            warn(WarningCode::ConnectorTargetMissing, message);
        }
        if !is_complete {
            let message = "too many shapes to match all arrows and names by position".to_owned();
            warn(WarningCode::TooManyComparisons, message);
        }
        (nodes, edges)
    }

    /// The shapes that the end of an arrow can belong to.
    fn targets(&self, frames: &[Option<Frame>]) -> Vec<Target> {
        let shapes = self.shapes.iter().zip(frames).enumerate();
        shapes
            .filter_map(|(index, (shape, frame))| {
                let outline = Outline::new(frame.as_ref()?, shape.geometry.as_deref());
                let is_target = match shape.kind {
                    ShapeKind::Group => false,
                    // Without a fill and a border, it is only a label.
                    ShapeKind::Shape => self.is_visible(shape),
                    _ => true,
                };
                let [width, height] = outline.half;
                let area = 4.0 * (width * height).abs();
                // Extreme coordinates can overflow, and then nothing can be compared.
                let is_finite = outline
                    .center
                    .iter()
                    .chain([&area])
                    .all(|it| it.is_finite());
                (is_target && is_finite && !shape.is_line()).then_some(Target {
                    index,
                    outline,
                    area,
                })
            })
            .collect()
    }

    fn is_visible(&self, shape: &Shape) -> bool {
        let mut fill = shape.fill;
        let mut parent = shape.parent;
        while let (Some(Fill::Group), Some(group)) =
            (fill, parent.and_then(|index| self.shapes.get(index)))
        {
            fill = group.fill;
            parent = group.parent;
        }
        fill == Some(Fill::Own) || shape.border == Some(true)
    }
}

impl Shape {
    /// Connectors, and shapes that are drawn like one and have no text that would get lost.
    pub fn is_line(&self) -> bool {
        let is_line_shape = || {
            let geometry = self.geometry.as_deref().unwrap_or_default();
            let connectors = ["straightConnector", "bentConnector", "curvedConnector"];
            geometry == "line" || connectors.iter().any(|it| geometry.starts_with(it))
        };
        match self.kind {
            ShapeKind::Connector => true,
            ShapeKind::Shape => self.text.is_empty() && is_line_shape(),
            _ => false,
        }
    }
}

struct Target {
    /// Position in `Drawing::shapes`.
    index: usize,
    outline: Outline,
    area: f64,
}

struct Matcher<'a> {
    drawing: &'a Drawing,
    targets: Vec<Target>,
    comparisons: &'a mut usize,
    is_complete: bool,
}

impl Matcher<'_> {
    fn may_compare(&mut self, count: usize) -> bool {
        match self.comparisons.checked_sub(count) {
            Some(left) => *self.comparisons = left,
            None => self.is_complete = false,
        }
        self.is_complete
    }

    /// Text boxes that only give another shape its name, with that shape.
    fn names(&mut self, frames: &[Option<Frame>]) -> BTreeMap<usize, usize> {
        let shapes = &self.drawing.shapes;
        let is_blank = |shape: &Shape| shape.text.trim().is_empty();
        let nameless: Vec<usize> = (0..)
            .zip(&self.targets)
            .filter(|(_, target)| {
                let shape = shapes.get(target.index);
                target.area > 0.0
                    && shape.is_some_and(|it| it.kind == ShapeKind::Shape && is_blank(it))
            })
            .map(|(position, _)| position)
            .collect();
        let mut names = BTreeMap::new();
        let mut named = BTreeSet::new();
        for (index, (shape, frame)) in shapes.iter().zip(frames).enumerate() {
            let Some(frame) = frame else { continue };
            if shape.kind != ShapeKind::Shape || is_blank(shape) || self.drawing.is_visible(shape) {
                continue;
            }
            let below = |&position: &usize| {
                let target = self.targets.get(position)?;
                (target.index < index).then_some(target)
            };
            let count = nameless.iter().map_while(below).count();
            if !self.may_compare(count) {
                break;
            }
            let name = Outline::new(frame, None);
            let found = nameless
                .iter()
                .take(count)
                .rev()
                .filter_map(|&position| self.targets.get(position))
                .find(|target| {
                    !named.contains(&target.index)
                        && target.outline.contains(name.center)
                        && name.covers_half_of(&target.outline)
                });
            if let Some(target) = found {
                named.insert(target.index);
                names.insert(index, target.index);
            }
        }
        names
    }

    /// The shapes that each end of a line is in or near, best first.
    fn near(&mut self, points: [[f64; 2]; 2]) -> [Vec<usize>; 2] {
        let mut found = [Vec::new(), Vec::new()];
        if !self.may_compare(self.targets.len()) {
            return found.map(|_| Vec::new());
        }
        for target in &self.targets {
            let distances = points.map(|point| target.outline.distance_squared(point));
            if distances == [0.0, 0.0] {
                // A panel behind the whole arrow.
                continue;
            }
            for (found, distance) in found.iter_mut().zip(distances) {
                if distance <= NEAR * NEAR {
                    found.push((distance, target.area, target.index));
                }
            }
        }
        found.map(|mut found| {
            found.sort_by(|a, b| {
                let by_area = || a.1.total_cmp(&b.1);
                a.0.total_cmp(&b.0).then_with(by_area).then(a.2.cmp(&b.2))
            });
            found.truncate(MAX_CANDIDATES);
            found.into_iter().map(|(_, _, index)| index).collect()
        })
    }
}

/// A shape as it is drawn.
struct Outline {
    center: [f64; 2],
    /// Half of the size, negative when the shape is flipped.
    half: [f64; 2],
    sin: f64,
    cos: f64,
    /// In units of `half`, or `None` for an ellipse.
    corners: Option<&'static [[f64; 2]]>,
}

impl Outline {
    // shortcut: other presets and custom shapes count as the rectangle around them, add their
    // corners here when arrows miss them.
    fn new(frame: &Frame, geometry: Option<&str>) -> Self {
        const RECTANGLE: &[[f64; 2]] = &[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        const DIAMOND: &[[f64; 2]] = &[[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
        const TRIANGLE: &[[f64; 2]] = &[[0.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        const TRIANGLE_DOWN: &[[f64; 2]] = &[[-1.0, -1.0], [1.0, -1.0], [0.0, 1.0]];
        const RIGHT_TRIANGLE: &[[f64; 2]] = &[[-1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let corners = match geometry {
            Some("ellipse" | "flowChartConnector") => None,
            Some("diamond" | "flowChartDecision") => Some(DIAMOND),
            Some("triangle" | "flowChartExtract") => Some(TRIANGLE),
            Some("flowChartMerge") => Some(TRIANGLE_DOWN),
            Some("rtTriangle") => Some(RIGHT_TRIANGLE),
            _ => Some(RECTANGLE),
        };
        let [width, height] = frame.size;
        let [flip_x, flip_y] = frame.flip;
        let half = |size: f64, flip| if flip { -size / 2.0 } else { size / 2.0 };
        let (sin, cos) = frame.sin_cos();
        Self {
            center: frame.center,
            half: [half(width, flip_x), half(height, flip_y)],
            sin,
            cos,
            corners,
        }
    }

    /// A point of the shape on the page, where -1 and 1 are its sides.
    fn point(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [center_x, center_y] = self.center;
        let [half_x, half_y] = self.half;
        let (x, y) = (x * half_x, y * half_y);
        [
            center_x + (x * self.cos - y * self.sin),
            center_y + (x * self.sin + y * self.cos),
        ]
    }

    fn contains(&self, point: [f64; 2]) -> bool {
        self.distance_squared(point) == 0.0
    }

    /// 0 inside, and infinite when it is clear that the point is not near.
    fn distance_squared(&self, [x, y]: [f64; 2]) -> f64 {
        let [center_x, center_y] = self.center;
        let (x, y) = (x - center_x, y - center_y);
        let (x, y) = (x * self.cos + y * self.sin, y * self.cos - x * self.sin);
        let [half_x, half_y] = self.half;
        if x.abs() > half_x.abs() + NEAR || y.abs() > half_y.abs() + NEAR {
            return f64::INFINITY;
        }
        let distance = match self.corners {
            None => ellipse_distance_squared([x.abs(), y.abs()], self.half.map(f64::abs)),
            Some(corners) => {
                let corners = corners.iter().map(|[x, y]| [x * half_x, y * half_y]);
                polygon_distance_squared([x, y], corners)
            }
        };
        // Rounding must not move an end off the border that it touches.
        if distance <= 1.0 { 0.0 } else { distance }
    }

    /// Compares the upright boxes around both.
    fn covers_half_of(&self, other: &Self) -> bool {
        let reach = |outline: &Self| {
            let [x, y] = outline.half.map(f64::abs);
            let (sin, cos) = (outline.sin.abs(), outline.cos.abs());
            [x * cos + y * sin, x * sin + y * cos]
        };
        let sides = zip3(self.center, other.center, zip2(reach(self), reach(other)));
        let [(width, full_width), (height, full_height)] =
            sides.map(|(center, other_center, (reach, other_reach))| {
                let end = (center + reach).min(other_center + other_reach);
                let start = (center - reach).max(other_center - other_reach);
                ((end - start).max(0.0), 2.0 * other_reach)
            });
        2.0 * width * height >= full_width * full_height
    }
}

fn polygon_distance_squared(
    [x, y]: [f64; 2],
    corners: impl Iterator<Item = [f64; 2]> + Clone,
) -> f64 {
    let mut distance = f64::INFINITY;
    let (mut is_left, mut is_right) = (true, true);
    let next = corners.clone().skip(1).chain(corners.clone().take(1));
    for ([start_x, start_y], [end_x, end_y]) in corners.zip(next) {
        let (side_x, side_y) = (end_x - start_x, end_y - start_y);
        let (from_x, from_y) = (x - start_x, y - start_y);
        let cross = side_x * from_y - side_y * from_x;
        is_left &= cross < 0.0;
        is_right &= cross > 0.0;
        let length = side_x * side_x + side_y * side_y;
        let along = match length > 0.0 {
            true => ((from_x * side_x + from_y * side_y) / length).clamp(0.0, 1.0),
            false => 0.0,
        };
        let (off_x, off_y) = (from_x - along * side_x, from_y - along * side_y);
        distance = distance.min(off_x * off_x + off_y * off_y);
    }
    if is_left || is_right { 0.0 } else { distance }
}

/// Neither the point nor half of the size is negative.
fn ellipse_distance_squared([x, y]: [f64; 2], [half_x, half_y]: [f64; 2]) -> f64 {
    if half_x == 0.0 || half_y == 0.0 {
        let (off_x, off_y) = ((x - half_x).max(0.0), (y - half_y).max(0.0));
        return off_x * off_x + off_y * off_y;
    }
    let (unit_x, unit_y) = (x / half_x, y / half_y);
    if unit_x * unit_x + unit_y * unit_y <= 1.0 {
        return 0.0;
    }
    // There is no formula for the nearest point. Each step replaces the ellipse by the circle that
    // fits it best at the last guess.
    let (mut cos, mut sin) = (FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    let focus = half_x * half_x - half_y * half_y;
    for _ in 0..4 {
        let (center_x, center_y) = (
            focus * cos * cos * cos / half_x,
            -focus * sin * sin * sin / half_y,
        );
        let (radius_x, radius_y) = (half_x * cos - center_x, half_y * sin - center_y);
        let (to_x, to_y) = (x - center_x, y - center_y);
        let radius = (radius_x * radius_x + radius_y * radius_y).sqrt();
        let scale = radius / (to_x * to_x + to_y * to_y).sqrt();
        let next_cos = ((to_x * scale + center_x) / half_x).clamp(0.0, 1.0);
        let next_sin = ((to_y * scale + center_y) / half_y).clamp(0.0, 1.0);
        let length = (next_cos * next_cos + next_sin * next_sin).sqrt();
        // Not a number when the point is in the center of the circle.
        if length > 0.0 {
            (cos, sin) = (next_cos / length, next_sin / length);
        }
    }
    let (off_x, off_y) = (x - half_x * cos, y - half_y * sin);
    off_x * off_x + off_y * off_y
}

fn zip2<A, B>([a0, a1]: [A; 2], [b0, b1]: [B; 2]) -> [(A, B); 2] {
    [(a0, b0), (a1, b1)]
}

fn zip3<A, B, C>([a0, a1]: [A; 2], [b0, b1]: [B; 2], [c0, c1]: [C; 2]) -> [(A, B, C); 2] {
    [(a0, b0, c0), (a1, b1, c1)]
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{Arrow, Fill, Transform};

    /// The numbers in these tests are hundredths of an inch, so 10 is the distance for snapping.
    const UNIT: i64 = 9144;

    fn at([x, y, width, height]: [i64; 4]) -> Option<Transform> {
        Some(Transform {
            offset: [x * UNIT, y * UNIT],
            size: [width * UNIT, height * UNIT],
            ..Transform::default()
        })
    }

    fn boxed(id: &str, place: [i64; 4]) -> Shape {
        Shape {
            id: id.into(),
            transform: at(place),
            text: format!("text {id}"),
            fill: Some(Fill::Own),
            ..Shape::default()
        }
    }

    fn blank(id: &str, place: [i64; 4]) -> Shape {
        Shape {
            text: String::new(),
            ..boxed(id, place)
        }
    }

    /// No fill and no border.
    fn text_box(id: &str, place: [i64; 4]) -> Shape {
        Shape {
            fill: Some(Fill::None),
            ..boxed(id, place)
        }
    }

    fn line(id: &str, [x1, y1]: [i64; 2], [x2, y2]: [i64; 2]) -> Shape {
        let place = [x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs()];
        Shape {
            id: id.into(),
            kind: ShapeKind::Connector,
            transform: at(place).map(|transform| Transform {
                flip_horizontal: x2 < x1,
                flip_vertical: y2 < y1,
                ..transform
            }),
            arrow: Arrow::Forward,
            ..Shape::default()
        }
    }

    fn attached(line: Shape, start: &str, end: &str) -> Shape {
        let stored = |id: &str| (!id.is_empty()).then(|| id.to_owned());
        Shape {
            start: stored(start),
            end: stored(end),
            ..line
        }
    }

    struct Found {
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        codes: Vec<WarningCode>,
    }

    fn connect_with(shapes: Vec<Shape>, comparisons: &mut usize) -> Found {
        let ids: Vec<_> = shapes.iter().map(|shape| shape.id.clone()).collect();
        let mut drawing = Drawing {
            shapes,
            warnings: vec![],
        };
        let (nodes, edges) = drawing.connect("p.xml", &ids, comparisons);
        let codes = drawing.warnings.iter().map(|it| it.code).collect();
        assert!(
            drawing
                .warnings
                .iter()
                .all(|it| it.part.as_deref() == Some("p.xml"))
        );
        Found {
            nodes,
            edges,
            codes,
        }
    }

    fn connect(shapes: Vec<Shape>) -> Found {
        connect_with(shapes, &mut 1_000_000)
    }

    fn one_edge(shapes: Vec<Shape>) -> Edge {
        let found = connect(shapes);
        assert_eq!(found.codes, []);
        let [edge] = found.edges.try_into().unwrap();
        edge
    }

    /// Node of the end and its candidates, or an empty list when it is not resolved.
    fn snapped(end: &End) -> Vec<&str> {
        let candidates: Vec<_> = end.candidates.iter().map(|id| &**id).collect();
        match end.via {
            EndVia::Snapped => assert_eq!(end.node.as_deref(), candidates.first().copied()),
            _ => assert_eq!((end.via, &end.node), (EndVia::Unresolved, &None)),
        }
        candidates
    }

    /// Candidates of an arrow that starts far away and ends at this point.
    fn hits(mut shapes: Vec<Shape>, point: [i64; 2]) -> Vec<String> {
        shapes.push(line("line", [-9000, -9000], point));
        let edge = one_edge(shapes);
        assert_eq!(snapped(&edge.from), Vec::<&str>::new());
        snapped(&edge.to).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn attached_ends_use_the_stored_id() {
        let edge = one_edge(vec![
            boxed("1", [0, 0, 10, 10]),
            boxed("2", [500, 0, 10, 10]),
            boxed("near", [100, 0, 10, 10]),
            attached(line("3", [100, 5], [300, 5]), "1", "2"),
        ]);
        let end = |node: &str, x| End {
            node: Some(node.into()),
            via: EndVia::Attached,
            point: [x * UNIT, 5 * UNIT],
            candidates: vec![],
        };
        assert_eq!(
            edge,
            Edge {
                id: "3".into(),
                kind: EdgeKind::Connects,
                origin: EdgeOrigin::Connector,
                arrow: Arrow::Forward,
                label: None,
                from: end("1", 100),
                to: end("2", 300),
            }
        );
    }

    #[test]
    fn an_attached_end_can_be_a_group_or_the_first_shape_with_the_id() {
        let group = Shape {
            kind: ShapeKind::Group,
            ..blank("1", [0, 0, 10, 10])
        };
        let mut shapes = vec![
            line("2", [0, 0], [900, 900]),
            group,
            boxed("2", [0, 0, 10, 10]),
            boxed("2", [0, 0, 10, 10]),
            attached(line("3", [100, 5], [300, 5]), "1", "2"),
        ];
        let ids = ["a", "b", "c", "d", "e"].map(String::from);
        let mut drawing = Drawing {
            shapes: std::mem::take(&mut shapes),
            warnings: vec![],
        };
        let (_, edges) = drawing.connect("p.xml", &ids, &mut 1000);
        assert_eq!(edges[1].from.node.as_deref(), Some("b"));
        assert_eq!(edges[1].to.node.as_deref(), Some("c"));
    }

    #[test]
    fn an_end_attached_to_a_missing_shape_is_loose() {
        let found = connect(vec![
            boxed("1", [0, 0, 10, 10]),
            attached(line("3", [15, 5], [300, 5]), "49", "3"),
            attached(line("4", [15, 5], [300, 5]), "x", "1"),
        ]);
        assert_eq!(found.codes, [WarningCode::ConnectorTargetMissing]);
        assert_eq!(snapped(&found.edges[0].from), ["1"]);
        assert_eq!(snapped(&found.edges[0].to), Vec::<&str>::new());
        assert_eq!(snapped(&found.edges[1].from), ["1"]);
        assert_eq!(found.edges[1].to.via, EndVia::Attached);
    }

    #[test]
    fn a_loose_end_inside_takes_the_smallest_shape() {
        let shapes = vec![
            boxed("large", [0, 0, 100, 100]),
            boxed("small", [40, 40, 20, 20]),
            boxed("middle", [30, 30, 50, 50]),
            boxed("near", [64, 40, 5, 5]),
            boxed("far", [200, 0, 10, 10]),
        ];
        assert_eq!(hits(shapes, [55, 45]), ["small", "middle", "large", "near"]);
    }

    #[test]
    fn a_loose_end_near_takes_the_nearest_shape() {
        let shapes = || {
            vec![
                boxed("a", [0, 0, 10, 10]),
                boxed("b", [27, 0, 10, 10]),
                boxed("c", [0, 21, 10, 10]),
            ]
        };
        assert_eq!(hits(shapes(), [20, 5]), ["b", "a"]);
        assert_eq!(hits(shapes(), [5, 15]), ["a", "c"]);
        assert_eq!(hits(shapes(), [21, -30]), [""; 0]);
        assert_eq!(hits(vec![boxed("a", [0, 0, 10, 10])], [20, 5]), ["a"]);
        assert_eq!(hits(vec![boxed("a", [0, 0, 10, 10])], [21, 5]), [""; 0]);
        // Within 10 along each axis, but not in a straight line.
        assert_eq!(hits(vec![boxed("a", [0, 0, 10, 10])], [18, 18]), [""; 0]);
        assert_eq!(hits(vec![boxed("a", [0, 0, 10, 10])], [16, 18]), ["a"]);
    }

    #[test]
    fn ties_go_by_area_and_then_by_order() {
        let shapes = vec![
            boxed("large", [0, 0, 20, 20]),
            boxed("first", [25, 0, 10, 20]),
            boxed("second", [25, 0, 20, 10]),
        ];
        assert_eq!(hits(shapes.clone(), [23, 5]), ["first", "second", "large"]);
        assert_eq!(hits(shapes.clone(), [22, 5]), ["large", "first", "second"]);
        let moved = boxed("large", [-6, 0, 26, 20]);
        let shapes = vec![
            moved,
            boxed("right", [30, 0, 20, 20]),
            boxed("up", [15, -20, 10, 10]),
        ];
        assert_eq!(hits(shapes, [25, 5]), ["right", "large"]);
    }

    #[test]
    fn only_the_nearest_candidates_are_listed() {
        let shapes = (1..=9)
            .map(|n| boxed(&n.to_string(), [0, 0, 100 - n, 100]))
            .collect();
        assert_eq!(hits(shapes, [5, 5]), ["9", "8", "7", "6", "5"]);
    }

    #[test]
    fn a_shape_around_the_whole_arrow_is_not_a_target() {
        let shapes = vec![
            boxed("panel", [0, 0, 100, 100]),
            boxed("a", [10, 10, 10, 10]),
            line("line", [20, 15], [100, 50]),
        ];
        let edge = one_edge(shapes);
        assert_eq!(snapped(&edge.from), ["a"]);
        assert_eq!(snapped(&edge.to), Vec::<&str>::new());
        let shapes = vec![
            boxed("panel", [0, 0, 100, 100]),
            boxed("2", [300, 0, 10, 10]),
            attached(line("line", [20, 15], [50, 50]), "2", ""),
        ];
        assert_eq!(snapped(&one_edge(shapes).to), Vec::<&str>::new());
    }

    #[test]
    fn what_a_loose_end_can_hit() {
        let place = [0, 0, 20, 20];
        let kind = |kind| Shape {
            kind,
            fill: None,
            ..blank("a", place)
        };
        for hit in [
            boxed("a", place),
            kind(ShapeKind::Picture),
            kind(ShapeKind::Table),
            kind(ShapeKind::Chart),
            kind(ShapeKind::SmartArt),
            Shape {
                border: Some(true),
                ..text_box("a", place)
            },
        ] {
            assert_eq!(hits(vec![hit.clone()], [5, 5]), ["a"], "{hit:?}");
        }
        for miss in [
            kind(ShapeKind::Group),
            kind(ShapeKind::Shape),
            text_box("a", place),
            Shape {
                border: Some(false),
                fill: None,
                ..boxed("a", place)
            },
            Shape {
                fill: Some(Fill::Group),
                ..boxed("a", place)
            },
            Shape {
                kind: ShapeKind::Picture,
                transform: None,
                ..Shape::default()
            },
        ] {
            let mut shapes = vec![miss.clone(), line("line", [-900, -900], [0, 0])];
            let found = connect(std::mem::take(&mut shapes));
            assert_eq!(snapped(&found.edges[0].to), Vec::<&str>::new(), "{miss:?}");
        }
        // Another line that ends there.
        let found = connect(vec![
            line("1", [-900, 0], [5, 5]),
            line("2", [-900, 900], [5, 5]),
        ]);
        assert!(found.edges.iter().all(|edge| snapped(&edge.to).is_empty()));
    }

    #[test]
    fn a_fill_can_come_from_a_group_around_the_group() {
        let group = |id: &str, parent, fill| Shape {
            kind: ShapeKind::Group,
            parent,
            transform: None,
            fill,
            ..blank(id, [0; 4])
        };
        let inner = Shape {
            parent: Some(1),
            fill: Some(Fill::Group),
            ..boxed("a", [0, 0, 20, 20])
        };
        for (outer, middle, expected) in [
            (Some(Fill::Own), Some(Fill::Group), &["a"][..]),
            (Some(Fill::Own), Some(Fill::None), &[]),
            (Some(Fill::Own), None, &[]),
            (Some(Fill::Group), Some(Fill::Group), &[]),
        ] {
            let mut found = connect(vec![
                group("1", None, outer),
                group("2", Some(0), middle),
                inner.clone(),
                line("line", [-900, -900], [5, 5]),
            ]);
            assert_eq!(
                snapped(&found.edges.remove(0).to),
                expected,
                "{outer:?} {middle:?}"
            );
        }
    }

    #[test]
    fn a_name_box_names_the_shape_below_it() {
        let found = connect(vec![
            blank("72", [0, 0, 100, 50]),
            text_box("73", [-5, 5, 110, 40]),
            boxed("1", [300, 0, 10, 10]),
            attached(line("75", [100, 25], [300, 5]), "73", "1"),
            line("76", [98, 25], [300, 5]),
        ]);
        let label = Label {
            text: "text 73".into(),
            node: "73".into(),
            via: LabelVia::Overlap,
        };
        let labels: Vec<_> = found.nodes.iter().map(|node| node.label.as_ref()).collect();
        assert_eq!(labels, [Some(&label), None, None]);
        assert_eq!(found.nodes[0].text, "");
        let from = &found.edges[0].from;
        assert_eq!(
            (from.node.as_deref(), from.via),
            (Some("72"), EndVia::Attached)
        );
        assert_eq!(snapped(&found.edges[1].from), ["72"]);
    }

    #[test]
    fn what_is_not_a_name_box() {
        let shape = || blank("1", [0, 0, 100, 50]);
        let name = || text_box("2", [0, 0, 100, 40]);
        let label = |shapes| {
            let nodes = connect(shapes).nodes;
            let labels: Vec<_> = nodes.into_iter().filter_map(|node| node.label).collect();
            labels
                .into_iter()
                .map(|label| label.node)
                .collect::<Vec<_>>()
        };
        assert_eq!(label(vec![shape(), name()]), ["2"]);
        assert_eq!(label(vec![shape(), text_box("2", [0, 0, 50, 50])]), ["2"]);
        let bordered = Shape {
            fill: None,
            border: Some(true),
            ..shape()
        };
        assert_eq!(label(vec![bordered, name()]), ["2"]);
        for shapes in [
            vec![name(), shape()],
            vec![shape(), boxed("2", [0, 0, 100, 40])],
            vec![
                shape(),
                Shape {
                    text: " \n".into(),
                    ..name()
                },
            ],
            vec![
                Shape {
                    text: "own".into(),
                    ..shape()
                },
                name(),
            ],
            vec![
                Shape {
                    fill: None,
                    ..shape()
                },
                name(),
            ],
            vec![shape(), text_box("2", [0, 0, 49, 50])],
            vec![shape(), text_box("2", [0, 20, 100, 70])],
            vec![
                Shape {
                    kind: ShapeKind::Picture,
                    ..shape()
                },
                name(),
            ],
            vec![blank("1", [5, 5, 0, 0]), text_box("2", [0, 0, 10, 10])],
        ] {
            assert_eq!(label(shapes.clone()), [""; 0], "{shapes:?}");
        }
    }

    #[test]
    fn a_name_box_names_only_one_shape_and_a_shape_has_only_one_name() {
        let found = connect(vec![
            blank("below", [0, 0, 100, 50]),
            blank("above", [0, 0, 100, 50]),
            text_box("first", [0, 0, 100, 50]),
            text_box("second", [0, 0, 100, 50]),
            text_box("third", [0, 0, 100, 50]),
        ]);
        let labels: Vec<_> = found
            .nodes
            .iter()
            .filter_map(|it| Some((&*it.id, &*it.label.as_ref()?.node)))
            .collect();
        assert_eq!(labels, [("below", "second"), ("above", "first")]);
    }

    #[test]
    fn a_name_box_on_a_shape_on_its_side() {
        let turned = Shape {
            transform: at([0, 0, 100, 20]).map(|it: Transform| Transform {
                rotation: 90 * 60_000,
                ..it
            }),
            ..blank("1", [0; 4])
        };
        let upright = text_box("2", [40, -40, 20, 100]);
        assert!(
            connect(vec![turned.clone(), upright]).nodes[0]
                .label
                .is_some()
        );
        let across = text_box("2", [0, 0, 100, 20]);
        assert!(connect(vec![turned, across]).nodes[0].label.is_none());
    }

    #[test]
    fn a_line_shape_is_a_line_unless_it_has_text() {
        for geometry in [
            "line",
            "straightConnector1",
            "bentConnector3",
            "curvedConnector2",
        ] {
            let shape = Shape {
                kind: ShapeKind::Shape,
                geometry: Some(geometry.into()),
                arrow: Arrow::Both,
                ..line("1", [0, 0], [50, 50])
            };
            let edge = one_edge(vec![shape.clone()]);
            assert_eq!(
                (edge.origin, edge.arrow),
                (EdgeOrigin::LineShape, Arrow::Both)
            );
            let found = connect(vec![Shape {
                text: "a".into(),
                ..shape
            }]);
            assert_eq!((found.nodes.len(), found.edges.len()), (1, 0));
        }
        for geometry in ["flowChartConnector", "lineCallout1", "rightArrow"] {
            let shape = Shape {
                geometry: Some(geometry.into()),
                ..blank("1", [0, 0, 5, 5])
            };
            assert_eq!(connect(vec![shape]).edges, []);
        }
    }

    #[test]
    fn a_line_goes_from_its_start_to_its_end() {
        for (start, end) in [
            ([0_i64, 0], [50_i64, 30]),
            ([50, 0], [0, 30]),
            ([0, 30], [50, 0]),
            ([50, 30], [0, 0]),
        ] {
            let edge = one_edge(vec![line("1", start, end)]);
            assert_eq!(edge.from.point, start.map(|n| n * UNIT));
            assert_eq!(edge.to.point, end.map(|n| n * UNIT));
        }
        let turned = |degrees: i64, flip_horizontal| {
            let mut shape = line("1", [0, 40], [100, 60]);
            shape.transform = shape.transform.map(|it| Transform {
                rotation: degrees * 60_000,
                flip_horizontal,
                ..it
            });
            shape
        };
        let ends = |shapes| {
            let edge = connect(shapes).edges.remove(0);
            [edge.from.point, edge.to.point].map(|point| point.map(|n| n / UNIT))
        };
        assert_eq!(ends(vec![turned(90, false)]), [[60, 0], [40, 100]]);
        assert_eq!(ends(vec![turned(90, true)]), [[60, 100], [40, 0]]);
        let group = |flip_horizontal, flip_vertical| Shape {
            kind: ShapeKind::Group,
            transform: at([0, 0, 200, 200]).map(|it| Transform {
                child: Some(([0, 0], it.size)),
                flip_horizontal,
                flip_vertical,
                ..it
            }),
            ..Shape::default()
        };
        let inside = |line| Shape {
            parent: Some(0),
            ..line
        };
        assert_eq!(
            ends(vec![group(true, false), inside(turned(0, false))]),
            [[200, 40], [100, 60]]
        );
        assert_eq!(
            ends(vec![group(true, false), inside(turned(90, false))]),
            [[140, 0], [160, 100]]
        );
        assert_eq!(
            ends(vec![group(false, true), inside(turned(90, false))]),
            [[60, 200], [40, 100]]
        );
        assert_eq!(
            ends(vec![group(true, true), inside(turned(0, true))]),
            [[100, 160], [200, 140]]
        );
    }

    #[test]
    fn a_plain_line_that_touches_nothing_is_a_divider() {
        let plain = |id: &str, end| Shape {
            arrow: Arrow::None,
            geometry: Some("line".into()),
            ..line(id, [100, 100], end)
        };
        let found = connect(vec![
            boxed("1", [0, 0, 10, 10]),
            plain("2", [300, 100]),
            boxed("3", [400, 100, 10, 10]),
            plain("4", [400, 100]),
            attached(plain("5", [300, 100]), "1", ""),
        ]);
        let nodes: Vec<_> = found
            .nodes
            .iter()
            .map(|node| (&*node.id, node.kind))
            .collect();
        assert_eq!(
            nodes,
            [
                ("1", NodeKind::Shape),
                ("2", NodeKind::Divider),
                ("3", NodeKind::Shape)
            ]
        );
        assert_eq!(found.nodes[1].geometry.as_deref(), Some("line"));
        assert_eq!(found.nodes[1].bbox, [100, 100, 200, 0].map(|n| n * UNIT));
        let edges: Vec<_> = found
            .edges
            .iter()
            .map(|edge| (&*edge.id, edge.arrow))
            .collect();
        assert_eq!(edges, [("4", Arrow::None), ("5", Arrow::None)]);
    }

    #[test]
    fn a_line_without_a_position_keeps_its_stored_ends() {
        let found = connect(vec![
            boxed("1", [0, 0, 10, 10]),
            Shape {
                transform: None,
                ..attached(line("2", [0, 0], [0, 0]), "1", "")
            },
        ]);
        assert_eq!(found.codes, [WarningCode::PositionMissing]);
        let edge = &found.edges[0];
        assert_eq!(edge.from.node.as_deref(), Some("1"));
        assert_eq!(snapped(&edge.to), Vec::<&str>::new());
        assert_eq!(edge.to.point, [0, 0]);
    }

    fn drawn(geometry: &str, place: [i64; 4], change: impl Fn(&mut Transform)) -> Vec<Shape> {
        let mut shape = boxed("a", place);
        shape.geometry = Some(geometry.into());
        change(shape.transform.as_mut().unwrap());
        vec![shape]
    }

    #[test]
    fn distance_goes_to_the_drawn_outline() {
        let place = [0, 0, 200, 100];
        let same = |_: &mut Transform| {};
        let flip = |it: &mut Transform| it.flip_vertical = true;
        let turn = |it: &mut Transform| it.rotation = 90 * 60_000;
        let hit = |shapes, point| !hits(shapes, point).is_empty();
        assert!(hit(drawn("rect", place, same), [205, 105]));
        for geometry in [
            "ellipse",
            "flowChartConnector",
            "diamond",
            "flowChartDecision",
        ] {
            assert!(!hit(drawn(geometry, place, same), [5, 5]), "{geometry}");
            assert!(hit(drawn(geometry, place, same), [208, 50]), "{geometry}");
            assert!(hit(drawn(geometry, place, same), [100, 108]), "{geometry}");
            assert!(hit(drawn(geometry, place, turn), [100, -58]), "{geometry}");
            assert!(!hit(drawn(geometry, place, turn), [5, 50]), "{geometry}");
        }
        // Between the diamond and the ellipse around it.
        assert!(hit(drawn("ellipse", place, same), [35, 20]));
        assert!(!hit(drawn("diamond", place, same), [35, 20]));
        for geometry in ["triangle", "flowChartExtract"] {
            assert!(hit(drawn(geometry, place, same), [2, 98]), "{geometry}");
            assert!(!hit(drawn(geometry, place, same), [2, 2]), "{geometry}");
            assert!(hit(drawn(geometry, place, flip), [2, 2]), "{geometry}");
            assert!(!hit(drawn(geometry, place, flip), [2, 98]), "{geometry}");
        }
        assert!(hit(drawn("flowChartMerge", place, same), [2, 2]));
        assert!(!hit(drawn("flowChartMerge", place, same), [2, 98]));
        assert!(hit(drawn("rtTriangle", place, same), [2, 2]));
        assert!(!hit(drawn("rtTriangle", place, same), [198, 2]));
        assert!(hit(
            drawn("rtTriangle", place, |it| it.flip_horizontal = true),
            [198, 2]
        ));
        assert!(hit(drawn("rect", [0, 0, 0, 0], same), [5, 5]));
        assert!(!hit(drawn("rect", [0, 0, 0, 0], same), [9, 9]));
        assert!(!hit(drawn("rect", [0, 0, 100, 0], same), [200, 0]));
        assert!(!hit(drawn("ellipse", [0, 0, 100, 0], same), [200, 0]));
        assert!(hit(drawn("ellipse", [0, 0, 100, 0], same), [105, 0]));
    }

    #[test]
    fn matching_stops_at_the_limit() {
        let shapes = || {
            vec![
                boxed("1", [0, 0, 10, 10]),
                boxed("2", [100, 0, 10, 10]),
                line("3", [10, 5], [100, 5]),
                line("4", [10, 5], [100, 5]),
                attached(line("5", [10, 5], [100, 5]), "1", "2"),
            ]
        };
        let mut left = 3;
        let found = connect_with(shapes(), &mut left);
        assert_eq!(found.codes, [WarningCode::TooManyComparisons]);
        let via: Vec<_> = found.edges.iter().map(|edge| edge.from.via).collect();
        assert_eq!(via, [EndVia::Snapped, EndVia::Unresolved, EndVia::Attached]);
        let mut left = 4;
        assert_eq!(connect_with(shapes(), &mut left).codes, []);
        assert_eq!(left, 0);

        let named = || vec![blank("1", [0, 0, 10, 10]), text_box("2", [0, 0, 10, 10])];
        let found = connect_with(named(), &mut 0);
        assert_eq!(found.codes, [WarningCode::TooManyComparisons]);
        assert_eq!(found.nodes[0].label, None);
        assert_eq!(connect_with(named(), &mut 1).codes, []);
    }

    fn extreme() -> impl Strategy<Value = i64> {
        prop_oneof![
            any::<i64>(),
            -200_000..200_000_i64,
            Just(0),
            Just(i64::MIN),
            Just(i64::MAX)
        ]
    }

    fn any_shape() -> impl Strategy<Value = Shape> {
        let kind = prop_oneof![
            Just(ShapeKind::Shape),
            Just(ShapeKind::Connector),
            Just(ShapeKind::Picture),
            Just(ShapeKind::Group)
        ];
        let geometry = prop_oneof![
            Just(None),
            Just(Some("ellipse")),
            Just(Some("diamond")),
            Just(Some("triangle")),
            Just(Some("line"))
        ];
        let fill = prop_oneof![Just(None), Just(Some(Fill::Own)), Just(Some(Fill::Group))];
        let place = (
            [extreme(), extreme()],
            [extreme(), extreme()],
            extreme(),
            any::<[bool; 2]>(),
        );
        let child = proptest::option::of(([extreme(), extreme()], [extreme(), extreme()]));
        (
            kind,
            geometry,
            fill,
            place,
            child,
            any::<bool>(),
            0..12_u8,
            0..12_u8,
        )
            .prop_map(
                |(
                    kind,
                    geometry,
                    fill,
                    (offset, size, rotation, flips),
                    child,
                    text,
                    start,
                    end,
                )| Shape {
                    kind,
                    geometry: geometry.map(String::from),
                    fill,
                    text: if text { "a".into() } else { String::new() },
                    transform: Some(Transform {
                        offset,
                        size,
                        child,
                        rotation,
                        flip_horizontal: flips[0],
                        flip_vertical: flips[1],
                    }),
                    start: (start < 6).then(|| start.to_string()),
                    end: (end < 6).then(|| end.to_string()),
                    ..Shape::default()
                },
            )
    }

    /// Coordinates near each other, but anywhere up to the largest that a float can hold exactly.
    fn far_away() -> impl Strategy<Value = i64> {
        prop_oneof![
            Just(0),
            -(1_i64 << 50)..(1 << 50),
            Just(1 << 50),
            Just(-(1 << 50))
        ]
    }

    proptest! {
        #[test]
        fn any_drawing_gives_a_consistent_graph(mut shapes in proptest::collection::vec(any_shape(), 1..10)) {
            for (index, shape) in shapes.iter_mut().enumerate() {
                shape.id = index.to_string();
            }
            for index in 1..shapes.len() {
                shapes[index].parent = (shapes[index - 1].kind == ShapeKind::Group).then(|| index - 1);
            }
            let count = shapes.len();
            let found = connect(shapes);
            prop_assert_eq!(found.nodes.len() + found.edges.len(), count);
            let exists = |id: &String| found.nodes.iter().any(|node| node.id == *id);
            for end in found.edges.iter().flat_map(|edge| [&edge.from, &edge.to]) {
                prop_assert!(end.node.iter().chain(&end.candidates).all(exists));
                prop_assert_eq!(end.node.is_none(), end.via == EndVia::Unresolved);
                prop_assert_eq!(end.candidates.first(), end.node.as_ref().filter(|_| end.via == EndVia::Snapped));
            }
            for node in &found.nodes {
                prop_assert!(node.label.iter().all(|label| exists(&label.node)));
            }
        }

        /// Compares with whole numbers, which have no rounding.
        #[test]
        fn a_loose_end_takes_the_nearest_then_smallest_then_first(
            origin in [far_away(), far_away()],
            places in proptest::collection::vec(([-9..9_i64, -9..9_i64], [0..9_i64, 0..9_i64]), 1..5),
        ) {
            const STEP: i64 = 30_000;
            let shapes: Vec<_> = places.iter().enumerate().map(|(index, (offset, size))| {
                let transform = Transform {
                    offset: [origin[0] + offset[0] * STEP, origin[1] + offset[1] * STEP],
                    size: size.map(|n| n * STEP),
                    ..Transform::default()
                };
                Shape { transform: Some(transform), ..blank(&index.to_string(), [0; 4]) }
            }).collect();
            let mut expected: Vec<_> = places.iter().enumerate().filter_map(|(index, (offset, size))| {
                let gap = |axis: usize| (offset[axis]).max(-(offset[axis] + size[axis])).max(0);
                let distance = gap(0) * gap(0) + gap(1) * gap(1);
                (distance * STEP * STEP <= 91_440 * 91_440).then(|| (distance, size[0] * size[1], index))
            }).collect();
            expected.sort_unstable();
            let expected: Vec<_> = expected.iter().map(|it| it.2.to_string()).collect();
            let transform = Transform {
                offset: [origin[0] - 1_000_000, origin[1] - 1_000_000],
                size: [1_000_000; 2],
                ..Transform::default()
            };
            let mut all = shapes;
            all.push(Shape { transform: Some(transform), ..line("line", [0, 0], [0, 0]) });
            let edge = one_edge(all);
            prop_assert_eq!(edge.to.point, origin);
            prop_assert_eq!(snapped(&edge.to), expected);
        }

        #[test]
        fn distance_to_an_ellipse(x in 0.0..300_000.0_f64, y in 0.0..300_000.0_f64, a in 1.0..200_000.0_f64, b in 1.0..200_000.0_f64) {
            let found = ellipse_distance_squared([x, y], [a, b]).sqrt();
            if (x / a).powi(2) + (y / b).powi(2) <= 1.0 {
                prop_assert_eq!(found, 0.0);
            } else {
                let nearest = (0..=20_000).map(|step| {
                    let (sin, cos) = (f64::from(step) / 20_000.0 * std::f64::consts::FRAC_PI_2).sin_cos();
                    (x - a * cos).hypot(y - b * sin)
                }).fold(f64::INFINITY, f64::min);
                // A tenth of a percent of the distance for snapping.
                prop_assert!((found - nearest).abs() < 100.0, "{} {}", found, nearest);
            }
        }
    }
}
