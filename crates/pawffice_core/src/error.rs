use std::fmt;

use serde::{Deserialize, Serialize};

/// The file has no usable document.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("the file has {size} bytes, more than the limit of {limit}")]
    InputTooLarge { size: u64, limit: u64 },
    #[error("the file is password-protected")]
    Encrypted,
    #[error("not a ZIP file, or its directory is damaged: {0}")]
    InvalidZip(String),
    #[error("the ZIP directory has {count} entries, more than the limit of {limit}")]
    TooManyEntries { count: usize, limit: usize },
}

/// A problem that loses some content but leaves the rest of the document readable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    /// Stable, unlike `message`.
    pub code: WarningCode,
    pub message: String,
    /// Name of the ZIP part the problem is in.
    pub part: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WarningCode {
    PartMissing,
    /// The part is damaged, encrypted or compressed with an unsupported method.
    PartUnreadable,
    PartTooLarge,
    /// The limit for all parts together is used up, so no further part is read.
    TotalSizeExceeded,
    XmlMalformed,
    XmlHasDtd,
    XmlTooDeep,
    /// The text keeps the entity as it is written in the file.
    XmlUnknownEntity,
    /// Such groups are skipped, with everything in them.
    GroupTooDeep,
    /// The first shapes are kept.
    TooManyShapes,
    /// The `bbox` of such nodes is all 0.
    PositionMissing,
    /// Such ends are matched by their position.
    ConnectorTargetMissing,
    /// The ends and names after the limit are not matched by their position.
    TooManyComparisons,
    /// The texts of such graphics are read, but not their positions and the lines between them.
    #[serde(rename = "smartart_shapes_missing")]
    SmartArtShapesMissing,
}

/// The same text as in the JSON.
impl fmt::Display for WarningCode {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        self.serialize(formatter)
    }
}
