# pawffice

pawffice is a pure Rust library, with a Python binding, that reads Office files and extracts their content as a graph: shapes become nodes, and arrows become edges.

It is at an early stage and not released yet. It reads PowerPoint files (`.pptx`), and other formats come later.

```python
import pawffice

graph = pawffice.read('slides.pptx', pages=[8, 11])
graph.to_json()  # JSON text on one line
graph.to_dict()  # the same content as Python objects
for diagram in graph.to_mermaid():
    print(diagram.page, diagram.text)
```

The same from the command line, for now built from this repository with `cargo install --path crates/pawffice_cli`:

```sh
pawffice slides.pptx --pages 8,11 > graph.json
pawffice slides.pptx --pages 8 --format mermaid
```

Warnings go to stderr. The exit code is 0 on success, 1 when the file cannot be read and 2 on wrong usage.

Each end of an arrow says how its shape was found: `attached` when the file stores the connection, `snapped` when it is a guess from the position, and `unresolved` when no shape is close enough. Edges from block arrows and speech bubbles are always such a guess.

## Development

Install [just](https://github.com/casey/just), [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), [uv](https://docs.astral.sh/uv/) and [rustup](https://rustup.rs/), then:

```sh
rustup toolchain install
rustup toolchain install 1.89.0 --profile minimal
rustup toolchain install nightly-2026-12-24 --profile minimal
just check
```

## License

Apache-2.0
