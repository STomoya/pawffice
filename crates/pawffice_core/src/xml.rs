use quick_xml::errors::Error as XmlError;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::name::QName;
use quick_xml::{Reader, XmlVersion};

use crate::{Limits, Warning, WarningCode};

#[derive(Debug)]
pub enum XmlEvent<'a> {
    /// An empty element such as `<a/>` also gives a `Start` and an `End`.
    Start(BytesStart<'a>),
    End,
    /// All text up to the next tag, with entities resolved.
    Text(String),
}

/// The value of an attribute without a prefix, such as `show`.
pub fn attribute(element: &BytesStart, name: &str) -> Option<String> {
    find_attribute(element, |key| key.as_ref() == name)
}

/// The value of an attribute with any prefix. For `id` that is `r:id`, and never a plain `id`.
pub fn prefixed_attribute(element: &BytesStart, name: &str) -> Option<String> {
    find_attribute(element, |key| {
        key.prefix().is_some() && key.local_name().as_ref() == name
    })
}

fn find_attribute(element: &BytesStart, matches: impl Fn(QName) -> bool) -> Option<String> {
    let attribute = element
        .attributes()
        .flatten()
        .find(|attribute| matches(attribute.key))?;
    // A value with an unknown entity stays as it is written in the file.
    let value = attribute
        .normalized_value(XmlVersion::Implicit1_0)
        .unwrap_or(attribute.value);
    Some(value.into_owned())
}

/// Reads the elements and text of one XML part.
pub struct XmlReader<'a> {
    reader: Reader<&'a [u8]>,
    part: &'a str,
    depth: usize,
    max_depth: usize,
    has_root: bool,
    /// The tag that ended the last text.
    pending: Option<XmlEvent<'a>>,
    unknown_entity: Option<Warning>,
}

impl<'a> XmlReader<'a> {
    pub fn new(part: &'a str, xml: &'a str, limits: &Limits) -> Self {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().expand_empty_elements = true;
        Self {
            reader,
            part,
            depth: 0,
            max_depth: limits.xml_depth,
            has_root: false,
            pending: None,
            unknown_entity: None,
        }
    }

