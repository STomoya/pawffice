/// How much of a file is read before giving up on it, or on a part of it.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Size of the input file.
    pub input_bytes: u64,
    /// Number of entries in the ZIP directory.
    pub zip_entries: usize,
    /// Bytes unzipped from all parts together.
    pub total_unzipped_bytes: u64,
    /// Bytes unzipped from one XML part.
    pub xml_part_bytes: u64,
    /// Nesting depth of XML elements.
    pub xml_depth: usize,
    /// Nesting depth of groups in a drawing.
    pub group_depth: usize,
    /// Number of shapes in one drawing, with the rows and cells of its tables, and also of values and
    /// categories in one chart, or of texts, shapes and links in one SmartArt graphic. They take far more memory than their XML.
    pub shapes: usize,
    /// The same for all drawings, charts and SmartArt together.
    pub total_shapes: usize,
    /// Pairs of shapes compared to match arrows, names and labels by position, in all drawings together.
    pub comparisons: usize,
}

impl Default for Limits {
    fn default() -> Self {
        const MIB: u64 = 1024 * 1024;
        Self {
            input_bytes: 512 * MIB,
            zip_entries: 20_000,
            total_unzipped_bytes: 1024 * MIB,
            xml_part_bytes: 64 * MIB,
            xml_depth: 256,
            group_depth: 64,
            shapes: 100_000,
            total_shapes: 500_000,
            comparisons: 20_000_000,
        }
    }
}
