//! The parts of pawffice that every Office format shares.

mod chart;
mod drawing;
mod error;
mod graph;
mod limits;
mod matching;
mod mermaid;
mod package;
mod position;
mod relationships;
mod smartart;
mod xml;

pub use drawing::{Drawing, Fill, Placeholder, Shape, ShapeKind, Transform};
pub use error::{Error, Warning, WarningCode};
pub use graph::{
    Arrow, Category, Cell, Chart, Edge, EdgeKind, EdgeOrigin, End, EndVia, FORMAT_VERSION, Graph,
    Label, LabelVia, Node, NodeKind, Page, PageKind, Series, SeriesKind, Source, TextRange, Unit,
};
pub use limits::Limits;
pub use mermaid::Mermaid;
pub use package::Package;
pub use position::Position;
pub use relationships::{Relationship, Relationships};
pub use smartart::SmartArt;
pub use xml::{XmlEvent, XmlReader, attribute, prefixed_attribute};