    /// Returns `None` at the end. An error means that the whole part should be skipped.
    pub fn next_event(&mut self) -> Result<Option<XmlEvent<'a>>, Warning> {
        if let Some(event) = self.pending.take() {
            return Ok(Some(event));
        }
        let mut text = String::new();
        let tag = loop {
            match self.reader.read_event() {
                Ok(Event::Start(start)) => {
                    self.depth += 1;
                    self.has_root = true;
                    if self.depth > self.max_depth {
                        let message = format!("elements are nested deeper than {}", self.max_depth);
                        return Err(self.warning(WarningCode::XmlTooDeep, message));
                    }
                    break Some(XmlEvent::Start(start));
                }
                Ok(Event::End(_)) => {
                    self.depth = self.depth.saturating_sub(1);
                    break Some(XmlEvent::End);
                }
                Ok(Event::Eof) if !self.has_root => {
                    let message = "the part has no XML element".to_owned();
                    return Err(self.warning(WarningCode::XmlMalformed, message));
                }
                Ok(Event::Eof) if self.depth == 0 => break None,
                Ok(Event::Eof) => {
                    let message = "the XML ends before its last closing tag".to_owned();
                    return Err(self.warning(WarningCode::XmlMalformed, message));
                }
                Ok(Event::DocType(_)) => {
                    let message = "the XML has a DTD, which Office files never need".to_owned();
                    return Err(self.warning(WarningCode::XmlHasDtd, message));
                }
                Ok(Event::Text(part)) if self.depth > 0 => text += &part.xml10_content(),
                Ok(Event::CData(part)) if self.depth > 0 => text += &part.xml10_content(),
                Ok(Event::GeneralRef(entity)) if self.depth > 0 => {
                    self.push_entity(&entity, &mut text)
                }
                Ok(_) => {}
                Err(error) => return Err(self.malformed(&error)),
            }
        };
        if text.is_empty() {
            return Ok(tag);
        }
        self.pending = tag;
        Ok(Some(XmlEvent::Text(text)))
    }

    /// Skips the rest of the element that the last event has started.
    pub fn skip_element(&mut self) -> Result<(), Warning> {
        let mut depth = 0;
        while let Some(event) = self.next_event()? {
            match event {
                XmlEvent::Start(_) => depth += 1,
                XmlEvent::End if depth == 0 => break,
                XmlEvent::End => depth -= 1,
                XmlEvent::Text(_) => {}
            }
        }
        Ok(())
    }

    /// Problems that did not stop the reader.
    pub fn into_warnings(self) -> Vec<Warning> {
        self.unknown_entity.into_iter().collect()
    }

    fn push_entity(&mut self, entity: &BytesRef, text: &mut String) {
        if let Ok(Some(character)) = entity.resolve_char_ref() {
            text.push(character);
        } else if let Some(resolved) = resolve_xml_entity(entity) {
            *text += resolved;
        } else {
            let written = format!("&{};", &**entity);
            *text += &written;
            // One warning per part, because a hostile part can hold millions of these.
            if self.unknown_entity.is_none() {
                let message = format!("unknown entity {written}");
                self.unknown_entity = Some(self.warning(WarningCode::XmlUnknownEntity, message));
            }
        }
    }

    fn malformed(&self, error: &XmlError) -> Warning {
        self.warning(WarningCode::XmlMalformed, format!("malformed XML: {error}"))
    }

    pub(crate) fn warning(&self, code: WarningCode, message: String) -> Warning {
        Warning {
            code,
            message,
            part: Some(self.part.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WarningCode;

    /// Writes the events compactly: `<a` for a start, `>` for an end and `'text'` for text.
    fn read_with(xml: &str, limits: &Limits) -> Result<(String, Vec<Warning>), Warning> {
        let mut reader = XmlReader::new("p.xml", xml, limits);
        let mut events = String::new();
        while let Some(event) = reader.next_event()? {
            match event {
                XmlEvent::Start(start) => events += &format!("<{}", start.name().as_ref()),
                XmlEvent::End => events.push('>'),
                XmlEvent::Text(text) => events += &format!("'{text}'"),
            }
        }
        Ok((events, reader.into_warnings()))
    }

    fn read(xml: &str) -> (String, Vec<Warning>) {
        read_with(xml, &Limits::default()).unwrap()
    }

    fn code(xml: &str) -> WarningCode {
        let warning = read_with(xml, &Limits::default()).unwrap_err();
        assert_eq!(warning.part.as_deref(), Some("p.xml"));
        warning.code
    }

    #[test]
    fn elements_and_text() {
        let xml = "<?xml version=\"1.0\"?>\n<p:a><b x=\"1\"/>text<c> </c></p:a>\n";
        assert_eq!(read(xml), ("<p:a<b>'text'<c' '>>".into(), vec![]));
    }

    #[test]
    fn joins_text_around_entities_comments_and_cdata() {
        let xml = "<a>P&amp;L &lt;&gt;&quot;&apos; &#x56F3;&#65;<!-- x --><![CDATA[&<b>]]></a>";
        assert_eq!(read(xml), ("<a'P&L <>\"' 図A&<b>'>".into(), vec![]));
    }

    #[test]
    fn unknown_entities_stay_in_the_text_and_warn_once() {
        let (events, warnings) = read("<a>x&foo;y&bar;&#0;</a>");
        assert_eq!(events, "<a'x&foo;y&bar;&#0;'>");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, WarningCode::XmlUnknownEntity);
        assert_eq!(warnings[0].part.as_deref(), Some("p.xml"));
    }

    #[test]
    fn rejects_a_dtd() {
        let xml = "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>";
        assert_eq!(code(xml), WarningCode::XmlHasDtd);
    }

    #[test]
    fn depth_limit() {
        let limits = Limits {
            xml_depth: 3,
            ..Limits::default()
        };
        assert!(read_with("<a><b><c/></b><b><c/></b></a>", &limits).is_ok());
        for xml in ["<a><b><c><d/></c></b></a>", "<a><b><c><d></d></c></b></a>"] {
            let warning = read_with(xml, &limits).unwrap_err();
            assert_eq!(warning.code, WarningCode::XmlTooDeep);
        }
    }

    #[test]
    fn malformed_xml() {
        for xml in ["<a><b></a>", "<a>", "<a", "<a>x & y</a>", "</a>", "<a>text"] {
            assert_eq!(code(xml), WarningCode::XmlMalformed, "{xml}");
        }
    }

    #[test]
    fn a_part_without_any_element_is_malformed() {
        for xml in [
            "",
            " \n",
            "not xml",
            "<?xml version=\"1.0\"?>",
            "<!-- a -->",
        ] {
            assert_eq!(code(xml), WarningCode::XmlMalformed, "{xml}");
        }
        assert_eq!(read("<a/>").0, "<a>");
    }

    #[test]
    fn ignores_everything_outside_the_root_element() {
        assert_eq!(
            read("x&amp;y<a/>&foo;<![CDATA[z]]>"),
            ("<a>".into(), vec![])
        );
    }

    #[test]
    fn attributes_with_and_without_a_prefix() {
        let xml = "<a id='1' r:id='2' w='P&amp;L' x='P&amp;L &foo;' z:y=\"図\"/>";
        let mut reader = XmlReader::new("p.xml", xml, &Limits::default());
        let Some(XmlEvent::Start(start)) = reader.next_event().unwrap() else {
            panic!("no start");
        };
        assert_eq!(attribute(&start, "id").as_deref(), Some("1"));
        assert_eq!(prefixed_attribute(&start, "id").as_deref(), Some("2"));
        assert_eq!(attribute(&start, "w").as_deref(), Some("P&L"));
        assert_eq!(attribute(&start, "x").as_deref(), Some("P&amp;L &foo;"));
        assert_eq!(attribute(&start, "y"), None);
        assert_eq!(prefixed_attribute(&start, "y").as_deref(), Some("図"));
        assert_eq!(prefixed_attribute(&start, "x"), None);
    }
}
