use std::collections::{BTreeMap, BTreeSet};

use crate::{Arrow, Edge, EndVia, Graph, Node, NodeKind, Page};

/// One page as a Mermaid flowchart. It is a summary of the page, and only the JSON has everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mermaid {
    /// The same as `Page::index`.
    pub page: usize,
    pub text: String,
    /// Nodes that are not in the diagram, because no edge in it leads to them.
    pub nodes_left_out: usize,
    /// Edges that are not in the diagram, because one of their ends is unresolved or because they
    /// lead from a group to itself.
    pub edges_left_out: usize,
}

impl Graph {
    /// One diagram for each page, also for a page without edges.
    pub fn to_mermaid(&self) -> Vec<Mermaid> {
        self.pages.iter().map(draw).collect()
    }
}

fn draw(page: &Page) -> Mermaid {
    let mut text = "flowchart LR\n".to_owned();
    let kinds: BTreeMap<&str, NodeKind> = page
        .nodes
        .iter()
        .map(|node| (&*node.id, node.kind))
        .collect();
    let mut shown: BTreeSet<&str> = BTreeSet::new();
    let mut lines = Vec::new();
    for edge in &page.edges {
        let (Some(from), Some(to)) = (edge.from.node.as_deref(), edge.to.node.as_deref()) else {
            continue;
        };
        let (Some(kind), true) = (kinds.get(from), kinds.contains_key(to)) else {
            continue;
        };
        // Mermaid 10 cannot draw a line from a subgraph to itself, and fails for the whole diagram.
        if matches!(kind, NodeKind::Group | NodeKind::SmartArt) && from == to {
            continue;
        }
        shown.extend([from, to]);
        lines.push(line(edge, &id(from), &id(to)));
    }
    let mut boxes: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for node in &page.nodes {
        let parent = node.parent.as_deref();
        let around = match parent.and_then(|parent| kinds.get(parent)) {
            None | Some(NodeKind::Group | NodeKind::SmartArt) => parent,
            // The text above it in a SmartArt graphic, which is in the same box.
            _ => parent.and_then(|parent| boxes.get(parent).copied().flatten()),
        };
        boxes.insert(&node.id, around);
    }
    let around = |node: &Node| boxes.get(&*node.id).copied().flatten();
    let mut with_content = BTreeSet::new();
    // A group comes before the nodes in it.
    for node in page.nodes.iter().rev() {
        if let Some(parent) = around(node)
            && shown.contains(&*node.id)
        {
            shown.insert(parent);
            with_content.insert(parent);
        }
    }

    let mut nodes_left_out = 0;
    let mut open: Vec<&str> = Vec::new();
    for node in &page.nodes {
        if !shown.contains(&*node.id) {
            nodes_left_out += 1;
            continue;
        }
        while open.pop_if(|group| around(node) != Some(group)).is_some() {
            text += &"    ".repeat(open.len() + 1);
            text += "end\n";
        }
        text += &"    ".repeat(open.len() + 1);
        let id = id(&node.id);
        let is_box = match node.kind {
            NodeKind::Group => true,
            NodeKind::SmartArt => with_content.contains(&*node.id),
            _ => false,
        };
        if is_box {
            text += &format!("subgraph {id}[\" \"]\n");
            open.push(&node.id);
        } else {
            text += &format!("{id}[\"{}\"]\n", name(node));
        }
    }
    while open.pop().is_some() {
        text += &"    ".repeat(open.len() + 1);
        text += "end\n";
    }
    let edges_left_out = page.edges.len() - lines.len();
    text.extend(lines);
    Mermaid {
        page: page.index,
        text,
        nodes_left_out,
        edges_left_out,
    }
}

