// clippy only exempts functions marked #[test], not the helpers they share.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Cursor, ErrorKind, Write};
use std::path::PathBuf;

use pawffice_core::{
    EdgeOrigin, EndVia, Error as FileError, Graph, Limits, Node, NodeKind, PageKind, WarningCode,
};
use pawffice_pptx::{Error, Options, read_bytes, read_path};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Parts of a deck by name, so that a test can change or remove one.
type Parts = Vec<(String, String)>;

fn relationships(kind: &str, targets: &[(String, String)]) -> String {
    let mut xml = String::from("<Relationships>");
    for (id, target) in targets {
        let kind =
            format!("http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}");
        xml += &format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"/>");
    }
    xml + "</Relationships>"
}

const POSITION: &str =
    "<p:spPr><a:xfrm><a:off x=\"1\" y=\"2\"/><a:ext cx=\"3\" cy=\"4\"/></a:xfrm></p:spPr>";

fn shape(name: &str, placeholder: &str, text: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"{name}\"/><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr>{POSITION}<p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"
    )
}

fn slide(content: &str) -> String {
    format!("<p:sld><p:cSld><p:spTree>{content}</p:spTree></p:cSld></p:sld>")
}

/// The part of slide n is called part(count + 1 - n), so that the order of the names is wrong.
fn deck(slides: &[&str]) -> Parts {
    let count = slides.len();
    let ids: String = (1..=count)
        .map(|n| format!("<p:sldId id=\"{}\" r:id=\"rId{n}\"/>", 255 + n))
        .collect();
    let targets: Vec<_> = (1..=count)
        .map(|n| {
            (
                format!("rId{n}"),
                format!("slides/part{}.xml", count + 1 - n),
            )
        })
        .collect();
    let mut parts = vec![
        (
            "_rels/.rels".into(),
            relationships("officeDocument", &[("rId1".into(), "ppt/main.xml".into())]),
        ),
        (
            "ppt/main.xml".into(),
            format!("<p:presentation><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>"),
        ),
        (
            "ppt/_rels/main.xml.rels".into(),
            relationships("slide", &targets),
        ),
    ];
    for (n, content) in slides.iter().enumerate() {
        parts.push((
            format!("ppt/slides/part{}.xml", count - n),
            (*content).to_owned(),
        ));
    }
    parts
}

fn titled(title: &str) -> String {
    slide(&shape("x", "<p:ph type=\"title\"/>", title))
}

fn pack(parts: &Parts) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        writer
            .start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn edit(parts: &mut Parts, name: &str, from: &str, to: &str) {
    let part = parts.iter_mut().find(|part| part.0 == name).unwrap();
    assert!(part.1.contains(from), "{}", part.1);
    part.1 = part.1.replace(from, to);
}

fn read(parts: &Parts) -> Graph {
    read_bytes(&pack(parts), &Options::default()).unwrap()
}

fn pages(pages: &[usize]) -> Options {
    Options {
        pages: Some(pages.to_vec()),
        ..Options::default()
    }
}

/// Index and title of each page.
fn titles(graph: &Graph) -> Vec<(usize, &str)> {
    let title = |page: &pawffice_core::Page| page.title.clone().unwrap_or("-".into());
    graph
        .pages
        .iter()
        .map(|page| (page.index, &*title(page).leak()))
        .collect()
}

fn sample() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/411_GIF説明資料.pptx")
}

#[test]
fn slides_come_in_presentation_order() {
    let graph = read(&deck(&[&titled("a"), &titled("b"), &titled("c")]));
    assert_eq!(titles(&graph), [(1, "a"), (2, "b"), (3, "c")]);
    assert!(graph.pages.iter().all(|page| page.kind == PageKind::Slide));
    assert_eq!(graph.source.file, None);
    assert_eq!(graph.warnings, []);
}

#[test]
fn reads_only_the_chosen_pages_in_file_order() {
    let mut parts = deck(&[&titled("a"), "broken <", &titled("c")]);
    let graph = read_bytes(&pack(&parts), &pages(&[3, 1, 3])).unwrap();
    assert_eq!(titles(&graph), [(1, "a"), (3, "c")]);
    assert_eq!(
        graph.warnings,
        [],
        "slide 2 was not chosen, so it must not be parsed"
    );
    assert_eq!(read_bytes(&pack(&parts), &pages(&[])).unwrap().pages, []);
    edit(&mut parts, "ppt/slides/part2.xml", "broken <", &titled("b"));
    assert_eq!(read(&parts).pages.len(), 3);
}

#[test]
fn page_outside_the_file() {
    let data = pack(&deck(&[&titled("a"), &titled("b")]));
    for page in [0, 3] {
        let error = read_bytes(&data, &pages(&[1, page])).unwrap_err();
        assert!(matches!(error, Error::PageOutOfRange { page: p, count: 2 } if p == page));
    }
}

#[test]
fn hidden_slides_are_kept_and_marked() {
    let with = |show: &str| titled("a").replace("<p:sld>", &format!("<p:sld show=\"{show}\">"));
    let graph = read(&deck(&[
        &with("0"),
        &with("false"),
        &with("1"),
        &titled("a"),
    ]));
    let hidden: Vec<_> = graph.pages.iter().map(|page| page.hidden).collect();
    assert_eq!(hidden, [true, true, false, false]);
}

#[test]
fn title_is_the_text_of_the_title_placeholder() {
    let other = shape("タイトル 9", "", "unlinked");
    let body = shape("b", "<p:ph type=\"body\"/>", "body");
    let centered = shape("x", "<p:ph type=\"ctrTitle\"/>", "P&amp;L");
    let lines = titled("one</a:t></a:r><a:br/><a:r><a:t>two</a:t></a:r></a:p><a:p><a:r><a:t>three");
    let graph = read(&deck(&[
        &slide(&format!("{other}{body}{centered}")),
        &lines,
    ]));
    assert_eq!(titles(&graph), [(1, "P&L"), (2, "one\ntwo\nthree")]);
}

#[test]
fn title_falls_back_to_an_unlinked_shape_with_the_default_name() {
    let empty = shape("x", "<p:ph type=\"title\"/>", " ");
    let japanese = shape("タイトル 1", "", "題");
    let not_titles: String = [
        "サブタイトル 2",
        "タイトル ",
        "タイトル",
        "タイトル x",
        "Title",
        "Title 1a",
        "x",
    ]
    .iter()
    .map(|name| shape(name, "", "no"))
    .chain([shape("Title 1", "<p:ph type=\"body\"/>", "no")])
    .collect();
    let graph = read(&deck(&[
        &slide(&format!("{not_titles}{empty}{japanese}")),
        &slide(&shape("Title 12", "", "title")),
        &slide(&not_titles),
    ]));
    assert_eq!(titles(&graph), [(1, "題"), (2, "title"), (3, "-")]);
}

#[test]
fn the_first_title_wins() {
    let linked = |text| shape("x", "<p:ph type=\"title\"/>", text);
    let unlinked = |text| shape("Title 1", "", text);
    let graph = read(&deck(&[
        &slide(&(linked("a") + &linked("b"))),
        &slide(&(unlinked("c") + &unlinked("d"))),
    ]));
    assert_eq!(titles(&graph), [(1, "a"), (2, "c")]);
}

#[test]
fn indentation_is_not_text() {
    let indented = titled("a").replace("><", ">\n  <");
    assert_eq!(titles(&read(&deck(&[&indented]))), [(1, "a")]);
}

#[test]
fn missing_or_malformed_slides_only_lose_that_slide() {
    let mut parts = deck(&[
        &titled("a"),
        &titled("b"),
        "<p:sld>",
        "<p:other/>",
        &titled("e"),
    ]);
    parts.retain(|part| part.0 != "ppt/slides/part4.xml");
    let graph = read(&parts);
    assert_eq!(titles(&graph), [(1, "a"), (5, "e")]);
    let found: Vec<_> = graph
        .warnings
        .iter()
        .map(|w| (w.code, w.part.as_deref().unwrap()))
        .collect();
    assert_eq!(
        found,
        [
            (WarningCode::PartMissing, "ppt/slides/part4.xml"),
            (WarningCode::XmlMalformed, "ppt/slides/part3.xml"),
            (WarningCode::XmlMalformed, "ppt/slides/part2.xml"),
        ]
    );
}

#[test]
fn slides_that_do_not_point_at_a_part() {
    let mut parts = deck(&[&titled("a"), &titled("b"), &titled("c"), &titled("d")]);
    edit(&mut parts, "ppt/main.xml", " r:id=\"rId1\"", "");
    edit(&mut parts, "ppt/main.xml", "rId2", "rId99");
    let external = "Target=\"http://x/\" TargetMode=\"External\"";
    edit(
        &mut parts,
        "ppt/_rels/main.xml.rels",
        "Target=\"slides/part2.xml\"",
        external,
    );
    let graph = read(&parts);
    assert_eq!(titles(&graph), [(4, "d")]);
    assert_eq!(graph.warnings.len(), 3);
    for warning in graph.warnings {
        assert_eq!(warning.code, WarningCode::PartMissing);
        assert_eq!(warning.part.as_deref(), Some("ppt/main.xml"));
    }
}

