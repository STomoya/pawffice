//! The `pawffice` command.

use std::error::Error;
use std::io::{self, ErrorKind, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use pawffice_core::{Graph, Warning};
use pawffice_pptx::{Options, read_path};

/// Print the content of a PowerPoint file as a graph: shapes become nodes, and arrows become edges.
///
/// The graph goes to stdout and warnings go to stderr. The exit code is 0 on success, also with
/// warnings, 1 when the file cannot be read and 2 on wrong usage.
#[derive(Parser)]
#[command(name = "pawffice", version)]
struct Arguments {
    /// The .pptx file to read
    file: PathBuf,
    /// JSON has everything on one line, Mermaid has one diagram of the arrows for each page
    #[arg(long, value_enum, default_value_t)]
    format: Format,
    /// Numbers of the slides to read, such as 8,11 [default: all]
    #[arg(long, value_delimiter = ',', value_parser = page_number)]
    pages: Option<Vec<usize>>,
}

#[derive(Clone, Copy, Default, ValueEnum)]
enum Format {
    #[default]
    Json,
    Mermaid,
}

fn page_number(text: &str) -> Result<usize, String> {
    match text.parse() {
        Ok(0) => Err("pages start at 1".into()),
        Ok(page) => Ok(page),
        Err(error) => Err(format!("{error}")),
    }
}

fn main() -> ExitCode {
    match run(Arguments::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report("error", &error.to_string());
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Arguments) -> Result<(), Box<dyn Error>> {
    let options = Options {
        pages: arguments.pages,
        ..Options::default()
    };
    let graph = read_path(arguments.file, &options)?;
    for warning in &graph.warnings {
        report("warning", &describe(warning));
    }
    for page in &graph.pages {
        for warning in &page.warnings {
            let text = format!("page {}: {}", page.index, describe(warning));
            report("warning", &text);
        }
    }
    let text = match arguments.format {
        Format::Json => graph.to_json()? + "\n",
        Format::Mermaid => mermaid(&graph),
    };
    match io::stdout().write_all(text.as_bytes()) {
        // The reader has seen enough, as in `pawffice file.pptx | head`.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

/// The line before each diagram is a Mermaid comment, so that a single page is a valid diagram.
fn mermaid(graph: &Graph) -> String {
    let diagrams: Vec<String> = graph
        .to_mermaid()
        .iter()
        .map(|diagram| {
            format!(
                "%% page {}, left out: {} nodes, {} edges\n{}",
                diagram.page, diagram.nodes_left_out, diagram.edges_left_out, diagram.text
            )
        })
        .collect();
    diagrams.join("\n")
}

fn describe(warning: &Warning) -> String {
    match &warning.part {
        Some(part) => format!("{} ({} in {part})", warning.message, warning.code),
        None => format!("{} ({})", warning.message, warning.code),
    }
}

/// Escapes control characters, because names from the file could otherwise control the terminal.
fn report(kind: &str, text: &str) {
    let mut line = format!("{kind}: ");
    for character in text.chars() {
        if character.is_control() {
            line.extend(character.escape_default());
        } else {
            line.push(character);
        }
    }
    line.push('\n');
    // There is nowhere left to report to when stderr is closed.
    let _ = io::stderr().write_all(line.as_bytes());
}