/// Dotted when one of the ends is a guess.
fn line(edge: &Edge, from: &str, to: &str) -> String {
    let is_stored = edge.from.via == EndVia::Attached && edge.to.via == EndVia::Attached;
    let (from, line, to) = match (edge.arrow, is_stored) {
        (Arrow::None, true) => (from, "---", to),
        (Arrow::None, false) => (from, "-.-", to),
        (Arrow::Forward, true) => (from, "-->", to),
        (Arrow::Forward, false) => (from, "-.->", to),
        // Mermaid has no line with a head only at its start.
        (Arrow::Backward, true) => (to, "-->", from),
        (Arrow::Backward, false) => (to, "-.->", from),
        (Arrow::Both, true) => (from, "<-->", to),
        (Arrow::Both, false) => (from, "<-.->", to),
    };
    format!("    {from} {line} {to}\n")
}

// shortcut: IDs that differ only in punctuation become the same, number them when a reader can
// give such IDs.
fn id(id: &str) -> String {
    id.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
}

fn name(node: &Node) -> String {
    let label = node.label.as_ref().map(|label| &label.text);
    let texts = [Some(&node.text), label];
    let text = texts
        .into_iter()
        .flatten()
        .map(|text| text.trim())
        .find(|text| !text.is_empty());
    escape(text.unwrap_or(match node.kind {
        NodeKind::Shape => "(shape)",
        NodeKind::Picture => "(picture)",
        NodeKind::Table => "(table)",
        NodeKind::Chart => "(chart)",
        NodeKind::SmartArt => "(smartart)",
        NodeKind::Group => "(group)",
        NodeKind::Divider => "(divider)",
    }))
}

