//! Reads PowerPoint files into a pawffice graph.

mod layout;
mod presentation;
mod slide;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;

use pawffice_core::{FORMAT_VERSION, Graph, Limits, Package, Source, Unit};

use crate::layout::{Parts, exceeds_total_size};
use crate::presentation::Presentation;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Numbers of the slides to read, starting at 1. `None` reads all of them.
    pub pages: Option<Vec<usize>>,
    pub limits: Limits,
}

/// The file has no usable presentation, or not the page that was asked for.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(transparent)]
    File(#[from] pawffice_core::Error),
    #[error("not a usable PowerPoint presentation: {0}")]
    InvalidPresentation(String),
    #[error("page {page} does not exist, the file has {count}")]
    PageOutOfRange { page: usize, count: usize },
}

pub fn read_path(path: impl AsRef<Path>, options: &Options) -> Result<Graph, Error> {
    let path = path.as_ref();
    let file = File::open(path).map_err(pawffice_core::Error::Io)?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    read(BufReader::new(file), name, options)
}

pub fn read_bytes(data: &[u8], options: &Options) -> Result<Graph, Error> {
    read(Cursor::new(data), None, options)
}

fn read(reader: impl Read + Seek, file: Option<String>, options: &Options) -> Result<Graph, Error> {
    let limits = &options.limits;
    let mut package = Package::open(reader, limits)?;
    let presentation = Presentation::read(&mut package, limits)?;
    let mut parts = Parts::new(package, limits);
    let count = presentation.slides.len();
    let chosen: BTreeSet<usize> = match &options.pages {
        Some(pages) => pages.iter().copied().collect(),
        None => (1..=count).collect(),
    };
    if let Some(&page) = chosen.iter().find(|page| !(1..=count).contains(*page)) {
        return Err(Error::PageOutOfRange { page, count });
    }

    let mut pages = Vec::new();
    let mut warnings = presentation.warnings;
    for (index, slide) in (1..).zip(presentation.slides) {
        if !chosen.contains(&index) {
            continue;
        }
        let known = warnings.len();
        let page = slide.and_then(|part| slide::read(&mut parts, index, &part));
        warnings.append(&mut parts.warnings);
        let mut stop = false;
        match page {
            Ok(page) => {
                stop = exceeds_total_size(&page.warnings);
                pages.push(page);
            }
            Err(mut warning) => {
                warning.message = format!("slide {index}: {}", warning.message);
                warnings.push(warning);
            }
        }
        if stop || exceeds_total_size(warnings.iter().skip(known)) {
            break;
        }
    }

    Ok(Graph {
        format_version: FORMAT_VERSION.to_owned(),
        source: Source {
            file,
            unit: Unit::Emu,
        },
        pages,
        warnings,
    })
}
