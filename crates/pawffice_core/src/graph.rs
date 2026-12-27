use serde::{Deserialize, Serialize};

use crate::Warning;

/// Raised whenever a field changes meaning or disappears.
pub const FORMAT_VERSION: &str = "0.1";

/// The content of one file. Fields are written to JSON in the order they are declared here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub format_version: String,
    pub source: Source,
    pub pages: Vec<Page>,
    /// Problems with no page to attach to, such as a page that is missing from the file.
    pub warnings: Vec<Warning>,
}

impl Graph {
    /// One line without a line break at the end, so that it fits JSON Lines. The same graph gives the
    /// same bytes on every platform.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// The file name without its path, or `None` when the graph was read from bytes.
    pub file: Option<String>,
    pub unit: Unit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Unit {
    /// 914,400 to the inch.
    Emu,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub kind: PageKind,
    /// Position in the file, starting at 1.
    pub index: usize,
    pub hidden: bool,
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PageKind {
    Slide,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Unique in the file. Only the reader crate gives it a meaning.
    pub id: String,
    pub kind: NodeKind,
    /// The preset name from the file, unchanged. `None` for anything without a preset.
    pub geometry: Option<String>,
    /// The shape's own text, with `\n` for each new paragraph or line break.
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub struck: Vec<TextRange>,
    /// ID of the group the node is in.
    pub parent: Option<String>,
    /// x, y, width and height on the page, before rotation.
    pub bbox: [i64; 4],
    /// Degrees clockwise around the center of `bbox`, rounded to 2 decimal places.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
    /// A name for a shape without text of its own, taken from another shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// Only for tables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<Cell>>>,
    /// Only for pictures: SHA-256 of the image file, in lowercase hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_hash: Option<String>,
}

/// Start and end of a struck-through range. Counts Unicode code points, not bytes, starts at 0 and
/// leaves out the end, so that Python can use it as `text[start:end]`.
pub type TextRange = [usize; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NodeKind {
    Shape,
    Picture,
    Table,
    Chart,
    #[serde(rename = "smartart")]
    SmartArt,
    Group,
    /// A line that is not an edge.
    Divider,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub text: String,
    /// ID of the node the text comes from.
    pub node: String,
    pub via: LabelVia,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LabelVia {
    Overlap,
}

/// A merged cell appears once, at its top-left position, and the positions it covers are left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub struck: Vec<TextRange>,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub row_span: u32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub col_span: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub id: String,
    pub kind: EdgeKind,
    pub origin: EdgeOrigin,
    pub arrow: Arrow,
    pub label: Option<Label>,
    pub from: End,
    pub to: End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EdgeKind {
    Connects,
    /// From a speech bubble.
    PointsAt,
}

/// What the edge was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EdgeOrigin {
    Connector,
    LineShape,
    BlockArrow,
    Callout,
    #[serde(rename = "smartart")]
    SmartArt,
}

/// Which ends have an arrowhead. `Forward` is a head at `to`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrow {
    #[default]
    None,
    Forward,
    Backward,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct End {
    /// `None` when `via` is `Unresolved`.
    pub node: Option<String>,
    pub via: EndVia,
    /// x and y on the page.
    pub point: [i64; 2],
    /// IDs of the nodes that a snapped end could belong to, nearest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndVia {
    /// The file stores the connection.
    Attached,
    /// Guessed from the position.
    Snapped,
    Unresolved,
}

fn is_zero(rotation: &f64) -> bool {
    *rotation == 0.0
}

fn one() -> u32 {
    1
}

fn is_one(span: &u32) -> bool {
    *span == 1
}
