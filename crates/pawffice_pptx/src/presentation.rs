use std::io::{Read, Seek};

use pawffice_core::{
    Limits, Package, Relationships, Warning, WarningCode, XmlEvent, XmlReader, prefixed_attribute,
};

use crate::Error;

pub(crate) struct Presentation {
    /// The part of each slide, or why there is none, in the order they are shown.
    pub(crate) slides: Vec<Result<String, Warning>>,
    pub(crate) warnings: Vec<Warning>,
}

impl Presentation {
    pub(crate) fn read<R: Read + Seek>(
        package: &mut Package<R>,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let part = Relationships::read(package, "", limits)
            .map_err(unusable)?
            .of_kind("officeDocument")
            .and_then(|relationship| relationship.part.clone())
            .ok_or_else(|| Error::InvalidPresentation("it names no main part".to_owned()))?;
        let xml = package.read_xml(&part).map_err(unusable)?;
        let relationships = Relationships::read(package, &part, limits).map_err(unusable)?;

        let mut reader = XmlReader::new(&part, &xml, limits);
        let ids = slide_ids(&mut reader, limits)?;
        let slides = ids
            .into_iter()
            .map(|id| {
                id.and_then(|id| relationships.get(&id)?.part.clone())
                    .ok_or_else(|| Warning {
                        code: WarningCode::PartMissing,
                        message: "the presentation does not say which part holds it".to_owned(),
                        part: Some(part.clone()),
                    })
            })
            .collect();
        Ok(Self {
            slides,
            warnings: reader.into_warnings(),
        })
    }
}

/// The relationship ID of each slide.
fn slide_ids(reader: &mut XmlReader, limits: &Limits) -> Result<Vec<Option<String>>, Error> {
    let mut ids = Vec::new();
    let mut depth = 0;
    while let Some(event) = reader.next_event().map_err(unusable)? {
        match event {
            XmlEvent::Start(element) => {
                depth += 1;
                let name = element.local_name();
                match (depth, name.as_ref()) {
                    (1, "presentation") => {}
                    (1, other) => {
                        let message = format!("its main part is a {other}");
                        return Err(Error::InvalidPresentation(message));
                    }
                    // Sections list the slides again, but deeper.
                    (3, "sldId") => {
                        ids.push(prefixed_attribute(&element, "id"));
                        // Each slide is a ZIP entry of its own, so this list is not a real one.
                        if ids.len() > limits.zip_entries {
                            let message = "it lists more slides than a file can hold".to_owned();
                            return Err(Error::InvalidPresentation(message));
                        }
                    }
                    _ => {}
                }
            }
            XmlEvent::End => depth -= 1,
            XmlEvent::Text(_) => {}
        }
    }
    Ok(ids)
}

fn unusable(warning: Warning) -> Error {
    let part = warning.part.unwrap_or_default();
    Error::InvalidPresentation(format!("{part}: {}", warning.message))
}
