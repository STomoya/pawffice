use std::collections::BTreeMap;
use std::io::{Read, Seek};

use crate::{Limits, Package, Warning, WarningCode, XmlEvent, XmlReader, attribute};

/// A link from one part of a file to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    /// The last segment of the type, such as `slide`. The start differs between the transitional
    /// and the strict variant of the format.
    pub kind: String,
    /// Name of the ZIP part, or `None` for a target outside the file, which must never be opened.
    pub part: Option<String>,
}

#[derive(Debug, Default)]
pub struct Relationships {
    by_id: BTreeMap<String, Relationship>,
}

impl Relationships {
    /// Reads the relationships of `source`, or those of the whole file when `source` is empty.
    pub fn read<R: Read + Seek>(
        package: &mut Package<R>,
        source: &str,
        limits: &Limits,
    ) -> Result<Self, Warning> {
        let part = relationships_part(source);
        let xml = package.read_xml(&part)?;
        Self::parse(source, &part, &xml, limits)
    }

    pub fn get(&self, id: &str) -> Option<&Relationship> {
        self.by_id.get(id)
    }

    /// The part of the first relationship of this kind.
    pub fn part_of_kind(&self, kind: &str) -> Option<&str> {
        self.of_kind(kind)?.part.as_deref()
    }

    /// The one with the lowest ID, if there are several.
    pub fn of_kind(&self, kind: &str) -> Option<&Relationship> {
        self.by_id
            .values()
            .find(|relationship| relationship.kind == kind)
    }

    fn parse(source: &str, part: &str, xml: &str, limits: &Limits) -> Result<Self, Warning> {
        let mut reader = XmlReader::new(part, xml, limits);
        let root = reader.next_event()?;
        if !matches!(&root, Some(XmlEvent::Start(root)) if root.local_name().as_ref() == "Relationships")
        {
            return Err(Warning {
                code: WarningCode::XmlMalformed,
                message: "the part is not a list of relationships".to_owned(),
                part: Some(part.to_owned()),
            });
        }
        let mut by_id = BTreeMap::new();
        while let Some(event) = reader.next_event()? {
            let XmlEvent::Start(element) = event else {
                continue;
            };
            if element.local_name().as_ref() != "Relationship" {
                continue;
            }
            let (Some(id), Some(kind), Some(target)) = (
                attribute(&element, "Id"),
                attribute(&element, "Type"),
                attribute(&element, "Target"),
            ) else {
                continue;
            };
            let external = attribute(&element, "TargetMode").as_deref() == Some("External");
            let relationship = Relationship {
                kind: kind.rsplit('/').next().unwrap_or_default().to_owned(),
                part: (!external).then(|| resolve(source, &target)),
            };
            by_id.insert(id, relationship);
        }
        Ok(Self { by_id })
    }
}

fn relationships_part(source: &str) -> String {
    match source.rsplit_once('/') {
        Some((folder, name)) => format!("{folder}/_rels/{name}.rels"),
        None => format!("_rels/{source}.rels"),
    }
}

fn resolve(source: &str, target: &str) -> String {
    let mut segments: Vec<&str> = match source.rsplit_once('/') {
        Some((folder, _)) if !target.starts_with('/') => folder.split('/').collect(),
        _ => Vec::new(),
    };
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            _ => segments.push(segment),
        }
    }
    segments.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str, targets: &[(&str, &str)]) -> Relationships {
        let mut xml = String::from("<Relationships>");
        for (id, rest) in targets {
            xml += &format!("<Relationship Id=\"{id}\" Type=\"http://x/y/slide\" {rest}/>");
        }
        xml += "</Relationships>";
        Relationships::parse(source, "x.rels", &xml, &Limits::default()).unwrap()
    }

    #[test]
    fn names_the_relationships_part() {
        assert_eq!(relationships_part(""), "_rels/.rels");
        assert_eq!(relationships_part("a.xml"), "_rels/a.xml.rels");
        assert_eq!(
            relationships_part("ppt/slides/a.xml"),
            "ppt/slides/_rels/a.xml.rels"
        );
    }

    #[test]
    fn resolves_targets_from_the_folder_of_the_source() {
        let source = "ppt/slides/slide1.xml";
        for (target, part) in [
            ("a.xml", "ppt/slides/a.xml"),
            ("../media/b.png", "ppt/media/b.png"),
            ("/ppt/c.xml", "ppt/c.xml"),
            ("./d&amp;e.xml", "ppt/slides/d&e.xml"),
            ("../../../../etc/passwd", "etc/passwd"),
        ] {
            let found = parse(source, &[("rId1", &format!("Target=\"{target}\""))]);
            let relationship = found.get("rId1").unwrap();
            assert_eq!(relationship.part.as_deref(), Some(part));
            assert_eq!(relationship.kind, "slide");
        }
    }

    #[test]
    fn external_targets_have_no_part() {
        let found = parse(
            "",
            &[("rId1", "Target=\"ppt/a.xml\" TargetMode=\"External\"")],
        );
        assert_eq!(found.get("rId1").unwrap().part, None);
    }

    #[test]
    fn finds_by_kind_and_id() {
        let found = parse("", &[("b", "Target=\"b\""), ("a", "Target=\"a\"")]);
        assert_eq!(found.of_kind("slide").unwrap().part.as_deref(), Some("a"));
        assert_eq!(found.of_kind("image"), None);
        assert_eq!(found.get("c"), None);
    }

    #[test]
    fn rejects_another_root_element() {
        let xml = "<other><Relationship Id=\"a\" Type=\"b\" Target=\"c\"/></other>";
        let warning = Relationships::parse("", "x.rels", xml, &Limits::default()).unwrap_err();
        assert_eq!(warning.code, WarningCode::XmlMalformed);
        assert_eq!(warning.part.as_deref(), Some("x.rels"));
    }

    #[test]
    fn a_part_can_have_no_relationships() {
        assert_eq!(parse("", &[]).of_kind("slide"), None);
    }
}
