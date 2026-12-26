# pawffice

pawffice is a pure Rust library, with a Python binding, that reads Office files and extracts their content as a graph: shapes become nodes, and arrows become edges.

It is at an early stage and cannot read files yet. PowerPoint comes first.

## Development

Install [just](https://github.com/casey/just), [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), [uv](https://docs.astral.sh/uv/) and [rustup](https://rustup.rs/), then:

```sh
rustup toolchain install
rustup toolchain install 1.89.0 --profile minimal
just check
```

## License

Apache-2.0