/// Mermaid reads Markdown, HTML, icons, formulas and even its own settings in a quoted name, and each
/// version reads others. So no punctuation is safe.
fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        match c {
            '\n' => escaped += "<br>",
            c if c.is_ascii_punctuation() => escaped += &format!("#{};", u32::from(c)),
            c if c.is_control() => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EdgeKind, EdgeOrigin, End, Label, LabelVia, PageKind};

    fn node(id: &str, kind: NodeKind, text: &str, parent: Option<&str>) -> Node {
        Node {
            id: id.into(),
            kind,
            geometry: None,
            text: text.into(),
            struck: vec![],
            parent: parent.map(Into::into),
            bbox: [0; 4],
            rotation: 0.0,
            label: None,
            rows: None,
            image_hash: None,
            chart: None,
        }
    }

    fn shape(id: &str, parent: Option<&str>) -> Node {
        node(id, NodeKind::Shape, id, parent)
    }

    fn group(id: &str, parent: Option<&str>) -> Node {
        node(id, NodeKind::Group, "", parent)
    }

    fn end(node: Option<&str>, via: EndVia) -> End {
        End {
            node: node.map(Into::into),
            via,
            point: [0; 2],
            candidates: vec![],
        }
    }

    fn edge(from: End, arrow: Arrow, to: End) -> Edge {
        Edge {
            id: "e".into(),
            kind: EdgeKind::Connects,
            origin: EdgeOrigin::Connector,
            arrow,
            label: None,
            from,
            to,
        }
    }

    fn link(from: &str, to: &str) -> Edge {
        let end = |id| end(Some(id), EndVia::Attached);
        edge(end(from), Arrow::Forward, end(to))
    }

    fn drawn(nodes: Vec<Node>, edges: Vec<Edge>) -> Mermaid {
        draw(&Page {
            kind: PageKind::Slide,
            index: 7,
            hidden: false,
            title: None,
            notes: None,
            nodes,
            edges,
            warnings: vec![],
        })
    }

    /// The lines of the diagram after the first, without the space before them.
    fn lines(diagram: &Mermaid) -> Vec<&str> {
        let mut lines = diagram.text.lines();
        assert_eq!(lines.next(), Some("flowchart LR"));
        assert!(diagram.text.ends_with('\n'));
        lines.map(str::trim).collect()
    }

    #[test]
    fn a_page_without_edges() {
        let expected = |nodes_left_out| Mermaid {
            page: 7,
            text: "flowchart LR\n".into(),
            nodes_left_out,
            edges_left_out: 0,
        };
        assert_eq!(drawn(vec![], vec![]), expected(0));
        let nodes = vec![group("g", None), shape("a", Some("g"))];
        assert_eq!(drawn(nodes, vec![]), expected(2));
    }

    #[test]
    fn only_nodes_with_an_edge() {
        let nodes = ["s1/1", "s1/2", "s1/2-2"]
            .map(|id| shape(id, None))
            .to_vec();
        let diagram = drawn(nodes, vec![link("s1/2-2", "s1/1")]);
        assert_eq!(
            diagram.text,
            "flowchart LR\n    s1_1[\"s1#47;1\"]\n    s1_2_2[\"s1#47;2#45;2\"]\n    s1_2_2 --> s1_1\n"
        );
        assert_eq!((diagram.nodes_left_out, diagram.edges_left_out), (1, 0));
    }

    #[test]
    fn lines_show_the_direction_and_how_the_ends_were_found() {
        use EndVia::{Attached, Snapped};
        let cases = [
            (Arrow::None, "a --- b", "a -.- b"),
            (Arrow::Forward, "a --> b", "a -.-> b"),
            (Arrow::Backward, "b --> a", "b -.-> a"),
            (Arrow::Both, "a <--> b", "a <-.-> b"),
        ];
        for (arrow, stored, guessed) in cases {
            for (from, to, expected) in [
                (Attached, Attached, stored),
                (Attached, Snapped, guessed),
                (Snapped, Attached, guessed),
                (Snapped, Snapped, guessed),
            ] {
                let edge = edge(end(Some("a"), from), arrow, end(Some("b"), to));
                let diagram = drawn(vec![shape("a", None), shape("b", None)], vec![edge]);
                assert_eq!(lines(&diagram).last(), Some(&expected));
            }
        }
    }

    #[test]
    fn edges_with_an_unresolved_end_are_left_out() {
        let nodes = ["a", "b", "c"].map(|id| shape(id, None)).to_vec();
        let half = |id| {
            let (known, unknown) = (
                end(Some(id), EndVia::Attached),
                end(None, EndVia::Unresolved),
            );
            [
                edge(known.clone(), Arrow::Both, unknown.clone()),
                edge(unknown, Arrow::Both, known),
            ]
        };
        let edges = [
            vec![link("a", "b"), link("a", "none"), link("none", "a")],
            half("c").to_vec(),
        ]
        .concat();
        let diagram = drawn(nodes, edges);
        assert_eq!(lines(&diagram), ["a[\"a\"]", "b[\"b\"]", "a --> b"]);
        assert_eq!((diagram.nodes_left_out, diagram.edges_left_out), (1, 4));
    }

    #[test]
    fn groups_are_subgraphs_when_something_in_them_is_shown() {
        let nodes = vec![
            group("g", None),
            shape("unused", Some("g")),
            group("h", Some("g")),
            shape("a", Some("h")),
            shape("b", Some("g")),
            group("empty", None),
            shape("alone", Some("empty")),
            shape("c", None),
            group("i", None),
            group("j", Some("i")),
            shape("d", Some("j")),
        ];
        let diagram = drawn(nodes, vec![link("a", "b"), link("c", "d")]);
        let expected = "flowchart LR
    subgraph g[\" \"]
        subgraph h[\" \"]
            a[\"a\"]
        end
        b[\"b\"]
    end
    c[\"c\"]
    subgraph i[\" \"]
        subgraph j[\" \"]
            d[\"d\"]
        end
    end
    a --> b
    c --> d
";
        assert_eq!(diagram.text, expected);
        assert_eq!(diagram.nodes_left_out, 3);
    }

    #[test]
    fn an_edge_can_lead_to_a_group() {
        let nodes = vec![group("g", None), shape("a", Some("g")), shape("b", None)];
        let diagram = drawn(nodes.clone(), vec![link("b", "g")]);
        assert_eq!(
            lines(&diagram),
            ["subgraph g[\" \"]", "end", "b[\"b\"]", "b --> g"]
        );
        assert_eq!(diagram.nodes_left_out, 1);

        let diagram = drawn(nodes, vec![link("g", "g"), link("b", "b")]);
        assert_eq!(lines(&diagram), ["b[\"b\"]", "b --> b"]);
        assert_eq!((diagram.nodes_left_out, diagram.edges_left_out), (2, 1));
    }

    #[test]
    fn the_texts_of_smartart_are_in_a_box() {
        let nodes = vec![
            node("s", NodeKind::SmartArt, "", None),
            shape("a", Some("s")),
            shape("b", Some("a")),
            shape("c", Some("b")),
            shape("d", Some("s")),
            shape("x", None),
        ];
        // The text above another one is not a box.
        let edges = vec![link("b", "c"), link("x", "s"), link("s", "s")];
        let diagram = drawn(nodes.clone(), edges);
        assert_eq!(
            lines(&diagram),
            [
                "subgraph s[\" \"]",
                "b[\"b\"]",
                "c[\"c\"]",
                "end",
                "x[\"x\"]",
                "b --> c",
                "x --> s",
            ]
        );
        assert_eq!((diagram.nodes_left_out, diagram.edges_left_out), (2, 1));
        let diagram = drawn(nodes, vec![link("x", "s")]);
        assert_eq!(
            lines(&diagram),
            ["s[\"#40;smartart#41;\"]", "x[\"x\"]", "x --> s"]
        );
        assert_eq!(diagram.nodes_left_out, 4);
    }

    #[test]
    fn groups_that_make_no_sense_still_give_a_whole_diagram() {
        let nodes = vec![
            group("g", Some("h")),
            shape("a", Some("h")),
            group("h", Some("g")),
            shape("b", Some("g")),
            shape("c", Some("none")),
        ];
        let text = drawn(nodes, vec![link("a", "b"), link("c", "a")]).text;
        for id in ["a", "b", "c"] {
            assert_eq!(text.matches(&format!("{id}[\"{id}\"]")).count(), 1);
        }
        assert_eq!(
            text.matches("subgraph").count(),
            text.matches("end\n").count()
        );
    }

    #[test]
    fn names() {
        let label = Label {
            text: "label".into(),
            node: "x".into(),
            via: LabelVia::Overlap,
        };
        let named = |kind, text, label| {
            let nodes = vec![Node {
                label,
                ..node("a", kind, text, None)
            }];
            lines(&drawn(nodes, vec![link("a", "a")]))[0].to_owned()
        };
        for (kind, text, label, expected) in [
            (NodeKind::Shape, "\n\n own \n", Some(label.clone()), "own"),
            (NodeKind::Shape, "", Some(label.clone()), "label"),
            (NodeKind::Shape, " \n", Some(label), "label"),
            (NodeKind::Shape, "", None, "#40;shape#41;"),
            (NodeKind::Picture, "", None, "#40;picture#41;"),
            (NodeKind::Table, "", None, "#40;table#41;"),
        ] {
            assert_eq!(named(kind, text, label), format!("a[\"{expected}\"]"));
        }
    }

    #[test]
    fn a_name_cannot_change_the_diagram() {
        for (text, expected) in [
            ("自分の\nデータモデル", "自分の<br>データモデル"),
            ("a\"] --> b", "a#34;#93; #45;#45;#62; b"),
            ("%%{x}%%", "#37;#37;#123;x#125;#37;#37;"),
            ("1. #35;", "1#46; #35;35#59;"),
            ("a\t\r\u{85}b", "a   b"),
            ("（①・，", "（①・，"),
        ] {
            assert_eq!(escape(text), expected);
        }
        let all: String = (0..=0xff).filter_map(char::from_u32).collect();
        let is_safe = |c: char| c.is_ascii_alphanumeric() || " #;<>".contains(c) || !c.is_ascii();
        assert!(escape(&all).chars().all(is_safe));
        assert_eq!(escape(&all).matches(['<', '>']).count(), 2);
    }
}
