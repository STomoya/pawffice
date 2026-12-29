use std::collections::{BTreeMap, BTreeSet};

use crate::position::Frame;
use crate::{
    Arrow, Drawing, Edge, EdgeKind, EdgeOrigin, End, EndVia, Fill, Label, LabelVia, Node, NodeKind,
    Shape, ShapeKind, Warning, WarningCode,
};

/// How far a loose end can be from a shape: 0.1 inch.
const NEAR: f64 = 91_440.0;
/// Keeps the output of a hostile drawing small, where every end is near every shape.
const MAX_CANDIDATES: usize = 5;
/// A taller text box is a paragraph and not a label: 0.9 inch.
const MAX_LABEL_HEIGHT: f64 = 9.0 * NEAR;
/// Between a block arrow and the shape in front of it.
const MAX_GAP: f64 = 3.0 * NEAR;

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

        let label = |index: usize, via| {
            Some(Label {
                text: self.shapes.get(index)?.text.clone(),
                node: ids.get(index)?.clone(),
                via,
            })
        };
        let with_text = self.groups_with_text();
        let mut edges = Vec::new();
        let mut lines = Vec::new();
        let mut ends = BTreeSet::new();
        let mut dividers = BTreeSet::new();
        let mut missing = 0;
        for (index, ((shape, id), frame)) in self.shapes.iter().zip(ids).zip(&frames).enumerate() {
            if !shape.is_line() {
                let edge = frame.as_ref().and_then(|frame| {
                    let edge = matcher.block_arrow(index, frame, ids);
                    edge.or_else(|| matcher.speech_bubble(index, frame, ids))
                });
                edges.extend(edge);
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
            let is_loose = attached == [None, None];
            let is_plain = shape.arrow == Arrow::None;
            let is_in_drawing = |group| is_loose || !with_text.contains(&group);
            if is_plain && shape.parent.is_some_and(is_in_drawing) {
                dividers.insert(index);
                continue;
            }
            let near = match points {
                Some(points) if attached.contains(&None) => matcher.near(points),
                _ => Default::default(),
            };
            let found = zip2(attached, near.each_ref().map(|near| near.first().copied()))
                .map(|(attached, near)| attached.or(near));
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
            let is_unattached_line = is_plain && is_loose;
            if is_unattached_line && found[0] == found[1] {
                dividers.insert(index);
                continue;
            }
            ends.extend(found.into_iter().flatten());
            if let (Some(points), false) = (points, is_unattached_line) {
                lines.push(Line {
                    edge: edges.len(),
                    points,
                    ends: found,
                });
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

        for (edge, text_box) in matcher.labels(&frames, &lines, |index| {
            names.contains_key(&index) || ends.contains(&index)
        }) {
            if let Some(edge) = edges.get_mut(edge) {
                edge.label = label(text_box, LabelVia::Nearby);
            }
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
            let name = labels.get(&index);
            nodes.push(Node {
                id: id.clone(),
                kind,
                geometry: shape.geometry.clone(),
                text: shape.text.clone(),
                struck: shape.struck.clone(),
                parent: shape.parent.and_then(|parent| ids.get(parent)).cloned(),
                bbox: position.bbox,
                rotation: position.rotation,
                label: name.and_then(|&&name| label(name, LabelVia::Overlap)),
                rows: shape.rows.clone(),
                image_hash: None,
                chart: None,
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
            let message =
                "too many shapes to match all arrows, names and labels by position".to_owned();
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

    fn groups_with_text(&self) -> BTreeSet<usize> {
        let mut groups = BTreeSet::new();
        for shape in &self.shapes {
            let has_text = match shape.kind {
                ShapeKind::Table | ShapeKind::Chart | ShapeKind::SmartArt => true,
                _ => !shape.text.trim().is_empty(),
            };
            let mut parent = shape.parent.filter(|_| has_text);
            while let Some(group) = parent.filter(|&group| groups.insert(group)) {
                parent = self.shapes.get(group).and_then(|group| group.parent);
            }
        }
        groups
    }

    pub(crate) fn is_visible(&self, shape: &Shape) -> bool {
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
    fn is_block_arrow(&self) -> bool {
        let geometry = self.geometry.as_deref().unwrap_or_default();
        self.kind == ShapeKind::Shape && geometry.contains("Arrow")
    }

    /// Tail and head in units of `Outline::half`. `None` for other shapes and for arrows with a bend.
    fn block_arrow_ends(&self) -> Option<[[f64; 2]; 2]> {
        const LEFT: [f64; 2] = [-1.0, 0.0];
        const RIGHT: [f64; 2] = [1.0, 0.0];
        const TOP: [f64; 2] = [0.0, -1.0];
        const BOTTOM: [f64; 2] = [0.0, 1.0];
        match self.geometry.as_deref()? {
            _ if self.kind != ShapeKind::Shape => None,
            "rightArrow" | "stripedRightArrow" | "notchedRightArrow" | "leftRightArrow" => {
                Some([LEFT, RIGHT])
            }
            "leftArrow" => Some([RIGHT, LEFT]),
            "upArrow" => Some([BOTTOM, TOP]),
            "downArrow" | "upDownArrow" => Some([TOP, BOTTOM]),
            _ => None,
        }
    }

    /// Connectors, and shapes that are drawn like one and have no text that would get lost.
    fn is_line(&self) -> bool {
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

/// An edge that can have a label.
struct Line {
    /// Position in the list of edges.
    edge: usize,
    points: [[f64; 2]; 2],
    /// Positions in `Drawing::shapes`.
    ends: [Option<usize>; 2],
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

    /// A block arrow with a different shape at each end.
    fn block_arrow(&mut self, index: usize, frame: &Frame, ids: &[String]) -> Option<Edge> {
        let shape = self.drawing.shapes.get(index)?;
        let ends = shape.block_arrow_ends()?;
        let outline = Outline::new(frame, None);
        let half = outline.half.map(f64::abs);
        let is_upright = ends[0][0] == 0.0;
        let (length, width) = match is_upright {
            true => (2.0 * half[1], 2.0 * half[0]),
            false => (2.0 * half[0], 2.0 * half[1]),
        };
        if !self.drawing.is_visible(shape) || length <= 0.0 || !self.may_compare(self.targets.len())
        {
            return None;
        }
        let [tail, head] = ends.map(|end| outline.point(end));
        let forward = zip2(tail, head).map(|(tail, head)| (head - tail) / length);
        let ahead = |point, direction| {
            let mut found = Vec::new();
            for target in &self.targets {
                let shape = self.drawing.shapes.get(target.index);
                if target.index == index || shape.is_none_or(Shape::is_block_arrow) {
                    continue;
                }
                let Some([start, end]) = target.outline.span_on(point, direction) else {
                    continue;
                };
                // Rounding must not decide whether a shape touches the arrow.
                let is_ahead = end > 1.0 && start > -length / 2.0 && start <= MAX_GAP + 1.0;
                if is_ahead && 2.0 * target.outline.width_across(direction) + 1.0 >= width {
                    let gap = if start <= NEAR + 1.0 { 0.0 } else { start };
                    found.push((gap, target.area, target.index));
                }
            }
            nearest(found)
        };
        let from = ahead(tail, forward.map(|side| -side));
        let to = ahead(head, forward);
        // One shape cannot be in both, because each reaches under less than half of the arrow.
        if from.is_empty() || to.is_empty() {
            return None;
        }
        let id = ids.get(index)?;
        let is_double = matches!(
            shape.geometry.as_deref(),
            Some("leftRightArrow" | "upDownArrow")
        );
        Some(Edge {
            id: id.clone(),
            kind: EdgeKind::Connects,
            origin: EdgeOrigin::BlockArrow,
            arrow: if is_double {
                Arrow::Both
            } else {
                Arrow::Forward
            },
            label: (!shape.text.trim().is_empty()).then(|| Label {
                text: shape.text.clone(),
                node: id.clone(),
                via: LabelVia::Own,
            }),
            from: End::snapped(tail, from, ids),
            to: End::snapped(head, to, ids),
        })
    }

    /// A speech bubble with a shape at the tip of its pointer.
    fn speech_bubble(&mut self, index: usize, frame: &Frame, ids: &[String]) -> Option<Edge> {
        let shapes = &self.drawing.shapes;
        let shape = shapes.get(index)?;
        let pointer = shape.pointer.filter(|_| shape.kind == ShapeKind::Shape)?;
        let bubble = Outline::new(frame, shape.geometry.as_deref());
        let tip = bubble.point(pointer.map(|side| side as f64 / 50_000.0));
        if !self.drawing.is_visible(shape)
            || bubble.contains(tip)
            || !self.may_compare(self.targets.len())
        {
            return None;
        }
        let (mut found, mut behind) = (Vec::new(), Vec::new());
        for target in &self.targets {
            let distance = target.outline.distance_squared(tip);
            let other = shapes.get(target.index)?;
            let is_near = distance <= NEAR * NEAR;
            if target.index == index || other.pointer.is_some() || !is_near {
                continue;
            }
            let is_behind = target.area > bubble.area() && target.outline.contains(bubble.center);
            let place = (distance, target.area, target.index);
            match other.kind {
                _ if !is_behind => found.push(place),
                // Such as a map with notes on it.
                ShapeKind::Picture => behind.push(place),
                _ => {}
            }
        }
        if found.is_empty() {
            found = behind;
        }
        let found = nearest(found);
        found.first()?;
        let id = ids.get(index)?;
        Some(Edge {
            id: id.clone(),
            kind: EdgeKind::PointsAt,
            origin: EdgeOrigin::Callout,
            arrow: Arrow::Forward,
            label: None,
            from: End {
                node: Some(id.clone()),
                via: EndVia::Attached,
                point: bubble.center.map(|value| value.round() as i64),
                candidates: Vec::new(),
            },
            to: End::snapped(tip, found, ids),
        })
    }

    /// Edges with the text box that says what they mean, at most one for each.
    fn labels(
        &mut self,
        frames: &[Option<Frame>],
        lines: &[Line],
        is_used: impl Fn(usize) -> bool,
    ) -> Vec<(usize, usize)> {
        let shapes = &self.drawing.shapes;
        let is_blank = |shape: &Shape| shape.text.trim().is_empty();
        let outline = |index: usize| Some(Outline::new(frames.get(index)?.as_ref()?, None));
        let block_arrows: Vec<_> = (0..)
            .zip(shapes)
            .filter(|(_, shape)| shape.is_block_arrow())
            .filter_map(|(index, _)| outline(index))
            .collect();
        let is_panel = |target: &&Target| {
            let shape = shapes.get(target.index);
            shape.is_some_and(|it| it.kind == ShapeKind::Shape && is_blank(it))
        };
        let mut found: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
        for (index, shape) in shapes.iter().enumerate() {
            let Some(text) = outline(index) else { continue };
            if shape.kind != ShapeKind::Shape
                || is_blank(shape)
                || shape.placeholder.is_some()
                || self.drawing.is_visible(shape)
                || is_used(index)
                || 2.0 * text.half[1].abs() > MAX_LABEL_HEIGHT
            {
                continue;
            }
            if !self.may_compare(lines.len()) {
                break;
            }
            let distances = lines.iter().filter_map(|line| {
                let (distance, is_beside) = text.distance_to_line(line.points)?;
                Some((distance, is_beside, line))
            });
            let nearest = distances.min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((distance, true, line)) = nearest else {
                continue;
            };
            if !self.may_compare(block_arrows.len() + self.targets.len()) {
                break;
            }
            let is_heading_of = |end: &Option<usize>| {
                let end = end.and_then(outline);
                end.is_some_and(|end| text.is_heading_of(&end))
            };
            let is_only_crossed = |panel: &Target| {
                panel.area > text.area()
                    && panel.outline.contains(text.center)
                    && !line.points.iter().any(|&end| panel.outline.contains(end))
            };
            if block_arrows.iter().any(|arrow| text.overlaps(arrow))
                || line.ends.iter().any(is_heading_of)
                || self.targets.iter().filter(is_panel).any(is_only_crossed)
            {
                continue;
            }
            let best = found.entry(line.edge).or_insert((distance, index));
            if distance < best.0 {
                *best = (distance, index);
            }
        }
        let found = found.into_iter();
        found.map(|(edge, (_, index))| (edge, index)).collect()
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
        found.map(nearest)
    }
}

/// From distance, area and position in `Drawing::shapes`.
fn nearest(mut found: Vec<(f64, f64, usize)>) -> Vec<usize> {
    found.sort_by(|a, b| {
        let by_area = || a.1.total_cmp(&b.1);
        a.0.total_cmp(&b.0).then_with(by_area).then(a.2.cmp(&b.2))
    });
    found.truncate(MAX_CANDIDATES);
    found.into_iter().map(|(_, _, index)| index).collect()
}

impl End {
    /// `found` has positions in `Drawing::shapes`, best first.
    fn snapped(point: [f64; 2], found: Vec<usize>, ids: &[String]) -> Self {
        let ids = found
            .into_iter()
            .filter_map(|index| ids.get(index).cloned());
        let candidates: Vec<_> = ids.collect();
        Self {
            node: candidates.first().cloned(),
            via: EndVia::Snapped,
            point: point.map(|value| value.round() as i64),
            candidates,
        }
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
            Some("ellipse" | "flowChartConnector" | "wedgeEllipseCallout" | "cloudCallout") => None,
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

    /// Undoes the rotation.
    fn turn_back(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [x * self.cos + y * self.sin, y * self.cos - x * self.sin]
    }

    /// Where a line from this point enters and leaves the shape. `direction` has a length of 1.
    // shortcut: every shape counts as a rectangle, use the corners when block arrows need more.
    fn span_on(&self, point: [f64; 2], direction: [f64; 2]) -> Option<[f64; 2]> {
        let point = self.turn_back([point[0] - self.center[0], point[1] - self.center[1]]);
        let sides = zip3(point, self.turn_back(direction), self.half);
        let (mut start, mut end) = (f64::NEG_INFINITY, f64::INFINITY);
        for (position, step, half) in sides {
            let half = half.abs();
            if step.abs() > 1e-9 {
                let (one, other) = ((-half - position) / step, (half - position) / step);
                start = start.max(one.min(other));
                end = end.min(one.max(other));
            } else if position.abs() > half {
                return None;
            }
        }
        (start <= end).then_some([start, end])
    }

    /// At a right angle to the direction.
    fn width_across(&self, direction: [f64; 2]) -> f64 {
        let [x, y] = self.turn_back(direction);
        2.0 * (self.half[0] * y).abs() + 2.0 * (self.half[1] * x).abs()
    }

    /// 0 inside, and infinite when it is clear that the point is not near.
    fn distance_squared(&self, [x, y]: [f64; 2]) -> f64 {
        let [center_x, center_y] = self.center;
        let [x, y] = self.turn_back([x - center_x, y - center_y]);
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

    /// For a line that touches the shape, or nearly does: how far it is from the center, squared,
    /// and whether the center is beside the line and not beyond one of its ends.
    // shortcut: a bent connector counts as straight, use its real path when labels miss it.
    fn distance_to_line(&self, line: [[f64; 2]; 2]) -> Option<(f64, bool)> {
        let (distance, along) = segment_distance_squared(self.center, line);
        let is_beside = 0.0 < along && along < 1.0;
        self.is_near_line(line).then_some((distance, is_beside))
    }

    /// For a rectangle.
    fn is_near_line(&self, line: [[f64; 2]; 2]) -> bool {
        let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let corners = corners.map(|corner| self.point(corner));
        let to_line = corners.map(|corner| segment_distance_squared(corner, line).0);
        let to_ends = line.map(|end| self.distance_squared(end));
        // Rounding must not put a text box out of reach.
        let near = (NEAR + 1.0) * (NEAR + 1.0);
        if to_line.iter().chain(&to_ends).any(|&it| it <= near) {
            return true;
        }
        // Both ends and all corners are far away when the line crosses the middle.
        let [first, second, third, fourth] = corners;
        let crosses = |other| are_crossing(line, other);
        crosses([first, third]) || crosses([second, fourth])
    }

    fn area(&self) -> f64 {
        4.0 * (self.half[0] * self.half[1]).abs()
    }

    /// Half of the size of the upright box around the shape.
    fn reach(&self) -> [f64; 2] {
        let [x, y] = self.half.map(f64::abs);
        let (sin, cos) = (self.sin.abs(), self.cos.abs());
        [x * cos + y * sin, x * sin + y * cos]
    }

    /// Width and height that the upright boxes around both share, negative when there is a gap.
    fn shared(&self, other: &Self) -> [f64; 2] {
        let sides = zip3(self.center, other.center, zip2(self.reach(), other.reach()));
        sides.map(|(center, other_center, (reach, other_reach))| {
            let end = (center + reach).min(other_center + other_reach);
            let start = (center - reach).max(other_center - other_reach);
            end - start
        })
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.shared(other).iter().all(|&side| side >= 0.0)
    }

    /// Compares the upright boxes around both.
    fn covers_half_of(&self, other: &Self) -> bool {
        let [width, height] = self.shared(other).map(|side| side.max(0.0));
        let [full_width, full_height] = other.reach().map(|reach| 2.0 * reach);
        2.0 * width * height >= full_width * full_height
    }

    /// Directly above or below the other shape, with most of its width.
    fn is_heading_of(&self, other: &Self) -> bool {
        let [width, height] = self.shared(other);
        width > self.reach()[0] && height.abs() <= NEAR / 2.0
    }
}

fn are_crossing(one: [[f64; 2]; 2], other: [[f64; 2]; 2]) -> bool {
    let are_apart = |[start, end]: [[f64; 2]; 2], points: [[f64; 2]; 2]| {
        let [first, second] = points.map(|point| {
            (end[0] - start[0]) * (point[1] - start[1])
                - (end[1] - start[1]) * (point[0] - start[0])
        });
        first <= 0.0 && second >= 0.0 || first >= 0.0 && second <= 0.0
    };
    are_apart(one, other) && are_apart(other, one)
}

/// Also returns where the nearest point is, from 0 at the start to 1 at the end.
fn segment_distance_squared([x, y]: [f64; 2], [start, end]: [[f64; 2]; 2]) -> (f64, f64) {
    let (side_x, side_y) = (end[0] - start[0], end[1] - start[1]);
    let (from_x, from_y) = (x - start[0], y - start[1]);
    let length = side_x * side_x + side_y * side_y;
    let along = match length > 0.0 {
        true => ((from_x * side_x + from_y * side_y) / length).clamp(0.0, 1.0),
        false => 0.0,
    };
    let (off_x, off_y) = (from_x - along * side_x, from_y - along * side_y);
    (off_x * off_x + off_y * off_y, along)
}

fn polygon_distance_squared(
    [x, y]: [f64; 2],
    corners: impl Iterator<Item = [f64; 2]> + Clone,
) -> f64 {
    let mut distance = f64::INFINITY;
    let (mut is_left, mut is_right) = (true, true);
    let next = corners.clone().skip(1).chain(corners.clone().take(1));
    for (start, end) in corners.zip(next) {
        let cross = (end[0] - start[0]) * (y - start[1]) - (end[1] - start[1]) * (x - start[0]);
        is_left &= cross < 0.0;
        is_right &= cross > 0.0;
        distance = distance.min(segment_distance_squared([x, y], [start, end]).0);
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
    // The nearest point is at the root of a falling curve, with a formula too long to be useful.
    // Starting below the root, Newton's method comes closer with each step and never goes past it.
    let (square_x, square_y) = (half_x * half_x, half_y * half_y);
    let start_x = half_x * x - square_x;
    let mut root = start_x.max(half_y * y - square_y).max(0.0);
    for _ in 0..32 {
        let (sum_x, sum_y) = (root + square_x, root + square_y);
        let (part_x, part_y) = (half_x * x / sum_x, half_y * y / sum_y);
        let (part_x, part_y) = (part_x * part_x, part_y * part_y);
        let step = (part_x + part_y - 1.0) / (2.0 * (part_x / sum_x + part_y / sum_y));
        root += step;
        if step <= root * 1e-9 {
            break;
        }
    }
    let (off_x, off_y) = (x * root / (root + square_x), y * root / (root + square_y));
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

    fn plain(line: Shape) -> Shape {
        Shape {
            arrow: Arrow::None,
            ..line
        }
    }

    fn within(group: usize, shape: Shape) -> Shape {
        Shape {
            parent: Some(group),
            ..shape
        }
    }

    fn group(id: &str) -> Shape {
        Shape {
            kind: ShapeKind::Group,
            fill: None,
            ..blank(id, [0, 0, 500, 100])
        }
    }

    fn edge_ids(shapes: Vec<Shape>) -> Vec<String> {
        let found = connect(shapes);
        let divider = |id: &String| {
            let node = found.nodes.iter().find(|node| node.id == *id);
            node.is_some_and(|node| node.kind == NodeKind::Divider)
        };
        let lines = ["attached", "loose", "arrow"].map(String::from);
        let ids: Vec<_> = found.edges.iter().map(|edge| edge.id.clone()).collect();
        assert!(lines.iter().all(|id| ids.contains(id) != divider(id)));
        ids
    }

    #[test]
    fn plain_lines_in_a_group_without_text_are_part_of_a_drawing() {
        let shapes = |text: Shape| {
            vec![
                group("outer"),
                within(0, group("inner")),
                within(1, blank("1", [0, 0, 10, 10])),
                within(1, blank("2", [100, 0, 10, 10])),
                text,
                within(
                    1,
                    attached(plain(line("attached", [10, 5], [100, 5])), "1", "2"),
                ),
                within(1, plain(line("loose", [10, 5], [100, 5]))),
                within(1, line("arrow", [10, 5], [100, 5])),
            ]
        };
        let place = [300, 50, 10, 10];
        assert_eq!(edge_ids(shapes(boxed("text", place))), ["arrow"]);
        assert_eq!(edge_ids(shapes(within(0, boxed("text", place)))), ["arrow"]);
        let both = ["attached", "arrow"];
        assert_eq!(edge_ids(shapes(within(1, boxed("text", place)))), both);
        let table = Shape {
            kind: ShapeKind::Table,
            ..blank("text", place)
        };
        assert_eq!(edge_ids(shapes(within(1, table))), both);
        let mut deeper = shapes(within(1, group("deeper")));
        deeper.insert(5, within(4, boxed("text", place)));
        assert_eq!(edge_ids(deeper), both);
    }

    #[test]
    fn a_plain_loose_line_along_one_shape_is_a_divider() {
        let shapes = |end| {
            vec![
                boxed("1", [0, 0, 100, 10]),
                boxed("b", [200, 0, 10, 10]),
                plain(line("loose", [0, 15], [end, 15])),
                attached(plain(line("attached", [0, 15], [100, 15])), "1", ""),
                line("arrow", [0, 15], [100, 15]),
            ]
        };
        assert_eq!(edge_ids(shapes(100)), ["attached", "arrow"]);
        assert_eq!(edge_ids(shapes(200)), ["loose", "attached", "arrow"]);
    }

    /// Labels of the arrows, by the ID of the arrow, between two shapes that are 300 apart.
    fn labels(more: Vec<Shape>) -> Vec<(String, String)> {
        let mut shapes = vec![
            boxed("1", [0, 0, 100, 100]),
            boxed("2", [400, 0, 100, 100]),
            line("ab", [100, 50], [400, 50]),
        ];
        shapes.extend(more);
        let found = connect(shapes);
        assert_eq!(found.codes, []);
        let labels = found.edges.into_iter().filter_map(|edge| {
            let label = edge.label?;
            assert_eq!(label.via, LabelVia::Nearby);
            assert_eq!(label.text, format!("text {}", label.node));
            Some((edge.id, label.node))
        });
        labels.collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        let owned = |&(edge, label): &(&str, &str)| (edge.to_owned(), label.to_owned());
        expected.iter().map(owned).collect()
    }

    #[test]
    fn a_text_box_next_to_an_arrow_is_its_label() {
        let on_the_line = [200, 40, 100, 20];
        for place in [
            on_the_line,
            [200, 20, 100, 20],
            [200, 60, 100, 20],
            // Over both ends.
            [90, 30, 320, 20],
            [200, 5, 100, 90],
        ] {
            assert_eq!(
                labels(vec![text_box("t", place)]),
                pairs(&[("ab", "t")]),
                "{place:?}"
            );
        }
        for place in [
            [200, 19, 100, 20],
            [200, 61, 100, 20],
            [200, 5, 100, 91],
            // The center is beside the start.
            [40, 30, 100, 20],
        ] {
            assert_eq!(labels(vec![text_box("t", place)]), [], "{place:?}");
        }
        for other in [
            boxed("t", on_the_line),
            Shape {
                text: " \n".into(),
                ..text_box("t", on_the_line)
            },
            Shape {
                placeholder: Some(crate::Placeholder {
                    kind: "body".into(),
                    index: "1".into(),
                }),
                ..text_box("t", on_the_line)
            },
            Shape {
                kind: ShapeKind::Table,
                ..text_box("t", on_the_line)
            },
        ] {
            assert_eq!(labels(vec![other.clone()]), [], "{other:?}");
        }
    }

    #[test]
    fn a_wide_text_box_has_to_be_near_the_arrow_too() {
        let found = |y| {
            labels(vec![
                line("steep", [0, 500], [100, 600]),
                text_box("t", [-200, y, 400, 20]),
            ])
        };
        assert_eq!(found(610), pairs(&[("steep", "t")]));
        assert_eq!(found(611), []);
        // The nearest point is a corner of the text box.
        let corner = |x| {
            labels(vec![
                line("steep", [0, 500], [100, 600]),
                text_box("t", [x, 500, 40, 40]),
            ])
        };
        assert_eq!(corner(54), pairs(&[("steep", "t")]));
        assert_eq!(corner(55), []);
    }

    #[test]
    fn a_label_can_be_turned() {
        let turned = |place: [i64; 4], degrees: i64| Shape {
            transform: at(place).map(|transform| Transform {
                rotation: degrees * 60_000,
                ..transform
            }),
            ..text_box("t", place)
        };
        // Drawn from y = -35 to 65, and from y = -61 to 39.
        assert_eq!(
            labels(vec![turned([200, 5, 100, 20], 90)]),
            pairs(&[("ab", "t")])
        );
        assert_eq!(labels(vec![turned([200, -21, 100, 20], 90)]), []);
        assert_eq!(
            labels(vec![turned([200, -20, 100, 20], 90)]),
            pairs(&[("ab", "t")])
        );
    }

    #[test]
    fn a_label_goes_to_the_nearest_arrow() {
        let second = line("second", [100, 80], [400, 80]);
        let found = labels(vec![
            second.clone(),
            text_box("above", [200, 25, 100, 20]),
            text_box("between", [200, 56, 100, 20]),
        ]);
        assert_eq!(found, pairs(&[("ab", "above"), ("second", "between")]));
        // Only the nearer of two text boxes.
        let found = labels(vec![
            text_box("far", [120, 22, 50, 20]),
            text_box("near", [200, 24, 50, 20]),
            text_box("same", [300, 24, 50, 20]),
        ]);
        assert_eq!(found, pairs(&[("ab", "near")]));
        // The nearest arrow ends before the center of the text, so the other one does not get it.
        let short = line("short", [100, 42], [245, 42]);
        assert_eq!(labels(vec![short, text_box("t", [200, 30, 100, 20])]), []);
    }

    #[test]
    fn plain_lines_need_a_stored_end_to_get_a_label() {
        let label = || text_box("t", [200, 80, 100, 20]);
        let below = plain(line("line", [100, 95], [400, 95]));
        assert_eq!(labels(vec![below.clone(), label()]), []);
        let stored = attached(below, "1", "");
        assert_eq!(labels(vec![stored, label()]), pairs(&[("line", "t")]));
    }

    #[test]
    fn text_that_belongs_to_something_else_is_not_a_label() {
        let text = || text_box("7", [200, 30, 100, 20]);
        let block_arrow = |place| Shape {
            geometry: Some("rightArrow".into()),
            ..blank("block", place)
        };
        assert_eq!(labels(vec![block_arrow([250, 10, 100, 20]), text()]), []);
        assert_eq!(
            labels(vec![block_arrow([250, 9, 100, 20]), text()]),
            pairs(&[("ab", "7")])
        );

        // The heading of a panel that the arrow only crosses.
        let panel = |place| blank("panel", place);
        assert_eq!(labels(vec![panel([190, 20, 120, 300]), text()]), []);
        assert_eq!(
            labels(vec![panel([80, 20, 320, 300]), text()]),
            pairs(&[("ab", "7")])
        );
        let dot = panel([245, 35, 10, 10]);
        assert_eq!(labels(vec![text(), dot]), pairs(&[("ab", "7")]));
        let named = boxed("panel", [190, 20, 120, 300]);
        assert_eq!(labels(vec![named, text()]), pairs(&[("ab", "7")]));

        // An arrow is attached to the text itself, so it is a node of the diagram.
        let to_text = attached(line("to", [250, 400], [250, 50]), "", "7");
        assert_eq!(labels(vec![text(), to_text]), []);
    }

    #[test]
    fn a_heading_of_an_end_is_not_a_label() {
        let shapes = |y| {
            vec![
                boxed("c", [100, 400, 200, 100]),
                line("down", [200, 200], [200, 400]),
                text_box("t", [150, y, 100, 20]),
            ]
        };
        assert_eq!(labels(shapes(380)), []);
        assert_eq!(labels(shapes(375)), []);
        assert_eq!(labels(shapes(374)), pairs(&[("down", "t")]));
        // Just more than half of the width, and just less.
        let beside = |width| {
            let mut shapes = shapes(380);
            shapes[1] = line("down", [100, 200], [100, 400]);
            shapes[2] = text_box("t", [30, 380, width, 20]);
            labels(shapes)
        };
        assert_eq!(beside(141), []);
        assert_eq!(beside(139), pairs(&[("down", "t")]));
    }

    fn preset(geometry: &str, id: &str, place: [i64; 4]) -> Shape {
        Shape {
            geometry: Some(geometry.into()),
            ..blank(id, place)
        }
    }

    fn turned(shape: Shape, degrees: i64) -> Shape {
        Shape {
            transform: shape.transform.map(|transform| Transform {
                rotation: degrees * 60_000,
                ..transform
            }),
            ..shape
        }
    }

    /// Edges that are not lines, as in `a > b`.
    fn implied(shapes: Vec<Shape>) -> Vec<String> {
        let count = shapes.len();
        let found = connect(shapes);
        assert_eq!(found.codes, []);
        assert_eq!(found.nodes.len(), count);
        let edges = found.edges.iter().map(|edge| {
            let [from, to] = [&edge.from, &edge.to].map(|end| end.node.as_deref().unwrap());
            let sign = match edge.arrow {
                Arrow::Forward => ">",
                Arrow::Both => "<>",
                other => panic!("{other:?}"),
            };
            format!("{from} {sign} {to}")
        });
        edges.collect()
    }

    #[test]
    fn a_block_arrow_connects_the_shapes_at_its_ends() {
        let arrow = Shape {
            text: " 公開\n".into(),
            ..preset("rightArrow", "arrow", [120, 30, 160, 40])
        };
        let shapes = vec![
            boxed("a", [0, 0, 100, 100]),
            arrow,
            boxed("b", [300, 0, 100, 100]),
            boxed("far", [310, 0, 100, 100]),
        ];
        let found = connect(shapes.clone());
        assert_eq!(found.nodes.len(), 4);
        let end = |points: [i64; 2], nodes: &[&str]| End {
            node: Some(nodes[0].into()),
            via: EndVia::Snapped,
            point: points.map(|value| value * UNIT),
            candidates: nodes.iter().map(|&node| node.into()).collect(),
        };
        let edge = Edge {
            id: "arrow".into(),
            kind: EdgeKind::Connects,
            origin: EdgeOrigin::BlockArrow,
            arrow: Arrow::Forward,
            label: Some(Label {
                text: " 公開\n".into(),
                node: "arrow".into(),
                via: LabelVia::Own,
            }),
            from: end([120, 50], &["a"]),
            to: end([280, 50], &["b", "far"]),
        };
        assert_eq!(found.edges, [edge]);
        let without_text = |mut shape: Shape| {
            shape.text = " ".into();
            shape
        };
        let found = connect(shapes.into_iter().map(without_text).collect());
        assert_eq!(found.edges[0].label, None);
    }

    #[test]
    fn directions_of_block_arrows() {
        let place = [120, 120, 60, 60];
        let sides = || {
            vec![
                boxed("left", [0, 100, 100, 100]),
                boxed("right", [200, 100, 100, 100]),
                boxed("top", [100, 0, 100, 100]),
                boxed("bottom", [100, 200, 100, 100]),
            ]
        };
        let edges = |shape: Shape| {
            let mut shapes = sides();
            shapes.push(shape);
            implied(shapes)
        };
        for (geometry, expected) in [
            ("rightArrow", "left > right"),
            ("stripedRightArrow", "left > right"),
            ("notchedRightArrow", "left > right"),
            ("leftArrow", "right > left"),
            ("upArrow", "bottom > top"),
            ("downArrow", "top > bottom"),
            ("leftRightArrow", "left <> right"),
            ("upDownArrow", "top <> bottom"),
        ] {
            assert_eq!(edges(preset(geometry, "arrow", place)), [expected]);
        }
        for geometry in [
            "bentUpArrow",
            "circularArrow",
            "chevron",
            "homePlate",
            "rect",
        ] {
            assert_eq!(edges(preset(geometry, "arrow", place)), [""; 0]);
        }
        let right = || preset("rightArrow", "arrow", place);
        assert_eq!(edges(turned(right(), 90)), ["top > bottom"]);
        assert_eq!(edges(turned(right(), 180)), ["right > left"]);
        let mut flipped = right();
        flipped.transform.as_mut().unwrap().flip_horizontal = true;
        assert_eq!(edges(flipped), ["right > left"]);

        let diagonal = |x, y| {
            implied(vec![
                boxed("a", [10, 10, 100, 100]),
                turned(right(), 45),
                boxed("b", [x, y, 100, 100]),
            ])
        };
        assert_eq!(diagonal(190, 190), ["a > b"]);
        // The arrow passes the corner, although it is close.
        assert_eq!(diagonal(190, 60), [""; 0]);
    }

    #[test]
    fn a_block_arrow_needs_a_different_shape_at_each_end() {
        let arrow = || preset("rightArrow", "arrow", [120, 30, 160, 40]);
        let with = |more: Vec<Shape>| {
            let mut shapes = vec![boxed("a", [0, 0, 100, 100]), arrow()];
            shapes.extend(more);
            implied(shapes)
        };
        assert_eq!(with(vec![]), [""; 0]);
        assert_eq!(with(vec![boxed("b", [310, 0, 100, 100])]), ["a > b"]);
        assert_eq!(with(vec![boxed("b", [311, 0, 100, 100])]), [""; 0]);
        // Beside the way of the arrow.
        assert_eq!(with(vec![boxed("b", [290, 51, 100, 100])]), [""; 0]);
        // Far less than half as wide as the arrow, and then just wide enough.
        let half = |height| boxed("b", [290, 45, 100, height]);
        assert_eq!(with(vec![half(19)]), [""; 0]);
        assert_eq!(with(vec![half(20)]), ["a > b"]);
        let upright = |width| {
            implied(vec![
                boxed("a", [0, 0, 100, 100]),
                preset("downArrow", "arrow", [30, 120, 40, 160]),
                boxed("b", [45, 290, width, 100]),
            ])
        };
        assert_eq!(upright(19), [""; 0]);
        assert_eq!(upright(20), ["a > b"]);
        // Text without a frame, and another arrow.
        assert_eq!(with(vec![text_box("b", [290, 0, 100, 100])]), [""; 0]);
        let other = preset("downArrow", "b", [290, 0, 100, 100]);
        assert_eq!(with(vec![other]), [""; 0]);

        // Under up to half of the arrow, but not more.
        assert_eq!(with(vec![boxed("b", [201, 0, 100, 100])]), ["a > b"]);
        assert_eq!(with(vec![boxed("b", [199, 0, 100, 100])]), [""; 0]);
        // Under the arrow only.
        assert_eq!(with(vec![boxed("b", [210, 0, 70, 100])]), [""; 0]);
        // A panel behind everything, and one that is at both ends.
        let panel = boxed("b", [-10, -10, 500, 500]);
        assert_eq!(with(vec![panel.clone()]), [""; 0]);
        assert_eq!(implied(vec![panel, arrow()]), [""; 0]);

        // A box in a panel, when both are close enough to touch the arrow.
        let both = |left| {
            vec![
                boxed("b", [280, 0, 200, 100]),
                boxed("inner", [left, 20, 50, 60]),
            ]
        };
        assert_eq!(with(both(290)), ["a > inner"]);
        assert_eq!(with(both(291)), ["a > b"]);
    }

    #[test]
    fn a_block_arrow_that_is_not_drawn_or_has_no_length_is_not_an_edge() {
        let shapes = |arrow| {
            vec![
                boxed("a", [0, 0, 100, 100]),
                arrow,
                boxed("b", [120, 0, 100, 100]),
            ]
        };
        let arrow = preset("rightArrow", "arrow", [100, 30, 20, 40]);
        assert_eq!(implied(shapes(arrow.clone())), ["a > b"]);
        let hidden = Shape {
            fill: Some(Fill::None),
            ..arrow.clone()
        };
        assert_eq!(implied(shapes(hidden)), [""; 0]);
        let picture = Shape {
            kind: ShapeKind::Picture,
            ..arrow
        };
        assert_eq!(implied(shapes(picture)), [""; 0]);
        let flat = |geometry| shapes(preset(geometry, "arrow", [110, 30, 0, 40]));
        assert_eq!(implied(flat("rightArrow")), [""; 0]);
        let used = |shapes| {
            let mut left = 1_000;
            connect_with(shapes, &mut left);
            1_000 - left
        };
        assert_eq!(used(flat("rightArrow")), used(flat("rect")));
    }

    /// The pointer ends at this point.
    fn bubble(place: [i64; 4], [x, y]: [i64; 2]) -> Shape {
        let [left, top, width, height] = place;
        let from_center =
            |point: i64, start: i64, size: i64| (2 * (point - start) - size) * 50_000 / size;
        Shape {
            pointer: Some([from_center(x, left, width), from_center(y, top, height)]),
            ..preset("wedgeRectCallout", "bubble", place)
        }
    }

    fn picture(id: &str, place: [i64; 4]) -> Shape {
        Shape {
            kind: ShapeKind::Picture,
            fill: None,
            ..blank(id, place)
        }
    }

    #[test]
    fn a_speech_bubble_points_at_a_shape() {
        let found = connect(vec![
            boxed("a", [0, 0, 100, 100]),
            bubble([200, 0, 100, 100], [110, 50]),
        ]);
        let edge = Edge {
            id: "bubble".into(),
            kind: EdgeKind::PointsAt,
            origin: EdgeOrigin::Callout,
            arrow: Arrow::Forward,
            label: None,
            from: End {
                node: Some("bubble".into()),
                via: EndVia::Attached,
                point: [250 * UNIT, 50 * UNIT],
                candidates: vec![],
            },
            to: End {
                node: Some("a".into()),
                via: EndVia::Snapped,
                point: [110 * UNIT, 50 * UNIT],
                candidates: vec!["a".into()],
            },
        };
        assert_eq!(found.edges, [edge]);
        assert_eq!(found.nodes.len(), 2);
    }

    #[test]
    fn what_a_speech_bubble_can_point_at() {
        let place = [200, 0, 100, 100];
        let at = |point, target| implied(vec![target, bubble(place, point)]);
        assert_eq!(at([110, 50], boxed("a", [0, 0, 100, 100])), ["bubble > a"]);
        assert_eq!(at([111, 50], boxed("a", [0, 0, 100, 100])), [""; 0]);
        let hidden = Shape {
            fill: Some(Fill::None),
            ..bubble(place, [50, 50])
        };
        let shapes = vec![boxed("a", [0, 0, 100, 100]), hidden];
        assert_eq!(implied(shapes), [""; 0]);
        assert_eq!(at([50, 50], text_box("a", [0, 0, 100, 100])), [""; 0]);
        let other = Shape {
            id: "a".into(),
            ..bubble([0, 0, 100, 100], [50, 50])
        };
        assert_eq!(at([50, 50], other), [""; 0]);
        let shapes = vec![
            boxed("a", [0, 0, 100, 100]),
            Shape {
                kind: ShapeKind::Picture,
                ..bubble(place, [50, 50])
            },
        ];
        assert_eq!(implied(shapes), [""; 0]);
        // Without a pointer: the tip is inside the bubble.
        assert_eq!(at([210, 10], boxed("a", [150, 0, 100, 100])), [""; 0]);
        // Outside of the ellipse, although inside the box around it.
        for geometry in ["wedgeEllipseCallout", "cloudCallout"] {
            let round = Shape {
                geometry: Some(geometry.into()),
                ..bubble(place, [205, 5])
            };
            let shapes = vec![boxed("a", [150, 0, 60, 10]), round];
            assert_eq!(implied(shapes), ["bubble > a"]);
        }
        let mut flipped = bubble(place, [50, 50]);
        flipped.transform.as_mut().unwrap().flip_horizontal = true;
        let shapes = vec![boxed("a", [400, 0, 100, 100]), flipped];
        assert_eq!(implied(shapes), ["bubble > a"]);
    }

    #[test]
    fn a_speech_bubble_on_a_picture_points_at_the_picture() {
        let behind = [0, 0, 500, 500];
        let on = |shapes: Vec<Shape>| {
            let mut shapes = shapes;
            shapes.push(bubble([200, 0, 100, 100], [100, 50]));
            implied(shapes)
        };
        assert_eq!(on(vec![picture("map", behind)]), ["bubble > map"]);
        // A panel behind the bubble is not what it is about.
        assert_eq!(on(vec![boxed("panel", behind)]), [""; 0]);
        // Anything else comes first, even when it is not as close.
        let near = boxed("near", [0, 0, 91, 100]);
        assert_eq!(on(vec![picture("map", behind), near]), ["bubble > near"]);
        // Smaller than the bubble, so it is not behind it.
        let small = boxed("small", [95, 45, 160, 10]);
        assert_eq!(on(vec![small]), ["bubble > small"]);
    }

    #[test]
    fn block_arrows_and_speech_bubbles_stop_at_the_limit() {
        let shapes = || {
            vec![
                boxed("a", [0, 0, 100, 100]),
                boxed("b", [200, 0, 100, 100]),
                preset("rightArrow", "arrow", [100, 30, 100, 40]),
                bubble([0, 200, 100, 100], [50, 100]),
            ]
        };
        // Four targets for each, and a name for the arrow and the bubble.
        let enough = 1_000 - {
            let mut left = 1_000;
            let found = connect_with(shapes(), &mut left);
            assert_eq!((found.edges.len(), found.codes), (2, vec![]));
            left
        };
        let mut left = enough;
        assert_eq!(connect_with(shapes(), &mut left).codes, []);
        let mut left = enough - 1;
        let found = connect_with(shapes(), &mut left);
        assert_eq!(found.codes, [WarningCode::TooManyComparisons]);
        assert_eq!((found.edges.len(), found.nodes.len()), (1, 4));
    }

    #[test]
    fn labels_stop_at_the_limit() {
        let shapes = || {
            vec![
                boxed("a", [0, 0, 100, 100]),
                line("line", [100, 50], [400, 50]),
                text_box("t", [200, 30, 100, 20]),
            ]
        };
        // The line and the text box, each with the shape, and the text box with the line.
        let mut enough = 3;
        let found = connect_with(shapes(), &mut enough);
        assert_eq!((found.codes, enough), (vec![], 0));
        assert!(found.edges[0].label.is_some());
        let found = connect_with(shapes(), &mut 2);
        assert_eq!(found.codes, [WarningCode::TooManyComparisons]);
        assert!(found.edges[0].from.node.is_some() && found.edges[0].label.is_none());
    }

    #[test]
    fn only_real_comparisons_count_towards_the_limit() {
        let used = |lines: &[Shape]| {
            let boxes = (0..9).map(|i| boxed(&format!("1{i}"), [i * 200, 0, 100, 100]));
            let texts = (0..7).map(|i| text_box(&format!("2{i}"), [i * 200, 300, 100, 20]));
            let shapes = [group("g")].into_iter().chain(boxes).chain(texts);
            let mut left = 1000;
            connect_with(shapes.chain(lines.iter().cloned()).collect(), &mut left);
            1000 - left
        };
        assert_eq!(used(&[]), 0);
        // The arrow with each box, and each text box with the arrow.
        assert_eq!(used(&[line("far", [0, 900], [50, 900])]), 9 + 7);
        // Its group already says that it is part of a drawing.
        assert_eq!(used(&[within(0, plain(line("road", [0, 0], [0, 500])))]), 0);
    }

    #[test]
    fn a_text_box_in_line_with_an_arrow_is_not_near_it() {
        for step in 0..10_000 {
            // Such as in a scaled group, where positions are not whole numbers.
            let scale = 1.0 + f64::from(step) / 997.0;
            let inches = |value: f64| value * 914_400.0 * scale;
            let arrow = [[1.0, 1.0], [2.5, 1.5]].map(|point| point.map(inches));
            // The top right corner is 0.125 inch below the end, exactly where the arrow points.
            let text = Outline {
                center: [2.875 - 2.0, 1.625 + 0.25].map(inches),
                half: [2.0, 0.25].map(inches),
                sin: 0.0,
                cos: 1.0,
                corners: None,
            };
            assert!(!text.is_near_line(arrow), "{scale}");
        }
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
        let slanted = |it: &mut Transform| it.rotation = 45 * 60_000;
        assert!(hit(drawn("rect", [0, 0, 200, 20], slanted), [165, 75]));
        assert!(!hit(drawn("rect", [0, 0, 200, 20], slanted), [165, -55]));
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
        assert!(hit(drawn("ellipse", [0, 0, 100, 0], same), [50, 5]));
        assert!(hit(drawn("ellipse", [0, 0, 0, 100], same), [5, 50]));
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
            let labels = found.nodes.iter().filter_map(|node| node.label.as_ref());
            for label in labels.chain(found.edges.iter().filter_map(|edge| edge.label.as_ref())) {
                prop_assert!(exists(&label.node));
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

        /// Goes straight out from a point of the ellipse, so that this point is the nearest.
        #[test]
        fn distance_to_an_ellipse(
            angle in 0.0..std::f64::consts::FRAC_PI_2,
            half in [-3.0..7.5_f64, -3.0..7.5_f64],
            distance in 2.0..200_000.0_f64,
        ) {
            let [a, b] = half.map(|power| 10_f64.powf(power));
            let (sin, cos) = angle.sin_cos();
            let length = (cos / a).hypot(sin / b);
            let point = [a * cos + distance * cos / a / length, b * sin + distance * sin / b / length];
            let found = ellipse_distance_squared(point, [a, b]).sqrt();
            prop_assert!((found - distance).abs() < 1.0, "{} {}", found, distance);
            prop_assert_eq!(ellipse_distance_squared([a * cos * 0.999, b * sin * 0.999], [a, b]), 0.0);
        }
    }
}
