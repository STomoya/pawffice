use serde::{Deserialize, Serialize, Serializer};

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
    /// The preset name from the file, unchanged. For SmartArt, the name of its layout. `None` for
    /// anything without one.
    pub geometry: Option<String>,
    /// The shape's own text, with `\n` for each new paragraph or line break.
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub struck: Vec<TextRange>,
    /// ID of the group or SmartArt graphic the node is in, or of the text above it in the graphic.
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
    /// Only for charts, and `None` when the file has no data for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<Chart>,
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
    /// The text box is drawn on top of the shape that it names.
    Overlap,
    /// Guessed: the text box is next to the arrow, or on it.
    Nearby,
    /// The text of the block arrow itself.
    Own,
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

/// The data that the file keeps for drawing the chart. The workbook inside the file is not opened.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    /// `None` also when PowerPoint shows a title that it makes up itself, such as the series name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// For all series without categories of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Option<Category>>,
    /// See `Series::format`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_format: Option<String>,
    pub series: Vec<Series>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// Each series has its own, because one chart can mix columns and lines.
    #[serde(rename = "type")]
    pub kind: SeriesKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Only when they differ from those of the chart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Option<Category>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_format: Option<String>,
    /// Only for scatter and bubble charts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub x: Vec<Option<Category>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_format: Option<String>,
    /// `None` is a missing point, so that the others stay in line with their categories.
    #[serde(serialize_with = "numbers")]
    pub values: Vec<Option<f64>>,
    /// The number format of Excel, unchanged. Only this tells a date from a number. `None` when the
    /// file has none or the default, `General`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Only for bubble charts.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "numbers"
    )]
    pub sizes: Vec<Option<f64>>,
}

/// A 3D variant has the same kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SeriesKind {
    /// Vertical, unlike `Bar`.
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
    Bubble,
    Radar,
    Stock,
    Surface,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Category {
    Number(#[serde(serialize_with = "number")] f64),
    Text(String),
    /// Nested categories, from the outer level to the inner one.
    Levels(Vec<Option<String>>),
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

/// Writes whole numbers without `.0`, as they are in the file.
fn number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if value.fract() == 0.0 && value.abs() <= EXACT {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

fn numbers<S: Serializer>(values: &[Option<f64>], serializer: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Number(#[serde(serialize_with = "number")] f64);
    serializer.collect_seq(values.iter().map(|value| value.map(Number)))
}