/// Sections list the slides again, in another namespace and without a relationship.
#[test]
fn ignores_the_slides_listed_in_sections() {
    let mut parts = deck(&[&titled("a")]);
    let sections = "<p:extLst><p:ext><p14:sectionLst><p14:section><p14:sldIdLst><p14:sldId id=\"256\"/>\
                    </p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>";
    edit(&mut parts, "ppt/main.xml", "</p:presentation>", sections);
    let graph = read(&parts);
    assert_eq!(titles(&graph), [(1, "a")]);
    assert_eq!(graph.warnings, []);
}

#[test]
fn unknown_entities_warn_where_they_are() {
    let graph = read(&deck(&[&titled("a&foo;")]));
    assert_eq!(titles(&graph), [(1, "a&foo;")]);
    assert_eq!(
        graph.pages[0].warnings[0].code,
        WarningCode::XmlUnknownEntity
    );
    assert_eq!(graph.warnings, []);

    let mut parts = deck(&[&titled("a")]);
    edit(
        &mut parts,
        "ppt/main.xml",
        "</p:presentation>",
        "&foo;</p:presentation>",
    );
    let graph = read(&parts);
    assert_eq!(graph.warnings[0].code, WarningCode::XmlUnknownEntity);
    assert_eq!(graph.warnings[0].part.as_deref(), Some("ppt/main.xml"));
}

