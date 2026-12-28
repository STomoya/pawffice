// clippy only exempts functions marked #[test], not the helpers they share.
#![allow(clippy::unwrap_used)]

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pawffice_pptx::{Options, read_path};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

struct Outcome {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn pawffice(file: &Path, arguments: &[&str]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_pawffice"))
        .arg(file)
        .args(arguments)
        .output()
        .unwrap();
    Outcome {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/411_GIF説明資料.pptx")
}

/// Slide 1 has an unknown entity, and slide 2 is missing. The name of its part would clear a terminal.
fn damaged(name: &str) -> PathBuf {
    let relationships = |targets: &[(&str, &str)]| {
        let items: String = targets
            .iter()
            .map(|(kind, target)| {
                format!("<Relationship Id=\"{kind}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{}\" Target=\"{target}\"/>", kind.trim_end_matches(char::is_numeric))
            })
            .collect();
        format!("<Relationships>{items}</Relationships>")
    };
    let parts = [
        ("_rels/.rels", relationships(&[("officeDocument", "p.xml")])),
        (
            "_rels/p.xml.rels",
            relationships(&[("slide1", "s.xml"), ("slide2", "gone&#27;[2J.xml")]),
        ),
        (
            "p.xml",
            "<p:presentation><p:sldIdLst><p:sldId r:id=\"slide1\"/><p:sldId r:id=\"slide2\"/></p:sldIdLst></p:presentation>".into(),
        ),
        (
            "s.xml",
            "<p:sld><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"a\"/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"1\" y=\"2\"/><a:ext cx=\"3\" cy=\"4\"/></a:xfrm></p:spPr><p:txBody><a:p><a:r><a:t>&who;</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>".into(),
        ),
    ];
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    for (name, content) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    path
}

#[test]
fn prints_the_json_of_the_library_on_one_line() {
    let outcome = pawffice(&sample(), &[]);
    let graph = read_path(sample(), &Options::default()).unwrap();
    assert!(outcome.stdout == graph.to_json().unwrap() + "\n");
    assert_eq!((outcome.code, &*outcome.stderr), (Some(0), ""));
}

#[test]
fn reads_only_the_chosen_pages() {
    let options = Options {
        pages: Some(vec![8, 11]),
        ..Options::default()
    };
    let graph = read_path(sample(), &options).unwrap();
    let outcome = pawffice(&sample(), &["--pages", "8,11"]);
    assert!(outcome.stdout == graph.to_json().unwrap() + "\n");
    assert_eq!(outcome.code, Some(0));
}

#[test]
fn prints_one_mermaid_diagram_for_each_page() {
    let options = Options {
        pages: Some(vec![8, 11]),
        ..Options::default()
    };
    let diagrams = read_path(sample(), &options).unwrap().to_mermaid();
    let [first, second] = &*diagrams else {
        panic!("two pages give two diagrams");
    };
    let outcome = pawffice(&sample(), &["--format", "mermaid", "--pages", "8,11"]);
    assert_eq!(
        outcome.stdout,
        format!(
            "%% page 8, left out: {} nodes, {} edges\n{}\n%% page 11, left out: {} nodes, {} edges\n{}",
            first.nodes_left_out,
            first.edges_left_out,
            first.text,
            second.nodes_left_out,
            second.edges_left_out,
            second.text,
        )
    );
    assert_eq!((outcome.code, &*outcome.stderr), (Some(0), ""));
}

#[test]
fn warnings_go_to_stderr_without_control_characters() {
    for (format, name) in [("json", "json.pptx"), ("mermaid", "mermaid.pptx")] {
        let outcome = pawffice(&damaged(name), &["--format", format]);
        assert_eq!(outcome.code, Some(0));
        assert!(!outcome.stdout.is_empty());
        let lines: Vec<&str> = outcome.stderr.lines().collect();
        let [file, page] = &*lines else {
            panic!("expected two warnings: {:?}", outcome.stderr);
        };
        assert!(file.starts_with("warning: slide 2: "), "{file}");
        assert!(
            file.ends_with("(part_missing in gone\\u{1b}[2J.xml)"),
            "{file}"
        );
        assert!(page.starts_with("warning: page 1: "), "{page}");
        assert!(page.ends_with("(xml_unknown_entity in s.xml)"), "{page}");
    }
}

#[test]
fn a_file_or_page_that_cannot_be_read_exits_with_1() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let cases: [(&Path, &[&str], &str); 3] = [
        (Path::new("missing.pptx"), &[], "cannot read the file"),
        (&source, &[], "not a ZIP file"),
        (&sample(), &["--pages", "8,99"], "page 99 does not exist"),
    ];
    for (file, arguments, message) in cases {
        let outcome = pawffice(file, arguments);
        assert_eq!((outcome.code, &*outcome.stdout), (Some(1), ""));
        assert!(
            outcome.stderr.starts_with(&format!("error: {message}")),
            "{}",
            outcome.stderr
        );
    }
}

#[test]
fn wrong_usage_exits_with_2() {
    for arguments in [
        &["--pages", "0"][..],
        &["--pages", ""],
        &["--pages", "8,x"],
        &["--format", "xml"],
        &["--unknown"],
        &["second.pptx"],
    ] {
        let outcome = pawffice(&sample(), arguments);
        assert_eq!(
            (outcome.code, &*outcome.stdout),
            (Some(2), ""),
            "{arguments:?}"
        );
        assert!(outcome.stderr.starts_with("error: "), "{arguments:?}");
    }
}

#[test]
fn stops_quietly_when_the_reader_of_the_output_is_gone() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pawffice"))
        .arg(sample())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!((output.status.code(), &*output.stderr), (Some(0), &b""[..]));
}
