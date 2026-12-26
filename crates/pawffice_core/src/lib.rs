//! The parts of pawffice that every Office format shares.

mod error;
mod limits;
mod package;
mod xml;

pub use error::{Error, Warning, WarningCode};
pub use limits::Limits;
pub use package::Package;
pub use xml::{XmlEvent, XmlReader};