#[test]
fn stops_at_the_total_size_limit() {
    let data = pack(&deck(&[
        &titled("a"),
        &titled(&"b".repeat(5000)),
        &titled("c"),
        &titled("d"),
    ]));
    let limits = Limits {
        total_unzipped_bytes: 4000,
        ..Limits::default()
    };
    let graph = read_bytes(
        &data,
        &Options {
            limits,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(titles(&graph), [(1, "a")]);
    let codes: Vec<_> = graph.warnings.iter().map(|warning| warning.code).collect();
    assert_eq!(codes, [WarningCode::TotalSizeExceeded]);
}

#[test]
fn unusable_presentation() {
    let good = deck(&[&titled("a")]);
    for name in ["_rels/.rels", "ppt/main.xml", "ppt/_rels/main.xml.rels"] {
        let mut missing = good.clone();
        missing.retain(|part| part.0 != name);
        let mut malformed = good.clone();
        malformed.iter_mut().find(|part| part.0 == name).unwrap().1 = "<a>".into();
        for parts in [missing, malformed] {
            let error = read_bytes(&pack(&parts), &Options::default()).unwrap_err();
            assert!(
                matches!(error, Error::InvalidPresentation(_)),
                "{name}: {error}"
            );
        }
    }
    let mut word = good.clone();
    edit(&mut word, "ppt/main.xml", "p:presentation", "w:document");
    let mut no_main = good.clone();
    edit(&mut no_main, "_rels/.rels", "/officeDocument\"", "/other\"");
    for parts in [word, no_main] {
        let error = read_bytes(&pack(&parts), &Options::default()).unwrap_err();
        assert!(matches!(error, Error::InvalidPresentation(_)), "{error}");
    }
}

#[test]
fn more_slides_than_the_file_can_hold() {
    let mut parts = deck(&[&titled("a")]);
    let repeated = "<p:sldId r:id=\"rId1\"/>".repeat(11);
    edit(
        &mut parts,
        "ppt/main.xml",
        "</p:sldIdLst>",
        &(repeated + "</p:sldIdLst>"),
    );
    let limits = |zip_entries| Options {
        limits: Limits {
            zip_entries,
            ..Limits::default()
        },
        ..Options::default()
    };
    assert_eq!(
        read_bytes(&pack(&parts), &limits(12)).unwrap().pages.len(),
        12
    );
    let error = read_bytes(&pack(&parts), &limits(11)).unwrap_err();
    assert!(matches!(error, Error::InvalidPresentation(_)), "{error}");
}

#[test]
fn files_that_are_not_an_office_file() {
    let error = |data: &[u8]| match read_bytes(data, &Options::default()) {
        Err(Error::File(error)) => error,
        other => panic!("{other:?}"),
    };
    assert!(matches!(error(b"hello"), FileError::InvalidZip(_)));
    let whole = pack(&deck(&[&titled("a")]));
    assert!(matches!(
        error(&whole[..whole.len() / 2]),
        FileError::InvalidZip(_)
    ));
    let mut encrypted = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
    encrypted.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
    assert!(matches!(error(&encrypted), FileError::Encrypted));

    let missing = read_path(sample().with_file_name("missing.pptx"), &Options::default());
    let Err(Error::File(FileError::Io(error))) = missing else {
        panic!("{missing:?}");
    };
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[test]
fn the_sample_deck() {
    let graph = read_path(sample(), &Options::default()).unwrap();
    assert_eq!(graph.source.file.as_deref(), Some("411_GIF説明資料.pptx"));
    assert_eq!(graph.warnings, []);
    assert!(
        graph
            .pages
            .iter()
            .all(|page| page.warnings.is_empty() && !page.hidden)
    );
    let titles = titles(&graph);
    assert_eq!(titles.len(), 52);
    assert_eq!(titles[4], (5, "１．はじめに"));
    assert_eq!(titles[10], (11, "2.2 相互運用性とは"));
    let untitled: Vec<_> = titles.iter().filter(|title| title.1 == "-").collect();
    assert_eq!(untitled, [&(52, "-")]);
}

#[test]
fn path_and_bytes_give_the_same_pages() {
    let data = std::fs::read(sample()).unwrap();
    let mut from_bytes = read_bytes(&data, &pages(&[8, 11])).unwrap();
    let from_path = read_path(sample(), &pages(&[8, 11])).unwrap();
    assert_eq!(from_bytes.source.file.take(), None);
    assert_eq!(from_bytes.pages, from_path.pages);
}

#[test]
fn parts_without_the_expected_content() {
    for content in ["", "not xml", "<?xml version=\"1.0\"?>", "<other/>"] {
        for name in ["_rels/.rels", "ppt/main.xml", "ppt/_rels/main.xml.rels"] {
            let mut parts = deck(&[&titled("a")]);
            parts.iter_mut().find(|part| part.0 == name).unwrap().1 = content.into();
            let error = read_bytes(&pack(&parts), &Options::default()).unwrap_err();
            assert!(
                matches!(error, Error::InvalidPresentation(_)),
                "{name}: {error}"
            );
        }
        let graph = read(&deck(&[content, &titled("b")]));
        assert_eq!(titles(&graph), [(2, "b")], "{content}");
        let codes: Vec<_> = graph.warnings.iter().map(|warning| warning.code).collect();
        assert_eq!(codes, [WarningCode::XmlMalformed], "{content}");
    }
}

#[test]
fn groups_nested_too_deep_warn_on_their_page() {
    let nested = |depth| {
        let title = shape("Title 1", "", "deep");
        slide(&(0..depth).fold(title, |content, _| {
            let position = POSITION.replace("spPr", "grpSpPr");
            format!("<p:grpSp>{position}{content}</p:grpSp>")
        }))
    };
    let graph = read(&deck(&[&nested(64), &nested(65)]));
    assert_eq!(titles(&graph), [(1, "deep"), (2, "-")]);
    assert_eq!(graph.pages[0].warnings, []);
    assert_eq!(graph.pages[1].warnings[0].code, WarningCode::GroupTooDeep);
    assert_eq!(graph.warnings, []);
}

#[test]
fn only_the_drawing_of_a_slide_counts() {
    let title = shape("x", "<p:ph type=\"title\"/>", "no");
    let outside = slide("").replace(
        "</p:sld>",
        &format!("<p:extLst><p:spTree>{title}</p:spTree></p:extLst></p:sld>"),
    );
    let graph = read(&deck(&[&outside]));
    assert_eq!(titles(&graph), [(1, "-")]);
}

/// Adds a layout and a master to the first slide.
fn with_layout(slide: &str, layout: &str, master: &str) -> Parts {
    let mut parts = deck(&[slide]);
    let tree = |root: &str, content: &str| {
        format!("<p:{root}><p:cSld><p:spTree>{content}</p:spTree></p:cSld></p:{root}>")
    };
    let link = |kind, target: &str| relationships(kind, &[("rId1".into(), target.into())]);
    parts.push((
        "ppt/slides/_rels/part1.xml.rels".into(),
        link("slideLayout", "../l/layout.xml"),
    ));
    parts.push(("ppt/l/layout.xml".into(), tree("sldLayout", layout)));
    parts.push((
        "ppt/l/_rels/layout.xml.rels".into(),
        link("slideMaster", "/ppt/m/master.xml"),
    ));
    parts.push(("ppt/m/master.xml".into(), tree("sldMaster", master)));
    parts
}

/// A placeholder at x = y = width = height = `place`, or without a position.
fn placeholder(attributes: &str, place: Option<i64>) -> String {
    let position = place.map_or(String::new(), |n| {
        format!("<a:xfrm><a:off x=\"{n}\" y=\"{n}\"/><a:ext cx=\"{n}\" cy=\"{n}\"/></a:xfrm>")
    });
    shape("x", &format!("<p:ph {attributes}/>"), "")
        .replace(POSITION, &format!("<p:spPr>{position}</p:spPr>"))
}

fn x_of_nodes(graph: &Graph) -> Vec<i64> {
    graph.pages[0]
        .nodes
        .iter()
        .map(|node| node.bbox[0])
        .collect()
}

fn codes(warnings: &[pawffice_core::Warning]) -> Vec<WarningCode> {
    warnings.iter().map(|warning| warning.code).collect()
}

#[test]
fn nodes_of_a_slide() {
    let content = "<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"7\"/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot=\"5400000\">\
         <a:off x=\"100\" y=\"100\"/><a:ext cx=\"200\" cy=\"200\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"100\" cy=\"100\"/></a:xfrm></p:grpSpPr>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"9\"/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"0\" y=\"40\"/><a:ext cx=\"20\" cy=\"20\"/></a:xfrm>\
         <a:prstGeom prst=\"can\"/></p:spPr><p:txBody><a:p><a:r><a:rPr strike=\"sngStrike\"/><a:t>旧</a:t></a:r></a:p></p:txBody></p:sp></p:grpSp>";
    let graph = read(&deck(&[&titled("a"), &slide(content)]));
    let group = Node {
        id: "s2/7".into(),
        kind: NodeKind::Group,
        geometry: None,
        text: String::new(),
        struck: vec![],
        parent: None,
        bbox: [100, 100, 200, 200],
        rotation: 90.0,
        label: None,
        rows: None,
        image_hash: None,
        chart: None,
    };
    let inner = Node {
        id: "s2/9".into(),
        kind: NodeKind::Shape,
        geometry: Some("can".into()),
        text: "旧".into(),
        struck: vec![[0, 1]],
        parent: Some("s2/7".into()),
        bbox: [180, 100, 40, 40],
        ..group.clone()
    };
    assert_eq!(graph.pages[1].nodes, [group, inner]);
    assert_eq!(graph.pages[1].warnings, []);
}

/// The IDs come from the file, which can use one twice or give something that is not a number.
#[test]
fn node_ids_are_unique() {
    let with = |id: &str| titled("a").replace("id=\"2\"", id);
    let content: String = [
        "id=\"5\"",
        "id=\"05\"",
        "",
        "id=\"5\"",
        "id=\"a\"",
        "id=\"6\"",
    ]
    .iter()
    .map(|id| shape("x", "", "").replace("id=\"2\"", id))
    .collect();
    let graph = read(&deck(&[&slide(&content), &with("id=\"5\"")]));
    let ids: Vec<_> = graph
        .pages
        .iter()
        .flat_map(|page| &page.nodes)
        .map(|node| &*node.id)
        .collect();
    assert_eq!(
        ids,
        ["s1/5", "s1/5-2", "s1/0", "s1/5-3", "s1/0-2", "s1/6", "s2/5"]
    );
}

#[test]
fn connectors_are_edges() {
    let connector = "<p:cxnSp><p:nvCxnSpPr><p:cNvPr id=\"3\"/><p:cNvCxnSpPr><a:stCxn id=\"2\"/><a:endCxn id=\"9\"/></p:cNvCxnSpPr></p:nvCxnSpPr>\
         <p:spPr><a:xfrm><a:off x=\"4\" y=\"5\"/><a:ext cx=\"900000\" cy=\"0\"/></a:xfrm></p:spPr></p:cxnSp>";
    let graph = read(&deck(&[&slide(
        &(connector.to_owned() + &shape("x", "", "a")),
    )]));
    let page = &graph.pages[0];
    assert_eq!(page.nodes.len(), 1);
    let [edge] = &*page.edges else {
        panic!("{:?}", page.edges);
    };
    assert_eq!(edge.id, "s1/3");
    assert_eq!(edge.from.node.as_deref(), Some("s1/2"));
    assert_eq!(
        (edge.from.via, edge.to.via),
        (EndVia::Attached, EndVia::Unresolved)
    );
    assert_eq!(edge.to.point, [900_004, 5]);
    assert_eq!(codes(&page.warnings), [WarningCode::ConnectorTargetMissing]);
    assert_eq!(
        page.warnings[0].part.as_deref(),
        Some("ppt/slides/part1.xml")
    );
}

const ARROW: &str = "<p:cxnSp><p:spPr><a:xfrm><a:off x=\"2\" y=\"2\"/><a:ext cx=\"900000\" cy=\"0\"/></a:xfrm></p:spPr></p:cxnSp>";

#[test]
fn fill_and_border_come_from_the_slide_then_the_layout_then_the_master() {
    let with = |properties: &str| {
        placeholder("type=\"title\"", Some(1))
            .replace("</p:spPr>", &format!("{properties}</p:spPr>"))
    };
    let (filled, empty) = ("<a:solidFill/>", "<a:noFill/>");
    let border = "<a:ln><a:solidFill/></a:ln>";
    for (on_slide, layout, master, hit) in [
        ("", "", "", false),
        ("", filled, "", true),
        ("", "", filled, true),
        ("", "", border, true),
        (empty, filled, filled, false),
        ("", empty, filled, false),
        (empty, border, "", true),
    ] {
        let content = with(on_slide) + ARROW;
        let graph = read(&with_layout(&slide(&content), &with(layout), &with(master)));
        let page = &graph.pages[0];
        assert_eq!(
            page.edges.len(),
            usize::from(hit),
            "{on_slide} {layout} {master}"
        );
    }
}

#[test]
fn names_on_a_slide_without_arrows_use_the_fill_of_the_layout() {
    let title = |text: &str| {
        placeholder("type=\"title\"", Some(100))
            .replace("<a:t></a:t>", &format!("<a:t>{text}</a:t>"))
    };
    let with = |shape: String, fill: &str| shape.replace("</p:spPr>", &format!("{fill}</p:spPr>"));
    let plain = |text, fill| with(title(text), fill).replace("<p:ph type=\"title\"/>", "");
    let layout = with(title(""), "<a:solidFill/>");
    for (content, label) in [
        (title("") + &plain("name", "<a:noFill/>"), Some("name")),
        (plain("", "<a:solidFill/>") + &title("not a name"), None),
    ] {
        let graph = read(&with_layout(&slide(&content), &layout, ""));
        let found = graph.pages[0].nodes[0].label.as_ref();
        assert_eq!(found.map(|label| &*label.text), label);
    }
}

#[test]
fn a_layout_is_only_read_when_a_placeholder_needs_it() {
    let position = "<a:xfrm><a:off x=\"1\" y=\"1\"/><a:ext cx=\"1\" cy=\"1\"/></a:xfrm>";
    let (fill, border) = ("<a:noFill/>", "<a:ln><a:noFill/></a:ln>");
    for (properties, is_read) in [
        ([position, fill, border], false),
        (["", fill, border], true),
        ([position, "", border], true),
        ([position, fill, ""], true),
    ] {
        let title = placeholder("type=\"title\"", None)
            .replace("<p:spPr>", &format!("<p:spPr>{}", properties.concat()));
        let mut parts = with_layout(&slide(&title), "", "");
        parts.retain(|part| part.0 != "ppt/l/layout.xml");
        let warnings = codes(&read(&parts).warnings);
        assert_eq!(
            warnings.contains(&WarningCode::PartMissing),
            is_read,
            "{properties:?}"
        );
    }
}

#[test]
fn limit_on_the_comparisons_of_all_slides_together() {
    let content = slide(&(format!("<p:pic>{POSITION}</p:pic>") + ARROW));
    let parts = deck(&[&content, &content, &content]);
    let limits = Limits {
        comparisons: 2,
        ..Limits::default()
    };
    let graph = read_bytes(
        &pack(&parts),
        &Options {
            limits,
            ..Options::default()
        },
    )
    .unwrap();
    let codes: Vec<_> = graph
        .pages
        .iter()
        .map(|page| codes(&page.warnings))
        .collect();
    assert_eq!(
        codes,
        [vec![], vec![], vec![WarningCode::TooManyComparisons]]
    );
}

#[test]
fn positions_come_from_the_slide_then_the_layout_then_the_master() {
    let on_slide: String = [
        placeholder("type=\"title\"", Some(1)),
        placeholder("type=\"title\"", None),
        placeholder("type=\"sldNum\" idx=\"99\"", None),
        placeholder("idx=\"13\"", None),
        placeholder("type=\"body\" idx=\"14\"", None),
        placeholder("type=\"dt\"", None),
        placeholder("type=\"pic\" idx=\"15\"", None),
        placeholder("type=\"ftr\" idx=\"98\"", None),
    ]
    .concat();
    let layout: String = [
        placeholder("type=\"ctrTitle\"", Some(20)),
        placeholder("type=\"sldNum\" idx=\"4\"", Some(21)),
        placeholder("type=\"body\" idx=\"13\"", Some(22)),
        placeholder("type=\"ftr\" idx=\"5\"", Some(23)),
        placeholder("type=\"title\"", Some(24)),
        placeholder("type=\"body\" idx=\"14\"", None),
        placeholder("type=\"dt\"", None),
    ]
    .concat();
    let master: String = [
        placeholder("type=\"title\"", Some(30)),
        placeholder("type=\"body\" idx=\"1\"", Some(31)),
        placeholder("type=\"dt\" idx=\"2\"", Some(32)),
        placeholder("type=\"dt\" idx=\"3\"", Some(33)),
    ]
    .concat();
    let graph = read(&with_layout(&slide(&on_slide), &layout, &master));
    assert_eq!(x_of_nodes(&graph), [1, 20, 21, 22, 31, 32, 31, 23]);
    assert_eq!(graph.pages[0].warnings, []);
    assert_eq!(graph.warnings, []);
}

#[test]
fn shapes_without_a_position_are_kept_with_one_warning() {
    let lost = placeholder("type=\"ftr\"", None);
    let plain = "<p:sp/>";
    let content = slide(&format!("{lost}{plain}{}", shape("x", "", "a")));
    let graph = read(&with_layout(&content, "", ""));
    assert_eq!(graph.pages[0].nodes[0].bbox, [0; 4]);
    assert_eq!(x_of_nodes(&graph), [0, 0, 1]);
    assert_eq!(
        codes(&graph.pages[0].warnings),
        [WarningCode::PositionMissing]
    );
    assert_eq!(
        graph.pages[0].warnings[0].part.as_deref(),
        Some("ppt/slides/part1.xml")
    );
}

#[test]
fn a_missing_or_malformed_layout_or_master_warns_once() {
    let content = slide(&placeholder("type=\"title\"", None));
    let title = placeholder("type=\"title\"", Some(5));
    for (name, broken, code, x) in [
        ("ppt/l/layout.xml", None, WarningCode::PartMissing, 0),
        (
            "ppt/l/layout.xml",
            Some("<p:sldMaster/>"),
            WarningCode::XmlMalformed,
            0,
        ),
        ("ppt/m/master.xml", None, WarningCode::PartMissing, 5),
        (
            "ppt/m/master.xml",
            Some("<a>"),
            WarningCode::XmlMalformed,
            5,
        ),
        (
            "ppt/l/_rels/layout.xml.rels",
            None,
            WarningCode::PartMissing,
            5,
        ),
        (
            "ppt/m/master.xml",
            Some("<p:sldMaster>&foo;</p:sldMaster>"),
            WarningCode::XmlUnknownEntity,
            5,
        ),
    ] {
        let mut parts = with_layout(&content, &title, "");
        // A second slide with the same layout.
        edit(
            &mut parts,
            "ppt/main.xml",
            "</p:sldIdLst>",
            "<p:sldId r:id=\"rId1\"/></p:sldIdLst>",
        );
        parts.retain(|part| part.0 != name);
        if let Some(xml) = broken {
            parts.push((name.into(), xml.into()));
        }
        let graph = read(&parts);
        assert_eq!(graph.pages.len(), 2);
        assert_eq!(codes(&graph.warnings), [code], "{name}");
        assert_eq!(graph.warnings[0].part.as_deref(), Some(name));
        assert_eq!(x_of_nodes(&graph), [x], "{name}");
    }

    let mut parts = with_layout(&content, &title, "");
    parts.retain(|part| part.0 != "ppt/slides/_rels/part1.xml.rels");
    let graph = read(&parts);
    assert_eq!(
        codes(&graph.pages[0].warnings),
        [WarningCode::PartMissing, WarningCode::PositionMissing]
    );
}

#[test]
fn limit_on_the_shapes_of_all_slides_together() {
    let two = slide(&shape("x", "", "a").repeat(2));
    let limits = Limits {
        total_shapes: 5,
        shapes: 3,
        ..Limits::default()
    };
    let options = Options {
        limits,
        ..Options::default()
    };
    let sizes = |parts: &Parts| -> Vec<_> {
        let graph = read_bytes(&pack(parts), &options).unwrap();
        graph
            .pages
            .iter()
            .map(|page| (page.nodes.len(), codes(&page.warnings)))
            .collect()
    };
    let too_many = vec![WarningCode::TooManyShapes];
    assert_eq!(
        sizes(&deck(&[&two, &two, &two, &two])),
        [
            (2, vec![]),
            (2, vec![]),
            (1, too_many.clone()),
            (0, too_many.clone())
        ]
    );
    let four = slide(&shape("x", "", "a").repeat(4));
    assert_eq!(sizes(&deck(&[&four, &two])), [(3, too_many), (2, vec![])]);

    // The placeholders of a layout stay in memory too.
    let layout: String = (0..3)
        .map(|n| placeholder(&format!("idx=\"{n}\""), Some(1)))
        .collect();
    let mut parts = with_layout(&slide(&placeholder("idx=\"1\"", None)), &layout, "");
    edit(
        &mut parts,
        "ppt/main.xml",
        "</p:sldIdLst>",
        "<p:sldId r:id=\"rId1\"/><p:sldId r:id=\"rId1\"/></p:sldIdLst>",
    );
    let counts: Vec<_> = sizes(&parts).iter().map(|size| size.0).collect();
    assert_eq!(counts, [1, 1, 0]);
}

#[test]
fn nodes_of_the_sample_deck() {
    let graph = read_path(sample(), &Options::default()).unwrap();
    let nodes: Vec<_> = graph.pages.iter().flat_map(|page| &page.nodes).collect();
    let count = |kind| nodes.iter().filter(|node| node.kind == kind).count();
    assert_eq!(count(NodeKind::Shape), 879);
    assert_eq!(count(NodeKind::Picture), 53);
    assert_eq!(count(NodeKind::Group), 44);
    assert_eq!(count(NodeKind::Table), 9);
    assert_eq!(count(NodeKind::SmartArt), 5);
    let edges: Vec<_> = graph.pages.iter().flat_map(|page| &page.edges).collect();
    let made_from = |origin| edges.iter().filter(|edge| edge.origin == origin).count();
    assert_eq!(made_from(EdgeOrigin::BlockArrow), 33);
    assert_eq!(made_from(EdgeOrigin::Callout), 7);
    assert_eq!(made_from(EdgeOrigin::SmartArt), 15);
    // Every connector is an edge or a divider.
    let lines = made_from(EdgeOrigin::Connector) + made_from(EdgeOrigin::LineShape);
    assert_eq!(lines + count(NodeKind::Divider), 77);
    assert_eq!(nodes.len(), 990 + count(NodeKind::Divider));
    assert_eq!(nodes.iter().filter(|node| node.label.is_some()).count(), 11);
    assert!(graph.pages.iter().all(|page| page.warnings.is_empty()));

    let example = include_str!("../../pawffice_core/tests/draft_example.json");
    let example: Graph = serde_json::from_str(example).unwrap();
    for expected in &example.pages[0].nodes {
        let node = graph.pages[10]
            .nodes
            .iter()
            .find(|node| node.id == expected.id)
            .unwrap();
        assert_eq!(node, expected);
    }
    let expected = &example.pages[0].edges[0];
    let edge = graph.pages[10]
        .edges
        .iter()
        .find(|edge| edge.id == expected.id);
    assert_eq!(edge, Some(expected));
}

/// Two slides with a title that only the master places, each with a layout of its own.
fn with_shared_master(master: &str) -> Parts {
    let content = slide(&placeholder("type=\"title\"", None));
    let mut parts = with_layout(&content, "", master);
    let link = |kind, target: &str| relationships(kind, &[("rId1".into(), target.into())]);
    parts.push(("ppt/slides/other.xml".into(), content));
    parts.push((
        "ppt/slides/_rels/other.xml.rels".into(),
        link("slideLayout", "../l/other.xml"),
    ));
    parts.push(("ppt/l/other.xml".into(), "<p:sldLayout/>".into()));
    parts.push((
        "ppt/l/_rels/other.xml.rels".into(),
        link("slideMaster", "../m/master.xml"),
    ));
    edit(
        &mut parts,
        "ppt/main.xml",
        "</p:sldIdLst>",
        "<p:sldId r:id=\"rId2\"/></p:sldIdLst>",
    );
    let slides =
        "<Relationship Id=\"rId2\" Type=\"/slide\" Target=\"slides/other.xml\"/></Relationships>";
    edit(
        &mut parts,
        "ppt/_rels/main.xml.rels",
        "</Relationships>",
        slides,
    );
    parts
}

#[test]
fn layouts_share_a_master_that_is_read_once() {
    let title = placeholder("type=\"title\"", Some(7));
    let parts = with_shared_master(&title);
    // Two titles on slides and one on the master.
    let limits = Limits {
        total_shapes: 3,
        ..Limits::default()
    };
    let graph = read_bytes(
        &pack(&parts),
        &Options {
            limits,
            ..Options::default()
        },
    )
    .unwrap();
    let places: Vec<_> = graph
        .pages
        .iter()
        .flat_map(|page| &page.nodes)
        .map(|node| node.bbox[0])
        .collect();
    assert_eq!(places, [7, 7]);

    let mut parts = with_shared_master("");
    parts.retain(|part| part.0 != "ppt/m/master.xml");
    assert_eq!(codes(&read(&parts).warnings), [WarningCode::PartMissing]);
}

#[test]
fn reading_stops_at_the_total_size_limit_in_any_part() {
    let title = placeholder("type=\"title\"", None);
    let filler = format!("<!--{}-->", "x".repeat(9000));
    let limits = Limits {
        total_unzipped_bytes: 6000,
        ..Limits::default()
    };
    let options = Options {
        limits,
        ..Options::default()
    };
    for name in [
        "ppt/slides/_rels/part1.xml.rels",
        "ppt/l/layout.xml",
        "ppt/l/_rels/layout.xml.rels",
        "ppt/m/master.xml",
    ] {
        let mut parts = with_layout(&slide(&title), "", "");
        parts.iter_mut().find(|part| part.0 == name).unwrap().1 += &filler;
        edit(
            &mut parts,
            "ppt/main.xml",
            "</p:sldIdLst>",
            "<p:sldId r:id=\"rId1\"/><p:sldId r:id=\"rId1\"/></p:sldIdLst>",
        );
        let graph = read_bytes(&pack(&parts), &options).unwrap();
        assert_eq!(graph.pages.len(), 1, "{name}");
        let mut found = codes(&graph.warnings);
        found.extend(codes(&graph.pages[0].warnings));
        found.retain(|&code| code != WarningCode::PositionMissing);
        assert_eq!(found, [WarningCode::TotalSizeExceeded], "{name}");
    }
}

fn picture(image: &str) -> String {
    format!("<p:pic><p:blipFill><a:blip r:embed=\"{image}\"/></p:blipFill>{POSITION}</p:pic>")
}

/// Adds a part, and the relationships of a slide with ID, type and target.
fn link(parts: &mut Parts, slide: usize, links: &[(&str, &str, &str)]) {
    let links: String = links
        .iter()
        .map(|(id, kind, target)| {
            format!("<Relationship Id=\"{id}\" Type=\"/{kind}\" Target=\"{target}\"/>")
        })
        .collect();
    let name = format!("ppt/slides/_rels/part{slide}.xml.rels");
    parts.push((name, format!("<Relationships>{links}</Relationships>")));
}

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn hashes(page: &pawffice_core::Page) -> Vec<Option<&str>> {
    let pictures = page
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Picture);
    pictures.map(|node| node.image_hash.as_deref()).collect()
}

#[test]
fn a_table_is_a_node_with_rows() {
    let table = "<p:graphicFrame><p:xfrm><a:off x=\"1\" y=\"2\"/><a:ext cx=\"3\" cy=\"4\"/></p:xfrm><a:graphic><a:graphicData uri=\"x/table\"><a:tbl>\
         <a:tr><a:tc gridSpan=\"2\"><a:txBody><a:p><a:r><a:t>a</a:t></a:r></a:p></a:txBody></a:tc><a:tc hMerge=\"1\"/></a:tr>\
         </a:tbl></a:graphicData></a:graphic></p:graphicFrame>";
    let graph = read(&deck(&[&slide(table)]));
    let node = &graph.pages[0].nodes[0];
    let cell = &node.rows.as_ref().unwrap()[0][0];
    assert_eq!(
        (node.kind, &*cell.text, cell.col_span),
        (NodeKind::Table, "a", 2)
    );
    assert_eq!(node.rows.as_ref().unwrap()[0].len(), 1);
}

#[test]
fn pictures_have_the_hash_of_their_image() {
    // A connector and a shape in between, so that nodes and shapes do not line up.
    let content = slide(
        &(ARROW.to_owned()
            + &picture("rId1")
            + &shape("x", "", "a")
            + &picture("rId2")
            + &picture("rId1")),
    );
    let mut parts = deck(&[&content, &slide(&picture("rId7"))]);
    link(
        &mut parts,
        2,
        &[
            ("rId1", "image", "../media/a.png"),
            ("rId2", "image", "../media/b.png"),
        ],
    );
    link(&mut parts, 1, &[("rId7", "image", "/ppt/media/a.png")]);
    parts.push(("ppt/media/a.png".into(), "abc".into()));
    parts.push(("ppt/media/b.png".into(), String::new()));
    let graph = read(&parts);
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert_eq!(hashes(&graph.pages[0]), [Some(ABC), Some(empty), Some(ABC)]);
    assert_eq!(hashes(&graph.pages[1]), [Some(ABC)]);
    assert!(graph.pages.iter().all(|page| page.warnings.is_empty()));
    assert_eq!(graph.warnings, []);
}

#[test]
fn a_missing_image_warns_once_on_each_page() {
    let content = slide(&(picture("rId1") + &picture("rId1") + &picture("rId2")));
    let mut parts = deck(&[&content, &slide(&picture("rId1"))]);
    let links = [
        ("rId1", "image", "../media/none.png"),
        ("rId2", "image", "../media/a.png"),
    ];
    link(&mut parts, 2, &links);
    link(&mut parts, 1, &links);
    parts.push(("ppt/media/a.png".into(), "abc".into()));
    let graph = read(&parts);
    assert_eq!(hashes(&graph.pages[0]), [None, None, Some(ABC)]);
    for page in &graph.pages {
        assert_eq!(codes(&page.warnings), [WarningCode::PartMissing]);
        assert_eq!(page.warnings[0].part.as_deref(), Some("ppt/media/none.png"));
    }
    assert_eq!(graph.warnings, []);
}

#[test]
fn two_links_to_one_image() {
    let content =
        slide(&(picture("rId1") + &picture("rId2") + &picture("rId3") + &picture("rId4")));
    let mut parts = deck(&[&content]);
    link(
        &mut parts,
        1,
        &[
            ("rId1", "image", "../media/none.png"),
            ("rId2", "image", "/ppt/media/none.png"),
            ("rId3", "image", "../media/a.png"),
            ("rId4", "image", "/ppt/media/a.png"),
        ],
    );
    parts.push(("ppt/media/a.png".into(), "abc".into()));
    let page = &read(&parts).pages[0];
    assert_eq!(hashes(page), [None, None, Some(ABC), Some(ABC)]);
    assert_eq!(codes(&page.warnings), [WarningCode::PartMissing]);
}

#[test]
fn an_image_without_a_link_or_outside_the_file() {
    let content =
        slide(&(picture("rId8") + &picture("rId8") + &picture("rId1") + &picture("rId9")));
    let mut parts = deck(&[&content]);
    link(
        &mut parts,
        1,
        &[("rId1", "image", "http://example.com/a.png")],
    );
    edit(
        &mut parts,
        "ppt/slides/_rels/part1.xml.rels",
        "/></",
        " TargetMode=\"External\"/></",
    );
    let page = &read(&parts).pages[0];
    assert_eq!(hashes(page), [None, None, None, None]);
    assert_eq!(codes(&page.warnings), [WarningCode::PartMissing]);
    assert_eq!(
        page.warnings[0].part.as_deref(),
        Some("ppt/slides/part1.xml")
    );

    // Without any relationships there is only the warning about them.
    let page = &read(&deck(&[&content])).pages[0];
    assert_eq!(codes(&page.warnings), [WarningCode::PartMissing]);
    assert_eq!(
        page.warnings[0].part.as_deref(),
        Some("ppt/slides/_rels/part1.xml.rels")
    );
}

#[test]
fn a_slide_without_relationships_only_warns_when_it_needs_them() {
    assert_eq!(
        read(&deck(&[&slide(&shape("x", "", "a"))])).pages[0].warnings,
        []
    );
    let mut parts = deck(&[&slide(&shape("x", "", "a"))]);
    parts.push(("ppt/slides/_rels/part1.xml.rels".into(), "broken".into()));
    assert_eq!(
        codes(&read(&parts).pages[0].warnings),
        [WarningCode::XmlMalformed]
    );
}

#[test]
fn large_images_do_not_cost_any_text() {
    let content = slide(&(picture("rId1") + &shape("Title 1", "", "a")));
    let mut parts = deck(&[&content, &content, &content]);
    for n in 1..=3 {
        link(
            &mut parts,
            n,
            &[("rId1", "image", &format!("../media/{n}.png"))],
        );
        parts.push((format!("ppt/media/{n}.png"), "x".repeat(20_000)));
    }
    let limits = Limits {
        total_unzipped_bytes: 30_000,
        ..Limits::default()
    };
    let graph = read_bytes(
        &pack(&parts),
        &Options {
            limits,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(titles(&graph), [(1, "a"), (2, "a"), (3, "a")]);
    let found: Vec<_> = graph
        .pages
        .iter()
        .map(|page| hashes(page)[0].is_some())
        .collect();
    assert_eq!(found, [true, false, false]);
    assert!(graph.pages.iter().all(|page| page.warnings.is_empty()));
    assert_eq!(codes(&graph.warnings), [WarningCode::TotalSizeExceeded]);
}

fn with_notes(content: &str) -> Parts {
    let mut parts = deck(&[&slide("")]);
    link(
        &mut parts,
        1,
        &[("rId1", "notesSlide", "../notesSlides/n.xml")],
    );
    let notes = format!("<p:notes><p:cSld><p:spTree>{content}</p:spTree></p:cSld></p:notes>");
    parts.push(("ppt/notesSlides/n.xml".into(), notes));
    parts
}

#[test]
fn speaker_notes() {
    let number = shape("x", "<p:ph type=\"sldNum\" idx=\"5\"/>", "11");
    let body = |text| shape("x", "<p:ph type=\"body\" idx=\"1\"/>", text);
    let two = "メモ</a:t></a:r></a:p><a:p><a:r><a:t>b";
    for (content, notes) in [
        (number.clone() + &body(two), Some("メモ\nb")),
        (body("") + &number, None),
        (body(" "), None),
        (body("") + &body("second"), Some("second")),
        (number + &shape("x", "", "free"), None),
    ] {
        let graph = read(&with_notes(&content));
        assert_eq!(graph.pages[0].notes.as_deref(), notes, "{content}");
        assert_eq!(graph.pages[0].nodes, []);
        assert_eq!(graph.pages[0].warnings, []);
    }
}

#[test]
fn notes_that_cannot_be_read_keep_the_slide() {
    let mut parts = with_notes("");
    parts.retain(|part| part.0 != "ppt/notesSlides/n.xml");
    let page = &read(&parts).pages[0];
    assert_eq!(
        (page.notes.as_deref(), codes(&page.warnings)),
        (None, vec![WarningCode::PartMissing])
    );
    let mut parts = with_notes("");
    edit(&mut parts, "ppt/notesSlides/n.xml", "p:notes>", "p:sld>");
    assert_eq!(
        codes(&read(&parts).pages[0].warnings),
        [WarningCode::XmlMalformed]
    );
    let page = &read(&with_notes(&shape("x", "<p:ph type=\"body\"/>", "a&foo;"))).pages[0];
    assert_eq!(codes(&page.warnings), [WarningCode::XmlUnknownEntity]);
    assert_eq!(
        page.warnings[0].part.as_deref(),
        Some("ppt/notesSlides/n.xml")
    );
}

#[test]
fn tables_and_pictures_of_the_sample_deck() {
    let graph = read_path(sample(), &Options::default()).unwrap();
    let nodes = || graph.pages.iter().flat_map(|page| &page.nodes);
    let sizes: Vec<_> = nodes()
        .filter_map(|node| node.rows.as_ref())
        .map(|rows| (rows.len(), rows[0].len()))
        .collect();
    assert_eq!(
        sizes,
        [
            (10, 3),
            (7, 3),
            (10, 3),
            (4, 2),
            (3, 4),
            (23, 2),
            (22, 2),
            (22, 2),
            (17, 2)
        ]
    );
    let pictures = graph.pages.iter().flat_map(hashes);
    assert_eq!(pictures.filter(Option::is_some).count(), 53);
    // The notes of three slides have no text.
    assert!(graph.pages.iter().all(|page| page.notes.is_none()));
}

#[test]
fn cells_count_towards_the_shapes_of_all_slides() {
    let table = "<p:graphicFrame><a:graphic><a:graphicData uri=\"x/table\"><a:tbl><a:tr><a:tc/><a:tc/></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>";
    let content = slide(table);
    let limits = Limits {
        total_shapes: 5,
        ..Limits::default()
    };
    let options = Options {
        limits,
        ..Options::default()
    };
    let graph = read_bytes(&pack(&deck(&[&content, &content])), &options).unwrap();
    let cells = |page: usize| {
        graph.pages[page].nodes[0]
            .rows
            .as_ref()
            .unwrap()
            .iter()
            .flatten()
            .count()
    };
    assert_eq!((cells(0), cells(1)), (2, 0));
    assert_eq!(
        graph.pages[0].warnings.len() + 1,
        graph.pages[1].warnings.len()
    );
}

#[test]
fn nothing_more_is_read_after_the_total_size_limit() {
    let limits = Limits {
        total_unzipped_bytes: 20_000,
        ..Limits::default()
    };
    let options = Options {
        limits,
        ..Options::default()
    };
    let large = " ".repeat(30_000);

    // The layout is too large, so the notes are not tried.
    let mut parts = with_layout(&slide(&placeholder("type=\"title\"", None)), &large, "");
    let links = parts
        .iter_mut()
        .find(|part| part.0.starts_with("ppt/slides/_rels/"))
        .unwrap();
    links.1 = links.1.replace(
        "</Relationships>",
        "<Relationship Id=\"n\" Type=\"/notesSlide\" Target=\"n.xml\"/></Relationships>",
    );
    parts.push(("ppt/slides/n.xml".into(), "<p:notes/>".into()));
    let graph = read_bytes(&pack(&parts), &options).unwrap();
    assert_eq!(codes(&graph.warnings), [WarningCode::TotalSizeExceeded]);
    assert!(!codes(&graph.pages[0].warnings).contains(&WarningCode::TotalSizeExceeded));

    // The second slide is too large, so the image of the first is not tried.
    let mut parts = deck(&[&slide(&picture("rId1")), &slide(&large)]);
    link(&mut parts, 2, &[("rId1", "image", "a.png")]);
    parts.push(("ppt/slides/a.png".into(), "abc".into()));
    let graph = read_bytes(&pack(&parts), &options).unwrap();
    assert_eq!(codes(&graph.warnings), [WarningCode::TotalSizeExceeded]);
    assert_eq!(hashes(&graph.pages[0]), [None]);
}

fn chart(id: &str) -> String {
    format!(
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"5\"/></p:nvGraphicFramePr><p:xfrm><a:off x=\"1\" y=\"2\"/><a:ext cx=\"3\" cy=\"4\"/></p:xfrm><a:graphic><a:graphicData uri=\"x/chart\"><c:chart r:id=\"{id}\"/></a:graphicData></a:graphic></p:graphicFrame>"
    )
}

fn chart_part(values: &[u32]) -> String {
    let points: String = values
        .iter()
        .enumerate()
        .map(|(index, value)| format!("<c:pt idx=\"{index}\"><c:v>{value}</c:v></c:pt>"))
        .collect();
    format!(
        "<c:chartSpace><c:chart><c:plotArea><c:pieChart><c:ser><c:val><c:numLit>{points}</c:numLit></c:val></c:ser></c:pieChart></c:plotArea></c:chart></c:chartSpace>"
    )
}

/// The values of each chart on the page. All charts here have one series.
fn chart_values(page: &pawffice_core::Page) -> Vec<Option<Vec<u32>>> {
    page.nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Chart)
        .map(|node| {
            let series = &node.chart.as_ref()?.series[0];
            Some(
                series
                    .values
                    .iter()
                    .map(|value| value.unwrap() as u32)
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn charts_have_the_data_of_their_part() {
    // A connector and a shape in between, so that nodes and shapes do not line up.
    let content =
        slide(&(ARROW.to_owned() + &chart("rId1") + &shape("x", "", "a") + &chart("rId2")));
    let mut parts = deck(&[&content, &slide(&chart("rId1"))]);
    let links = [
        ("rId1", "chart", "../charts/a.xml"),
        ("rId2", "chart", "/ppt/charts/b.xml"),
    ];
    link(&mut parts, 2, &links);
    link(&mut parts, 1, &links);
    parts.push(("ppt/charts/a.xml".into(), chart_part(&[1, 2])));
    parts.push(("ppt/charts/b.xml".into(), chart_part(&[3])));
    let graph = read(&parts);
    assert_eq!(
        chart_values(&graph.pages[0]),
        [Some(vec![1, 2]), Some(vec![3])]
    );
    assert_eq!(chart_values(&graph.pages[1]), [Some(vec![1, 2])]);
    assert!(graph.pages.iter().all(|page| page.warnings.is_empty()));
    let others = graph.pages[0]
        .nodes
        .iter()
        .filter(|node| node.kind != NodeKind::Chart);
    assert!(others.into_iter().all(|node| node.chart.is_none()));
}

#[test]
fn charts_without_usable_data_are_kept() {
    let ids = [
        "rId1", "rId1", "rId2", "rId3", "rId4", "rId5", "rId8", "rId8", "rId9", "rId6",
    ];
    let mut parts = deck(&[&slide(&ids.map(chart).concat())]);
    link(
        &mut parts,
        1,
        &[
            ("rId1", "chart", "../charts/none.xml"),
            ("rId2", "chart", "/ppt/charts/none.xml"),
            ("rId3", "chart", "../charts/wrong.xml"),
            ("rId4", "chartEx", "../charts/new.xml"),
            (
                "rId5",
                "chart",
                "https://example.com/c.xml\" TargetMode=\"External",
            ),
            ("rId6", "chart", "../charts/a.xml"),
        ],
    );
    parts.push(("ppt/charts/wrong.xml".into(), slide("")));
    parts.push(("ppt/charts/new.xml".into(), chart_part(&[1])));
    parts.push(("ppt/charts/a.xml".into(), chart_part(&[7])));
    let page = &read(&parts).pages[0];
    let mut expected = vec![None; 9];
    expected.push(Some(vec![7]));
    assert_eq!(chart_values(page), expected);
    let warnings: Vec<_> = page
        .warnings
        .iter()
        .map(|warning| (warning.code, warning.part.as_deref().unwrap()))
        .collect();
    assert_eq!(
        warnings,
        [
            (WarningCode::PartMissing, "ppt/charts/none.xml"),
            (WarningCode::XmlMalformed, "ppt/charts/wrong.xml"),
            (WarningCode::PartMissing, "ppt/slides/part1.xml"),
        ]
    );
    assert!(page.warnings[2].message.starts_with("2 charts"));

    let page = &read(&deck(&[&slide(&chart("rId1"))])).pages[0];
    assert_eq!(chart_values(page), [None]);
    assert_eq!(codes(&page.warnings), [WarningCode::PartMissing]);
}

#[test]
fn values_of_charts_count_towards_the_shapes_of_all_slides() {
    let slides = [
        slide(&(chart("rId1") + &chart("rId1"))),
        slide(&chart("rId1")),
        slide(""),
    ];
    let mut parts = deck(&slides.each_ref().map(|slide| &**slide));
    for slide in [3, 2] {
        link(&mut parts, slide, &[("rId1", "chart", "../charts/a.xml")]);
    }
    parts.push(("ppt/charts/a.xml".into(), chart_part(&[1, 2, 3])));
    let read = |shapes, total_shapes| {
        let limits = Limits {
            shapes,
            total_shapes,
            ..Limits::default()
        };
        let options = Options {
            limits,
            ..Options::default()
        };
        read_bytes(&pack(&parts), &options).unwrap()
    };
    let all = Some(vec![1, 2, 3]);
    // Three nodes, and four for each chart.
    let graph = read(100, 15);
    assert_eq!(chart_values(&graph.pages[0]), [all.clone(), all.clone()]);
    assert_eq!(chart_values(&graph.pages[1]), std::slice::from_ref(&all));
    assert!(graph.pages.iter().all(|page| page.warnings.is_empty()));
    let graph = read(100, 14);
    assert_eq!(chart_values(&graph.pages[1]), [Some(vec![1, 2])]);
    assert_eq!(
        codes(&graph.pages[1].warnings),
        [WarningCode::TooManyShapes]
    );
    assert_eq!(
        graph.pages[1].warnings[0].part.as_deref(),
        Some("ppt/charts/a.xml")
    );
    // Only the second chart on the slide is cut off.
    let graph = read(100, 10);
    assert_eq!(
        chart_values(&graph.pages[0]),
        [all.clone(), Some(vec![1, 2, 3])]
    );
    let graph = read(100, 9);
    assert_eq!(
        chart_values(&graph.pages[0]),
        [all.clone(), Some(vec![1, 2])]
    );
    assert_eq!(
        codes(&graph.pages[0].warnings),
        [WarningCode::TooManyShapes]
    );
    // The limit for one drawing is also the limit for one chart, and both charts share a warning.
    let graph = read(3, 100);
    assert_eq!(
        chart_values(&graph.pages[0]),
        [Some(vec![1, 2]), Some(vec![1, 2])]
    );
    assert_eq!(
        codes(&graph.pages[0].warnings),
        [WarningCode::TooManyShapes]
    );
}

#[test]
fn charts_stop_at_the_total_size_limit() {
    let content = slide(&(chart("rId1") + &chart("rId2") + &chart("rId3")));
    let mut parts = deck(&[&content, &slide("")]);
    let links = [
        ("rId1", "chart", "../charts/a.xml"),
        ("rId2", "chart", "../charts/b.xml"),
        ("rId3", "chart", "../charts/c.xml"),
    ];
    link(&mut parts, 2, &links);
    parts.push(("ppt/charts/a.xml".into(), chart_part(&[1])));
    parts.push((
        "ppt/charts/c.xml".into(),
        chart_part(&[3]) + &" ".repeat(9000),
    ));
    parts.push((
        "ppt/charts/b.xml".into(),
        chart_part(&[2]) + &" ".repeat(9000),
    ));
    let limits = Limits {
        total_unzipped_bytes: 9000,
        ..Limits::default()
    };
    let options = Options {
        limits,
        ..Options::default()
    };
    let graph = read_bytes(&pack(&parts), &options).unwrap();
    assert_eq!(graph.pages.len(), 1);
    assert_eq!(chart_values(&graph.pages[0]), [Some(vec![1]), None, None]);
    assert_eq!(
        codes(&graph.pages[0].warnings),
        [WarningCode::TotalSizeExceeded]
    );
}

#[test]
fn an_unknown_entity_in_a_chart_warns() {
    let mut parts = deck(&[&slide(&chart("rId1"))]);
    link(&mut parts, 1, &[("rId1", "chart", "../charts/a.xml")]);
    let part = chart_part(&[1]).replace("<c:val>", "<c:tx><c:v>&who;</c:v></c:tx><c:val>");
    parts.push(("ppt/charts/a.xml".into(), part));
    let page = &read(&parts).pages[0];
    let series = &page.nodes[0].chart.as_ref().unwrap().series[0];
    assert_eq!(series.name.as_deref(), Some("&who;"));
    assert_eq!(codes(&page.warnings), [WarningCode::XmlUnknownEntity]);
}

fn smartart(id: &str) -> String {
    format!(
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"5\"/></p:nvGraphicFramePr><p:xfrm><a:off x=\"100\" y=\"200\"/><a:ext cx=\"30\" cy=\"40\"/></p:xfrm><a:graphic><a:graphicData uri=\"x/diagram\"><d:relIds r:dm=\"{id}\"/></a:graphicData></a:graphic></p:graphicFrame>"
    )
}

/// The text `one` with a line to the text `two` below it.
fn smartart_data(drawing: &str) -> String {
    let text = |id: &str| {
        format!(
            "<pt modelId=\"{id}\"><t><a:p><a:t>{id}</a:t></a:p></t></pt><pt modelId=\"s-{id}\" type=\"pres\"/>"
        )
    };
    format!(
        "<d:dataModel><ptLst><pt modelId=\"doc\" type=\"doc\"><prSet loTypeId=\"x/radial1\"/></pt>{}{}<pt modelId=\"line\" type=\"pres\"><prSet presAssocID=\"below\"/></pt></ptLst><cxnLst><cxn srcId=\"doc\" destId=\"one\"/><cxn srcId=\"one\" destId=\"two\" parTransId=\"below\"/><cxn type=\"presOf\" srcId=\"one\" destId=\"s-one\"/><cxn type=\"presOf\" srcId=\"two\" destId=\"s-two\"/></cxnLst><extLst><ext><dataModelExt relId=\"{drawing}\"/></ext></extLst></d:dataModel>",
        text("one"),
        text("two")
    )
}

fn smartart_drawing() -> String {
    let shape = |id: &str, x: u32| {
        format!(
            "<d:sp modelId=\"{id}\"><d:spPr><a:xfrm><a:off x=\"{x}\" y=\"2\"/><a:ext cx=\"4\" cy=\"6\"/></a:xfrm><a:solidFill/></d:spPr></d:sp>"
        )
    };
    let shapes = shape("line", 5) + &shape("s-one", 1) + &shape("s-two", 9);
    format!("<d:drawing><d:spTree>{shapes}</d:spTree></d:drawing>")
}

/// ID, geometry, text, parent and x of each node.
fn outline(page: &pawffice_core::Page) -> Vec<String> {
    let line = |node: &Node| {
        let parent = node.parent.as_deref().unwrap_or("-");
        let geometry = node.geometry.as_deref().unwrap_or("-");
        let (id, text, x) = (&node.id, &node.text, node.bbox[0]);
        format!("{id} {geometry} {text:?} in {parent} at {x}")
    };
    page.nodes.iter().map(line).collect()
}

#[test]
fn smartart_has_its_texts_and_lines() {
    let shapes = [
        shape("x", "", "a"),
        chart("rId3"),
        smartart("rId1"),
        shape("x", "", "b"),
    ];
    let mut parts = deck(&[&slide(&shapes.concat())]);
    let links = [
        ("rId3", "chartEx", "../charts/new.xml"),
        ("rId1", "diagramData", "../diagrams/data.xml"),
        ("rId2", "diagramDrawing", "../diagrams/drawing.xml"),
    ];
    link(&mut parts, 1, &links);
    parts.push(("ppt/diagrams/data.xml".into(), smartart_data("rId2")));
    parts.push(("ppt/diagrams/drawing.xml".into(), smartart_drawing()));
    let page = &read(&parts).pages[0];
    assert_eq!(
        outline(page),
        [
            "s1/2 - \"a\" in - at 1",
            "s1/5 - \"\" in - at 1",
            "s1/5-2 radial1 \"\" in - at 100",
            "s1/5-2/t1 - \"one\" in s1/5-2 at 101",
            "s1/5-2/t2 - \"two\" in s1/5-2/t1 at 109",
            "s1/2-2 - \"b\" in - at 1",
        ]
    );
    let [edge] = &page.edges[..] else { panic!() };
    let ends = [&edge.from, &edge.to].map(|end| end.node.as_deref().unwrap());
    assert_eq!((&*edge.id, ends), ("s1/5-2/e1", ["s1/5-2/t1", "s1/5-2/t2"]));
    assert_eq!(edge.origin, EdgeOrigin::SmartArt);
    assert_eq!(codes(&page.warnings), []);
}

#[test]
fn smartart_can_take_its_position_from_the_layout() {
    let own = "<p:xfrm><a:off x=\"100\" y=\"200\"/><a:ext cx=\"30\" cy=\"40\"/></p:xfrm>";
    let graphic = smartart("rId2").replace(own, "").replace(
        "</p:nvGraphicFramePr>",
        "<p:nvPr><p:ph idx=\"1\"/></p:nvPr></p:nvGraphicFramePr>",
    );
    let layout = placeholder("idx=\"1\"", Some(1000));
    let mut parts = with_layout(&slide(&graphic), &layout, "");
    edit(
        &mut parts,
        "ppt/slides/_rels/part1.xml.rels",
        "</Relationships>",
        "<Relationship Id=\"rId2\" Type=\"/diagramData\" Target=\"../diagrams/data.xml\"/><Relationship Id=\"rId3\" Type=\"/diagramDrawing\" Target=\"../diagrams/drawing.xml\"/></Relationships>",
    );
    parts.push(("ppt/diagrams/data.xml".into(), smartart_data("rId3")));
    parts.push(("ppt/diagrams/drawing.xml".into(), smartart_drawing()));
    let page = &read(&parts).pages[0];
    let places: Vec<_> = page.nodes.iter().map(|node| node.bbox).collect();
    assert_eq!(
        places,
        [
            [1000, 1000, 1000, 1000],
            [1001, 1002, 4, 6],
            [1009, 1002, 4, 6]
        ]
    );
    assert_eq!(page.edges[0].from.point, [1003, 1005]);
}

#[test]
fn smartart_without_usable_parts_is_kept() {
    let ids = ["rId1", "rId2", "rId3", "rId4", "rId5", "rId9"];
    let mut parts = deck(&[&slide(&ids.map(smartart).concat())]);
    let links = [
        ("rId1", "diagramData", "../diagrams/no-link.xml"),
        ("rId2", "diagramData", "../diagrams/no-part.xml"),
        ("rId3", "diagramData", "../diagrams/no-shapes.xml"),
        ("rId4", "diagramData", "../diagrams/none.xml"),
        ("rId5", "diagramData", "../diagrams/wrong.xml"),
        ("rId6", "diagramDrawing", "../diagrams/none.xml"),
        ("rId7", "diagramDrawing", "../diagrams/empty.xml"),
    ];
    link(&mut parts, 1, &links);
    for (name, content) in [
        ("no-link", smartart_data("rId8")),
        ("no-part", smartart_data("rId6")),
        ("no-shapes", smartart_data("rId7")),
        ("wrong", slide("")),
        ("empty", "<d:drawing><d:spTree/></d:drawing>".into()),
    ] {
        parts.push((format!("ppt/diagrams/{name}.xml"), content));
    }
    let page = &read(&parts).pages[0];
    let texts: Vec<_> = page
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Shape)
        .collect();
    assert_eq!(texts.len(), 6);
    assert!(texts.iter().all(|node| node.bbox == [100, 200, 30, 40]));
    assert_eq!(page.nodes.len(), 6 + 6);
    assert_eq!(page.edges, []);
    let warnings: Vec<_> = page
        .warnings
        .iter()
        .map(|warning| (warning.code, warning.part.as_deref().unwrap()))
        .collect();
    assert_eq!(
        warnings,
        [
            (WarningCode::PartMissing, "ppt/diagrams/none.xml"),
            (WarningCode::PartMissing, "ppt/diagrams/none.xml"),
            (WarningCode::XmlMalformed, "ppt/diagrams/wrong.xml"),
            (WarningCode::PartMissing, "ppt/slides/part1.xml"),
            (WarningCode::SmartArtShapesMissing, "ppt/slides/part1.xml"),
        ]
    );
    assert!(page.warnings[3].message.starts_with("1 SmartArt"));
    assert!(page.warnings[4].message.starts_with("3 SmartArt"));
}

#[test]
fn graphics_that_share_their_parts_warn_once_for_each_part() {
    let mut parts = deck(&[&slide(&(smartart("rId1") + &smartart("rId1")))]);
    let links = [
        ("rId1", "diagramData", "../diagrams/data.xml"),
        ("rId2", "diagramDrawing", "../diagrams/drawing.xml"),
    ];
    link(&mut parts, 1, &links);
    let unknown = |xml: String, end: &str| xml.replace(end, &format!("&unknown;{end}"));
    let data = unknown(smartart_data("rId2"), "</d:dataModel>");
    let drawing = unknown(smartart_drawing(), "</d:drawing>");
    parts.push(("ppt/diagrams/data.xml".into(), data));
    parts.push(("ppt/diagrams/drawing.xml".into(), drawing));
    let page = &read(&parts).pages[0];
    assert_eq!(page.edges.len(), 2);
    let mut named: Vec<_> = page
        .warnings
        .iter()
        .map(|warning| (warning.code, warning.part.as_deref().unwrap()))
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [
            (WarningCode::XmlUnknownEntity, "ppt/diagrams/data.xml"),
            (WarningCode::XmlUnknownEntity, "ppt/diagrams/drawing.xml"),
        ]
    );
}

#[test]
fn smartart_counts_towards_the_shapes_of_all_slides() {
    let content = slide(&smartart("rId1"));
    let mut parts = deck(&[&content, &content]);
    for slide in [1, 2] {
        let links = [
            ("rId1", "diagramData", "../diagrams/data.xml"),
            ("rId2", "diagramDrawing", "../diagrams/drawing.xml"),
        ];
        link(&mut parts, slide, &links);
    }
    parts.push(("ppt/diagrams/data.xml".into(), smartart_data("rId2")));
    parts.push(("ppt/diagrams/drawing.xml".into(), smartart_drawing()));
    let read = |total_shapes| {
        let limits = Limits {
            total_shapes,
            ..Limits::default()
        };
        let options = Options {
            limits,
            ..Options::default()
        };
        read_bytes(&pack(&parts), &options).unwrap()
    };
    // For each slide a node, 6 points, 4 links and 3 shapes.
    let graph = read(28);
    assert!(graph.pages.iter().all(|page| page.warnings.is_empty()));
    assert!(graph.pages.iter().all(|page| page.edges.len() == 1));
    let page = &read(27).pages[1];
    assert_eq!(codes(&page.warnings), [WarningCode::TooManyShapes]);
    assert_eq!((page.nodes.len(), page.edges.len()), (3, 1));
    let page = &read(22).pages[1];
    assert_eq!(
        page.warnings[0].part.as_deref(),
        Some("ppt/diagrams/data.xml")
    );
}
